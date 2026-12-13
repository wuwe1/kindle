//! kdisplay：Kindle 屏幕的主人。常驻运行，平时显示首页（时间、电量、推送记录），
//! 在 Wi‑Fi 上执行 Mac 上 `kindle` 命令发来的请求（约定和命令列表见 crates/kindle-api）。
//!
//! 前提：Amazon 原生界面已停（`stop lab126_gui`，由 kdisplay.sh 负责）。
//! 交互：翻页键或点屏幕左 1/3 / 右 2/3 翻页（哪个键是下一页可设，见 settings.rs）；阅读时点 header 的
//! `‹ HOME` 或长按屏幕回首页，点 `ROTATE` 切换横竖屏（只转阅读，首页始终竖屏）；
//! 首页上点文档打开，长按一行删除（先确认），翻页键翻列表，点右边缘的 NEXT/PREV 标签对调翻页键；
//! 电源键休眠/唤醒（power.rs）；[`IDLE_SLEEP`] 没有操作自动休眠；任何界面按住 5 秒再松手，退出并恢复原生界面。
//! 启动：`kdisplay <目录>`，目录里有 kdisplay.token，推送过的文档存在 `<目录>/docs/`。

#[macro_use]
mod log;
mod clock;
mod device;
mod fonts;
mod grid;
mod header;
mod home;
mod light_panel;
mod nav;
mod power;
mod settings;
mod store;
mod thumbs;
mod toc;

use std::fs;
use std::io::{self, Read};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use eink::image::{decode_png_gray, encode_screen_png, GrayImage};
use eink::input::{
    self, InputDevice, TouchMap, TouchTracker, EV_KEY, KEYS_DEVICE, KEY_PAGEDOWN, KEY_PAGEUP,
    TOUCH_DEVICE,
};
use eink::{Framebuffer, Rotation, UpdateMode, Waveform, BLACK, WHITE};
use fonts::Fonts;
use kindle_api::{
    self as api, DocInfo, DocMeta, Heading, Light, PageKey, Remote, Request, Response,
};
use settings::Settings;

use store::Store;

const LONG_PRESS: Duration = Duration::from_millis(800);
/// 手指移动超过这么多像素（约 10 mm）就是滑动，不算点击
const SWIPE_MIN: u32 = 120;
/// 按住这么久再松手：退出 kdisplay，kdisplay.sh 恢复 Amazon 原生界面（逃生口，docs/autostart.md）
const EXIT_PRESS: Duration = Duration::from_secs(5);
/// 这么久没有操作（触摸、按键、打开或推送显示）就自动休眠。
/// 醒着约 100 mA（满电约 11 小时），挂起几乎不耗电（2026-12-13 实测，docs/power.md）
const IDLE_SLEEP: Duration = Duration::from_secs(15 * 60);
/// 每翻这么多页做一次带黑闪的全刷，清残影
const FULL_REFRESH_EVERY: u32 = 6;
/// 输入轮询间隔，也是请求的最大响应延迟
const TICK_MS: i32 = 200;
/// 每隔这么久记一次电量、内存、Wi‑Fi 状态（单调时钟，挂起期间不计）
const HEARTBEAT: Duration = Duration::from_secs(600);
/// 横屏时哪个键是下一页。顺时针转 90 度后，竖握时的上键到了下边的右侧，横握时它仍发 104
/// （2026-12-13 实测：横握按右边的键，日志是“按键 104（Clockwise）→ Next”）
const LAND_NEXT_KEY: PageKey = PageKey::Top;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            log!("退出：{e}");
            ExitCode::FAILURE
        }
    }
}

/// HTTP 线程交给界面线程执行的请求
struct Job {
    request: Request,
    payload: Vec<u8>,
    /// 响应和随附的载荷（只有截屏带载荷：PNG）
    reply: mpsc::Sender<Result<(Response, Vec<u8>), String>>,
}

fn run() -> io::Result<()> {
    let dir = PathBuf::from(
        std::env::args()
            .nth(1)
            .ok_or_else(|| io::Error::other("用法：kdisplay <目录>"))?,
    );
    let token = fs::read_to_string(dir.join("kdisplay.token"))
        .map_err(|e| {
            io::Error::new(
                e.kind(),
                format!("{}: {e}", dir.join("kdisplay.token").display()),
            )
        })?
        .trim()
        .to_owned();
    if token.len() < 32 {
        return Err(io::Error::other("kdisplay.token 太短（至少 32 个字符）"));
    }
    log::init(dir.join("kdisplay.log"))?;
    log!(
        "启动，版本 {}，API 版本 {}",
        env!("CARGO_PKG_VERSION"),
        api::VERSION
    );
    eink::session::ensure_native_ui_stopped()?;

    let fb = Framebuffer::open("/dev/fb0")?;
    let keys = InputDevice::open_by_name(KEYS_DEVICE)?;
    let touch = InputDevice::open_by_name(TOUCH_DEVICE)?;
    keys.grab()?;
    touch.grab()?;
    touch.use_monotonic_clock()?;
    let touch_map = TouchMap::new(&touch, fb.width, fb.height)?;
    let tracker = TouchTracker::new(&touch)?;
    let fonts = Fonts::load()?;
    let store = Store::open(&dir)?;
    let thumb_store = store.clone();

    let server = tiny_http::Server::http(("0.0.0.0", api::PORT)).map_err(io::Error::other)?;
    log!("监听 0.0.0.0:{}", api::PORT);
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || serve(server, &token, &tx));
    let mut ui = Ui {
        fb,
        keys,
        touch,
        touch_map,
        tracker,
        fonts,
        store,
        view: View::Home {
            rows: Vec::new(),
            light: None,
            light_button: eink::Rect::new(0, 0, 0, 0),
            keys: eink::Rect::new(0, 0, 0, 0),
            panel: false,
            confirm: None,
            minute: 0,
            hour: 0,
        },
        power: power::State::Awake,
        settings: Settings::load(&dir),
        dir,
        last_heartbeat: None,
        last_active: Instant::now(),
        list_page: 0,
        thumbs: thumbs::Thumbs::start(thumb_store),
        nav_tab: nav::Tab::Contents,
    };
    let (ptx, prx) = mpsc::channel();
    power::listen(ptx);
    match power::wake_if_asleep() {
        Ok(true) => log!("启动时系统在休眠，已唤醒"),
        Ok(false) => {}
        Err(e) => log!("检查休眠状态：{e}"),
    }
    ui.go_home(true)?;
    ui.run(rx, prx)
}

// ---------------------------------------------------------------- HTTP

fn serve(server: tiny_http::Server, token: &str, tx: &mpsc::Sender<Job>) {
    let expected = format!("Bearer {token}");
    for mut req in server.incoming_requests() {
        let started = Instant::now();
        let authorized = req
            .headers()
            .iter()
            .any(|h| h.field.equiv("Authorization") && h.value.as_str() == expected);
        let mut what = format!("{} {}", req.method(), req.url());
        let result = if authorized {
            handle(&mut req, tx, &mut what)
        } else {
            Err((401, "需要 Authorization: Bearer <token>".into()))
        };
        let (code, ctype, body) = match result {
            Ok(body) => (200, "application/octet-stream", body),
            Err((code, msg)) => (
                code,
                "text/plain; charset=utf-8",
                format!("{msg}\n").into_bytes(),
            ),
        };
        let err = if code >= 400 {
            String::from_utf8_lossy(&body).trim().to_owned()
        } else {
            String::new()
        };
        log!(
            "请求 {what} → {code} {}ms {err}",
            started.elapsed().as_millis()
        );
        let header =
            tiny_http::Header::from_bytes("Content-Type", ctype).expect("合法的 Content-Type");
        let _ = req.respond(
            tiny_http::Response::from_data(body)
                .with_status_code(code)
                .with_header(header),
        );
    }
}

/// 读请求、交给界面线程执行，返回响应体（[`api::encode`] 的格式）
fn handle(
    req: &mut tiny_http::Request,
    tx: &mpsc::Sender<Job>,
    what: &mut String,
) -> Result<Vec<u8>, (u16, String)> {
    if *req.method() != tiny_http::Method::Post || req.url() != api::PATH {
        return Err((
            404,
            format!("只有 POST {}（见 crates/kindle-api）", api::PATH),
        ));
    }
    let mut body = Vec::new();
    req.as_reader()
        .take(api::MAX_BODY + 1)
        .read_to_end(&mut body)
        .map_err(|e| (400, e.to_string()))?;
    if body.len() as u64 > api::MAX_BODY {
        return Err((413, format!("超过 {} MB", api::MAX_BODY >> 20)));
    }
    let (request, payload) = api::decode_request(&body).map_err(|e| match e {
        api::RequestError::Version { .. } => (409, e.to_string()),
        api::RequestError::Malformed(_) => (400, e.to_string()),
    })?;
    *what = describe(&request, payload.len());
    let (rtx, rrx) = mpsc::channel();
    tx.send(Job {
        request,
        payload: payload.to_vec(),
        reply: rtx,
    })
    .map_err(|_| (500, "界面线程已退出".to_owned()))?;
    match rrx.recv_timeout(Duration::from_secs(60)) {
        Ok(Ok((resp, payload))) => Ok(api::encode(&resp, &payload)),
        Ok(Err(e)) => Err((500, e)),
        Err(_) => Err((504, "界面线程 60 秒没有响应".into())),
    }
}

/// 日志里的一行请求摘要
fn describe(request: &Request, payload: usize) -> String {
    let mut s = format!("{request:?}");
    if s.chars().count() > 120 {
        s = s.chars().take(120).collect::<String>() + "…";
    }
    if payload > 0 {
        s += &format!(" +{} KB", payload / 1024);
    }
    s
}

/// 一套页面的各页 PNG
type Pages = Vec<Vec<u8>>;

/// tar 包里的竖屏页面和横屏页面（`land/` 下，见 [`api::LAND_DIR`]），各按文件名排序
fn pages_from_tar(body: &[u8]) -> io::Result<(Pages, Pages)> {
    let (mut pages, mut land) = (Vec::new(), Vec::new());
    for entry in tar::Archive::new(body).entries()? {
        let mut entry = entry?;
        let name = entry.path()?.to_string_lossy().into_owned();
        let base = name.rsplit('/').next().unwrap_or(&name);
        if base.ends_with(".png") && !base.starts_with("._") {
            let mut data = Vec::new();
            entry.read_to_end(&mut data)?;
            let dir = name.trim_end_matches(base).trim_end_matches('/');
            let set = if dir.rsplit('/').next() == Some(api::LAND_DIR) {
                &mut land
            } else {
                &mut pages
            };
            set.push((name, data));
        }
    }
    let sorted = |mut v: Vec<(String, Vec<u8>)>| -> Pages {
        v.sort_by(|a, b| a.0.cmp(&b.0));
        v.into_iter().map(|(_, d)| d).collect()
    };
    Ok((sorted(pages), sorted(land)))
}

// ---------------------------------------------------------------- 界面

#[derive(Debug, PartialEq)]
enum Action {
    Next,
    Prev,
    /// 长按（[`LONG_PRESS`]）：阅读时回首页，首页上按在一行上是删除，别处是整屏全刷
    Hold(u32, u32),
    Tap(u32, u32),
    /// 退出，交给原生界面
    Exit,
}

enum View {
    Home {
        rows: Vec<home::Row>,
        /// 当前前光设置（读不到时为 None），状态行和调节面板都用它
        light: Option<Light>,
        /// 状态行末尾“前光”的可点区域
        light_button: eink::Rect,
        /// 右边缘翻页键标签的可点区域
        keys: eink::Rect,
        /// 前光调节面板是否打开
        panel: bool,
        /// 长按某一行后等待确认删除：那份文档的 id、那一行、DELETE 按钮
        confirm: Option<(String, eink::Rect, eink::Rect)>,
        minute: i64,
        hour: i64,
    },
    Doc {
        id: String,
        title: String,
        /// 用的是哪套页面（竖屏或横屏），屏幕也转到这个朝向
        rot: Rotation,
        /// 有横屏页面（2026-12-13 之后推送的才有），header 上才有 ROTATE
        land: bool,
        /// `rot` 那套的各页文件，翻到哪页读哪页（见 Store::load）
        pages: Vec<PathBuf>,
        page: usize,
        flips: u32,
        /// header 上的时间显示到哪一分钟
        minute: i64,
        /// `rot` 那套的目录（排版时生成，见 DocMeta::outline），没有就是空
        toc: Vec<Heading>,
        /// 导航屏（目录或页面网格）打开着时，是哪一个的第几屏
        nav: Option<Nav>,
        /// 已生成的缩略图（下标是页号），网格用；同时缓存在磁盘上（Store::thumb）
        thumbs: Vec<Option<GrayImage>>,
    },
}

/// 阅读时点 header 打开的导航屏，带显示的是第几屏
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Nav {
    Contents(usize),
    Pages(usize),
}

impl Nav {
    fn screen(self) -> usize {
        match self {
            Nav::Contents(s) | Nav::Pages(s) => s,
        }
    }

    fn with_screen(self, s: usize) -> Self {
        match self {
            Nav::Contents(_) => Nav::Contents(s),
            Nav::Pages(_) => Nav::Pages(s),
        }
    }
}

struct Ui {
    fb: Framebuffer,
    keys: InputDevice,
    touch: InputDevice,
    touch_map: TouchMap,
    tracker: TouchTracker,
    fonts: Fonts,
    store: Store,
    view: View,
    power: power::State,
    dir: PathBuf,
    settings: Settings,
    last_heartbeat: Option<Instant>,
    /// 上次有人操作的时刻，用于空闲自动休眠（单调时钟，挂起期间不计）
    last_active: Instant,
    /// 首页列表当前页（从 0 起）。打开文档时归零：它排到了最前
    list_page: usize,
    /// 缩略图后台线程
    thumbs: thumbs::Thumbs,
    /// 导航屏上次用的标签，下次打开还是它（不存盘）
    nav_tab: nav::Tab,
}

impl Ui {
    fn run(
        mut self,
        rx: mpsc::Receiver<Job>,
        power: mpsc::Receiver<power::Event>,
    ) -> io::Result<()> {
        loop {
            while let Ok(ev) = power.try_recv() {
                if let Err(e) = self.on_power(ev) {
                    log!("电源事件：{e}");
                }
            }
            // 刷新屏幕期间积攒的操作逐个处理，连点几下就算几下
            for action in self.poll_input()? {
                self.last_active = Instant::now();
                if let Action::Exit = action {
                    log!("用户长按 {EXIT_PRESS:?}：退出，恢复原生界面");
                    self.draw_message("正在切换到 Amazon 原生界面…")?;
                    return Ok(());
                }
                if let Err(e) = self.act(action) {
                    log!("{e}");
                }
            }
            if let Ok(job) = rx.try_recv() {
                // 截屏也在界面线程里做：在 HTTP 线程里读 framebuffer 会和画屏撞上，
                // 读到半新半旧的画面（2026-12-13 实测，误以为面板没画完）
                let result = if job.request == Request::Screen {
                    encode_screen_png(&self.fb).map(|png| (Response::Done, png))
                } else {
                    self.execute(job.request, &job.payload)
                        .map(|r| (r, Vec::new()))
                };
                let _ = job.reply.send(result.map_err(|e| e.to_string()));
            }
            if matches!(self.power, power::State::Awake) && self.last_active.elapsed() >= IDLE_SLEEP
            {
                log!("{} 分钟没有操作，自动休眠", IDLE_SLEEP.as_secs() / 60);
                if let Err(e) = self.on_power(power::Event::SleepRequested) {
                    log!("自动休眠：{e}");
                }
            }
            if self.last_heartbeat.is_none_or(|t| t.elapsed() >= HEARTBEAT) {
                self.last_heartbeat = Some(Instant::now());
                log!("心跳 {}", device::health());
            }
            // 休眠画面上不画东西：插着电时 powerd 停在 screenSaver 不挂起，这个循环照常在转
            if !matches!(self.power, power::State::Awake) {
                continue;
            }
            if let Err(e) = self.fill_grid() {
                log!("填缩略图：{e}");
            }
            if let Err(e) = self.tick_clock() {
                log!("刷新时钟：{e}");
            }
        }
    }

    fn on_power(&mut self, ev: power::Event) -> io::Result<()> {
        let (state, action) = self.power.on(&ev, Instant::now());
        if let power::Event::Other(line) = &ev {
            log!("powerd: {line}");
        } else {
            log!("电源事件 {ev:?} → {action:?}");
        }
        self.power = state;
        if !matches!(action, power::Action::Ignore) {
            // 进出休眠时丢掉进行中的触摸，见 TouchTracker::cancel
            self.tracker.cancel();
        }
        match action {
            power::Action::Sleep => {
                // powerd 没有真的挂起时（如插着 USB），15 分钟后再试，而不是每轮都试
                self.last_active = Instant::now();
                self.draw_sleep_screen()?;
                power::request_sleep()
            }
            power::Action::DrawSleepScreen => self.draw_sleep_screen(),
            power::Action::Wake => {
                self.last_active = Instant::now();
                power::prevent_sleep(true)?;
                self.redraw()?;
                log!("醒来后 {}", device::health());
                Ok(())
            }
            power::Action::Ignore => Ok(()),
        }
    }

    /// 执行 Mac 发来的请求（截屏除外，它在 run 里直接做）
    fn execute(&mut self, request: Request, payload: &[u8]) -> io::Result<Response> {
        Ok(match request {
            Request::Push { meta, show } => self.push(meta, show, payload)?,
            Request::Wallpaper => {
                self.set_wallpaper(payload)?;
                Response::Done
            }
            Request::Screen => return Err(io::Error::other("截屏由 run 直接处理")),
            Request::Remote(remote) => match remote {
                Remote::Status => Response::Status(self.status()?),
                Remote::Ls => Response::Docs(
                    self.store
                        .list()?
                        .into_iter()
                        .map(|d| DocInfo {
                            id: d.id,
                            meta: d.meta,
                            pages: d.pages,
                            read: d.read + 1,
                            time: d.time,
                        })
                        .collect(),
                ),
                Remote::Open { id } => {
                    self.last_active = Instant::now();
                    self.open(&id)?;
                    Response::Done
                }
                Remote::Rm { id } => {
                    self.store.remove(&id)?;
                    log!("删除推送 {id}");
                    match &self.view {
                        View::Doc { id: cur, .. } if *cur == id => self.go_home(true)?,
                        View::Home { .. } => self.go_home(false)?,
                        View::Doc { .. } => {}
                    }
                    Response::Done
                }
                Remote::Home => {
                    self.last_active = Instant::now();
                    self.go_home(true)?;
                    Response::Done
                }
                Remote::Light {
                    level,
                    warmth,
                    auto,
                } => {
                    let light = device::set_light(level, warmth, auto)?;
                    if level.is_some() || warmth.is_some() || auto.is_some() {
                        log!("前光 {light:?}");
                        self.light_changed(light)?;
                    }
                    Response::Light(light)
                }
                Remote::Sleep => {
                    log!("收到休眠请求");
                    self.on_power(power::Event::SleepRequested)?;
                    Response::Done
                }
                Remote::Caps => Response::Text(device::caps()?),
                Remote::Keys { next } => {
                    if let Some(next) = next {
                        self.set_next_key(next)?;
                    }
                    Response::Keys {
                        next: self.settings.next_key,
                    }
                }
            },
        })
    }

    fn push(&mut self, meta: DocMeta, show: bool, tar: &[u8]) -> io::Result<Response> {
        let (pages, land) =
            pages_from_tar(tar).map_err(|e| io::Error::other(format!("tar 解析失败：{e}")))?;
        if pages.is_empty() {
            return Err(io::Error::other("tar 里没有 .png"));
        }
        for (set, first) in [("", pages.first()), ("横屏", land.first())] {
            if let Some(png) = first {
                decode_png_gray(png)
                    .map_err(|e| io::Error::other(format!("{set}第 1 页 PNG 无法解码：{e}")))?;
            }
        }
        let (id, replaced) = self.store.save(&meta, &pages, &land)?;
        self.thumbs.queue(&id, Rotation::Portrait);
        if !land.is_empty() {
            self.thumbs.queue(&id, Rotation::Clockwise);
        }
        log!(
            "保存推送 {id} {:?}，{} 页，横屏 {} 页{}",
            meta.title,
            pages.len(),
            land.len(),
            if replaced.is_empty() {
                String::new()
            } else {
                format!("，替换了 {}", replaced.join(" "))
            }
        );
        // 正在看的那份被替换了：换成新版，停在按比例接上的那一页（store.save 已换算好）
        let reading_replaced = matches!(
            &self.view,
            View::Doc { id: cur, .. } if replaced.contains(cur)
        );
        if reading_replaced && !show {
            return self.open(&id).map(|()| Response::Pushed { id, replaced });
        }
        if show {
            self.last_active = Instant::now();
            // 新推送排在列表最前
            self.list_page = 0;
            self.open_at(&id, Some(0))?;
        } else if let View::Home { .. } = self.view {
            self.go_home(false)?;
        }
        Ok(Response::Pushed { id, replaced })
    }

    fn status(&self) -> io::Result<api::Status> {
        let power = device::power()?;
        let wifi = device::wifi()?;
        let (free_bytes, total_bytes) = device::storage()?;
        Ok(api::Status {
            version: env!("CARGO_PKG_VERSION").into(),
            view: match &self.view {
                View::Home { .. } => api::View::Home,
                View::Doc {
                    id,
                    title,
                    pages,
                    page,
                    rot,
                    ..
                } => api::View::Doc {
                    id: Some(id.clone()),
                    title: title.clone(),
                    page: page + 1,
                    pages: pages.len(),
                    landscape: *rot == Rotation::Clockwise,
                },
            },
            battery: power.battery,
            charging: power.charging,
            battery_temp: power.temp,
            wifi: wifi.state,
            signal: wifi.signal,
            free_bytes,
            total_bytes,
            light: device::light()?,
            lux: device::lux()?,
            idle_sleep_in: IDLE_SLEEP
                .saturating_sub(self.last_active.elapsed())
                .as_secs(),
            uptime: device::uptime(),
        })
    }

    fn set_wallpaper(&mut self, png: &[u8]) -> io::Result<()> {
        let path = self.dir.join("wallpaper.png");
        if png.is_empty() {
            match fs::remove_file(&path) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
            log!("已删除壁纸");
            return Ok(());
        }
        decode_png_gray(png).map_err(|e| io::Error::other(format!("壁纸 PNG 无法解码：{e}")))?;
        let tmp = path.with_extension("png.tmp");
        fs::write(&tmp, png)?;
        fs::rename(&tmp, &path)?;
        log!("已设置壁纸（{} 字节）", png.len());
        Ok(())
    }

    fn draw_sleep_screen(&mut self) -> io::Result<()> {
        // 壁纸和休眠画面是竖屏的；醒来后 redraw 会转回文档的朝向
        self.fb.set_rotation(Rotation::Portrait);
        let wallpaper = fs::read(self.dir.join("wallpaper.png"))
            .ok()
            .and_then(|png| match decode_png_gray(&png) {
                Ok(img) => Some(img),
                Err(e) => {
                    log!("壁纸无法解码，改用文字休眠画面：{e}");
                    None
                }
            });
        match wallpaper {
            Some(img) => {
                let bounds = self.fb.bounds();
                self.fb.fill(bounds, WHITE);
                let left = self.fb.width.saturating_sub(img.width) / 2;
                let top = self.fb.height.saturating_sub(img.height) / 2;
                self.fb.blit(left, top, img.width, img.height, &img.data);
            }
            None => home::draw_sleep(&mut self.fb, &self.fonts.text),
        }
        self.refresh(self.fb.bounds(), Waveform::Gc16, true)
    }

    /// 整屏重画当前视图（唤醒后屏幕上还是休眠画面）
    fn redraw(&mut self) -> io::Result<()> {
        match self.view {
            View::Home { .. } => self.go_home(true),
            View::Doc { nav: Some(n), .. } => self.open_nav(n),
            View::Doc { .. } => self.render_page(true),
        }
    }

    fn draw_message(&mut self, text: &str) -> io::Result<()> {
        self.fb.set_rotation(Rotation::Portrait);
        let bounds = self.fb.bounds();
        self.fb.fill(bounds, WHITE);
        let y = self.fb.height / 2 - 40;
        self.fonts
            .text
            .draw_centered(&mut self.fb, y, 48.0, text, BLACK);
        self.refresh(bounds, Waveform::Gc16, true)
    }

    fn act(&mut self, action: Action) -> io::Result<()> {
        match (&self.view, action) {
            (_, Action::Exit) => Ok(()),
            // 导航屏（目录、页面网格）：翻页键和左右滑动翻屏，点一项跳页，点分段条到那一屏，
            // 点标签切换目录和网格，‹ BACK 回到正在读的页
            (View::Doc { nav: Some(_), .. }, Action::Hold(..)) => self.go_home(true),
            (View::Doc { nav: Some(n), .. }, Action::Next) => {
                let n = *n;
                self.open_nav(n.with_screen(n.screen() + 1))
            }
            (View::Doc { nav: Some(n), .. }, Action::Prev) => match n.screen().checked_sub(1) {
                Some(s) => {
                    let n = n.with_screen(s);
                    self.open_nav(n)
                }
                None => Ok(()),
            },
            (View::Doc { nav: Some(n), .. }, Action::Tap(x, y)) => {
                let n = *n;
                self.nav_tap(n, x, y)
            }
            (View::Doc { .. }, Action::Next) => self.flip(1),
            (View::Doc { .. }, Action::Prev) => self.flip(-1),
            (View::Doc { .. }, Action::Hold(..)) => self.go_home(true),
            // header：HOME 回首页，ROTATE 切换横竖屏，点别处（标题、页码、进度条）打开导航屏；都不翻页
            (View::Doc { land, .. }, Action::Tap(x, y)) if y < header::TAP_ZONE => {
                if header::HOME_BUTTON.contains(x, y) {
                    self.go_home(true)
                } else if *land && header::rotate_button(self.fb.width).contains(x, y) {
                    self.rotate()
                } else {
                    let tab = self.nav_tab;
                    self.open_tab(tab)
                }
            }
            (View::Doc { .. }, Action::Tap(x, _)) => {
                self.flip(if x < self.fb.width / 3 { -1 } else { 1 })
            }
            // 首页：翻页键翻列表，长按整屏全刷（清残影），点文档打开，点“前光”打开调节面板
            (View::Home { .. }, Action::Next) => self.flip_list(1),
            (View::Home { .. }, Action::Prev) => self.flip_list(-1),
            // 长按一行：这一行换成删除确认；面板开着时行被挡住，长按只是整屏全刷
            (
                View::Home {
                    rows, panel: false, ..
                },
                Action::Hold(x, y),
            ) if rows.iter().any(|r| r.rect.contains(x, y)) => {
                let row = rows
                    .iter()
                    .find(|r| r.rect.contains(x, y))
                    .expect("上面判断过");
                let (id, rect, title) = (row.id.clone(), row.rect, row.title.clone());
                self.ask_delete(id, rect, &title)
            }
            (View::Home { .. }, Action::Hold(..)) => self.go_home(true),
            // 等待确认删除时：点 DELETE 删，点别处取消
            (
                View::Home {
                    confirm: Some((id, row, button)),
                    ..
                },
                Action::Tap(x, y),
            ) => {
                let (id, row) = (id.clone(), *row);
                if button.contains(x, y) {
                    self.store.remove(&id)?;
                    log!("在首页删除 {id}");
                    self.go_home(false)
                } else {
                    self.draw_home();
                    self.refresh(row, Waveform::Gc16, false)
                }
            }
            // 面板打开时：点面板里的格子调节，点面板外任何地方只关面板（不会顺带打开下面的文档）
            (
                View::Home {
                    panel: true, light, ..
                },
                Action::Tap(x, y),
            ) => {
                let light = *light;
                if !light_panel::PANEL.contains(x, y) {
                    return self.close_panel();
                }
                let (level, warmth, auto) = match light_panel::hit(x, y) {
                    None => return Ok(()),
                    Some(light_panel::Hit::Done) => return self.close_panel(),
                    Some(light_panel::Hit::Level(v)) => (Some(v), None, None),
                    Some(light_panel::Hit::Warmth(v)) => (None, Some(v), None),
                    Some(light_panel::Hit::Auto) => {
                        let cur = match light {
                            Some(l) => l,
                            None => device::light()?,
                        };
                        (None, None, Some(!cur.auto))
                    }
                };
                let light = device::set_light(level, warmth, auto)?;
                log!("前光面板 → {light:?}");
                self.light_changed(light)
            }
            (
                View::Home {
                    rows,
                    light_button,
                    keys,
                    ..
                },
                Action::Tap(x, y),
            ) => {
                if light_button.contains(x, y) {
                    return self.open_panel();
                }
                if keys.contains(x, y) {
                    let next = self.settings.next_key.other();
                    return self.set_next_key(next);
                }
                let doc = rows
                    .iter()
                    .find(|r| r.rect.contains(x, y))
                    .map(|r| r.id.clone());
                match doc {
                    Some(id) => self.open(&id),
                    None => Ok(()),
                }
            }
        }
    }

    fn open(&mut self, id: &str) -> io::Result<()> {
        self.open_at(id, None)
    }

    fn ask_delete(&mut self, id: String, row: eink::Rect, title: &str) -> io::Result<()> {
        // 上一行还在等确认：先恢复它
        if let View::Home {
            confirm: Some((_, old, _)),
            ..
        } = self.view
        {
            self.draw_home();
            self.refresh(old, Waveform::Gc16, false)?;
        }
        let button = home::draw_confirm(&mut self.fb, &self.fonts, row, title);
        if let View::Home { confirm, .. } = &mut self.view {
            *confirm = Some((id, row, button));
        }
        self.refresh(row, Waveform::Gc16, false)
    }

    /// 打开文档，从第 `start` 页（None 时是上次读到的页）开始。按设定用横屏或竖屏，
    /// 文档没有横屏页面时用竖屏
    fn open_at(&mut self, id: &str, start: Option<usize>) -> io::Result<()> {
        let land = self.store.has_land(id);
        let rot = if self.settings.landscape && land {
            Rotation::Clockwise
        } else {
            Rotation::Portrait
        };
        let (meta, pages, read) = self.store.load(id, rot)?;
        // 推送之前就存在的文档还没有缩略图
        self.thumbs.queue(id, rot);
        let page = start.unwrap_or(read).min(pages.len() - 1);
        // 打开也算读过：列表按最近读的排序，回首页时它在最前
        if let Err(e) = self.store.touch(id) {
            log!("记录打开时刻失败：{e}");
        }
        self.list_page = 0;
        let toc = match rot {
            Rotation::Portrait => meta.outline,
            Rotation::Clockwise => meta.outline_land,
        };
        log!(
            "显示 {:?}，{:?}，共 {} 页，目录 {} 项，从第 {} 页开始",
            meta.title,
            rot,
            pages.len(),
            toc.len(),
            page + 1
        );
        self.view = View::Doc {
            id: id.to_owned(),
            title: meta.title,
            rot,
            land,
            toc,
            thumbs: pages.iter().map(|_| None).collect(),
            pages,
            page,
            flips: 0,
            minute: clock::minute(),
            nav: None,
        };
        self.render_page(true)
    }

    /// 切换横竖屏：记住设定，换成另一套页面，停在换算过来的同一处（见 store::map_page）
    fn rotate(&mut self) -> io::Result<()> {
        let View::Doc { id, rot, page, .. } = &self.view else {
            return Ok(());
        };
        let (id, rot, page) = (id.clone(), *rot, *page);
        // 打开后翻过页才记；没动过就留着原来的记录，来回切换不会漂
        if self.store.read(&id, rot)? != page {
            self.store.set_read(&id, rot, page)?;
        }
        self.settings.landscape = rot == Rotation::Portrait;
        self.settings.save(&self.dir)?;
        log!(
            "阅读改为{}",
            if self.settings.landscape {
                "横屏"
            } else {
                "竖屏"
            }
        );
        self.open(&id)
    }

    /// 打开导航屏的某个标签，停在正在读的位置：目录停在当前节那一屏，网格停在当前页那一屏。
    /// 没有目录的文档只有网格
    fn open_tab(&mut self, tab: nav::Tab) -> io::Result<()> {
        let View::Doc { toc, page, rot, .. } = &self.view else {
            return Ok(());
        };
        let n = if tab == nav::Tab::Contents && !toc.is_empty() {
            let f = nav::Frame::of(*rot);
            Nav::Contents(toc::screen_of(f, toc::current(toc, *page).unwrap_or(0)))
        } else {
            Nav::Pages(grid::layout(*rot).screen_of(*page))
        };
        self.open_nav(n)
    }

    fn open_nav(&mut self, n: Nav) -> io::Result<()> {
        match n {
            Nav::Contents(s) => self.open_toc(s),
            Nav::Pages(s) => self.open_grid(s),
        }
    }

    fn open_toc(&mut self, screen: usize) -> io::Result<()> {
        let View::Doc {
            toc,
            pages,
            page,
            nav,
            rot,
            ..
        } = &mut self.view
        else {
            return Ok(());
        };
        let f = nav::Frame::of(*rot);
        if screen >= toc::screens(f, toc.len()) {
            return Ok(()); // 已经是最后一屏
        }
        *nav = Some(Nav::Contents(screen));
        self.fb.set_rotation(*rot);
        toc::draw(&mut self.fb, &self.fonts, toc, screen, *page, pages.len());
        self.refresh(self.fb.bounds(), Waveform::Gc16, true)
    }

    fn nav_tap(&mut self, n: Nav, x: u32, y: u32) -> io::Result<()> {
        let View::Doc {
            toc, pages, rot, ..
        } = &self.view
        else {
            return Ok(());
        };
        let (f, l) = (nav::Frame::of(*rot), grid::layout(*rot));
        let screens = match n {
            Nav::Contents(_) => toc::screens(f, toc.len()),
            Nav::Pages(_) => l.screens(pages.len()),
        };
        match nav::hit(f, x, y, !toc.is_empty(), screens) {
            Some(nav::Hit::Back) => return self.close_nav(),
            Some(nav::Hit::Tab(tab)) => {
                let same = matches!(
                    (tab, n),
                    (nav::Tab::Contents, Nav::Contents(_)) | (nav::Tab::Pages, Nav::Pages(_))
                );
                if same {
                    return Ok(());
                }
                self.nav_tab = tab;
                return self.open_tab(tab);
            }
            Some(nav::Hit::Screen(i)) if i != n.screen() => return self.open_nav(n.with_screen(i)),
            Some(nav::Hit::Screen(_)) => return Ok(()),
            None => {}
        }
        let target = match n {
            Nav::Contents(s) => toc::hit(f, x, y, s, toc.len()).map(|i| toc[i].page),
            Nav::Pages(s) => l.hit(x, y, s, pages.len()),
        };
        match target {
            // 目录里的页码来自排版，防一下越界（如同 key 替换后页数变了）
            Some(p) => self.jump(p.min(pages.len().saturating_sub(1))),
            None => Ok(()),
        }
    }

    /// 打开（或翻到）页面网格的第 `screen` 屏：画出已有的缩略图，缺的让后台线程先做，
    /// 做好了由 [`Ui::fill_grid`] 填上。界面线程不现场生成，免得卡住几秒不响应
    fn open_grid(&mut self, screen: usize) -> io::Result<()> {
        let View::Doc {
            id,
            title,
            toc,
            pages,
            page,
            nav,
            rot,
            ..
        } = &mut self.view
        else {
            return Ok(());
        };
        let l = grid::layout(*rot);
        if screen >= l.screens(pages.len()) {
            return Ok(()); // 已经是最后一屏
        }
        *nav = Some(Nav::Pages(screen));
        self.fb.set_rotation(*rot);
        grid::draw_frame(
            &mut self.fb,
            &self.fonts,
            title,
            toc,
            screen,
            pages.len(),
            *page,
        );
        let first = screen * l.per_screen();
        let last = (first + l.per_screen()).min(pages.len());
        self.thumbs.first(id, *rot, first..last);
        self.draw_cached_thumbs(true);
        self.refresh(self.fb.bounds(), Waveform::Gc16, true)
    }

    /// 把当前这屏的缩略图画上：`all` 时画全部已有的（整屏重画），否则只画缓存里新出现的。
    /// 返回新画的格子
    fn draw_cached_thumbs(&mut self, all: bool) -> Vec<usize> {
        let View::Doc {
            id,
            pages,
            nav: Some(Nav::Pages(screen)),
            thumbs,
            rot,
            ..
        } = &mut self.view
        else {
            return Vec::new();
        };
        let l = grid::layout(*rot);
        let first = *screen * l.per_screen();
        let last = (first + l.per_screen()).min(pages.len());
        let mut drawn = Vec::new();
        for (slot, thumb) in thumbs[first..last].iter_mut().enumerate() {
            let fresh = thumb.is_none();
            if fresh {
                *thumb = self
                    .store
                    .thumb(id, *rot, first + slot)
                    .and_then(|png| decode_png_gray(&png).ok());
            }
            if let Some(img) = thumb {
                if fresh || all {
                    grid::draw_thumb(&mut self.fb, slot, img);
                    drawn.push(slot);
                }
            }
        }
        drawn
    }

    /// 网格开着时每轮看一次缓存：后台生成好了就画上，只刷新那一格
    fn fill_grid(&mut self) -> io::Result<()> {
        // 网格开着时屏幕已经转到文档的朝向
        let l = grid::layout(self.fb.rotation());
        for slot in self.draw_cached_thumbs(false) {
            self.refresh(l.cell(slot), Waveform::Gc16, false)?;
        }
        Ok(())
    }

    fn close_nav(&mut self) -> io::Result<()> {
        if let View::Doc { nav, .. } = &mut self.view {
            *nav = None;
        }
        self.render_page(true)
    }

    /// 从导航屏跳到第 `target` 页
    fn jump(&mut self, target: usize) -> io::Result<()> {
        let View::Doc {
            id,
            page,
            nav,
            flips,
            rot,
            ..
        } = &mut self.view
        else {
            return Ok(());
        };
        *nav = None;
        *page = target;
        *flips = 0;
        if let Err(e) = self.store.set_read(id, *rot, target) {
            log!("记录阅读位置失败：{e}");
        }
        self.render_page(true)
    }

    fn flip(&mut self, delta: isize) -> io::Result<()> {
        let View::Doc {
            id,
            pages,
            page,
            flips,
            rot,
            ..
        } = &mut self.view
        else {
            return Err(io::Error::other("当前在首页，没有可翻的文档"));
        };
        let target = *page as isize + delta;
        if target < 0 || target as usize >= pages.len() {
            return Ok(()); // 已经是第一页/最后一页
        }
        *page = target as usize;
        *flips += 1;
        if let Err(e) = self.store.set_read(id, *rot, *page) {
            log!("记录阅读位置失败：{e}");
        }
        let full = *flips % FULL_REFRESH_EVERY == 0;
        self.render_page(full)
    }

    fn render_page(&mut self, full: bool) -> io::Result<()> {
        let View::Doc {
            title,
            pages,
            page,
            rot,
            land,
            ..
        } = &self.view
        else {
            unreachable!("只在文档视图调用")
        };
        let img = fs::read(&pages[*page])
            .and_then(|png| decode_png_gray(&png))
            .map_err(|e| io::Error::other(format!("第 {} 页：{e}", page + 1)))?;
        self.fb.set_rotation(*rot);
        let bounds = self.fb.bounds();
        self.fb.fill(bounds, WHITE);
        let left = self.fb.width.saturating_sub(img.width) / 2;
        // 新排版的页面放得下 header 下面的区域，就画在那里；旧文档是整屏高，header 盖住它的上边距
        let page_h = self.fb.height - api::HEADER_H;
        let top = if img.height <= page_h {
            api::HEADER_H + (page_h - img.height) / 2
        } else {
            self.fb.height.saturating_sub(img.height) / 2
        };
        self.fb.blit(left, top, img.width, img.height, &img.data);
        header::draw(&mut self.fb, &self.fonts, title, *page, pages.len(), *land);
        self.refresh(bounds, Waveform::Gc16, full)
    }

    fn go_home(&mut self, full: bool) -> io::Result<()> {
        self.draw_home();
        self.refresh(self.fb.bounds(), Waveform::Gc16, full)
    }

    /// 把首页（面板关着）画进 framebuffer，不刷新屏幕。首页始终竖屏
    fn draw_home(&mut self) {
        self.fb.set_rotation(Rotation::Portrait);
        let docs = self.store.list().unwrap_or_else(|e| {
            log!("读取文档列表失败：{e}");
            Vec::new()
        });
        self.list_page = self.list_page.min(home::list_pages(docs.len()) - 1);
        let light = device::light().map_err(|e| log!("读取前光：{e}")).ok();
        let hits = home::draw(
            &mut self.fb,
            &self.fonts,
            &docs,
            self.list_page,
            light,
            self.settings.next_key,
        );
        let minute = clock::minute();
        self.view = View::Home {
            rows: hits.rows,
            light,
            light_button: hits.light,
            keys: hits.keys,
            panel: false,
            confirm: None,
            minute,
            hour: minute / 60,
        };
    }

    /// 设定哪个翻页键是下一页：存盘，在首页时只重画右边缘的标签
    fn set_next_key(&mut self, next: PageKey) -> io::Result<()> {
        self.settings.next_key = next;
        self.settings.save(&self.dir)?;
        log!("翻页键：下一页是 {next:?}");
        if let View::Home { .. } = self.view {
            let region = home::draw_keys(&mut self.fb, &self.fonts, next);
            self.refresh(region, Waveform::Gl16, false)?;
        }
        Ok(())
    }

    fn open_panel(&mut self) -> io::Result<()> {
        let View::Home { light, panel, .. } = &mut self.view else {
            return Ok(());
        };
        let cur = match *light {
            Some(l) => l,
            None => device::light()?,
        };
        *light = Some(cur);
        *panel = true;
        light_panel::draw(&mut self.fb, &self.fonts, cur);
        self.refresh(light_panel::PANEL, Waveform::Gc16, false)
    }

    /// 关面板：重画首页，只刷新面板盖住的那块（其余部分没变）
    fn close_panel(&mut self) -> io::Result<()> {
        self.draw_home();
        self.refresh(light_panel::PANEL, Waveform::Gc16, false)
    }

    /// 前光改了（面板上点的，或 `kindle light`）：在首页时更新状态行，面板开着就也重画面板
    fn light_changed(&mut self, new: Light) -> io::Result<()> {
        let View::Home {
            light,
            light_button,
            panel,
            ..
        } = &mut self.view
        else {
            return Ok(());
        };
        *light = Some(new);
        *light_button = home::draw_clock(&mut self.fb, &self.fonts, Some(new));
        let panel = *panel;
        self.refresh(home::CLOCK, Waveform::Gl16, false)?;
        if panel {
            light_panel::draw(&mut self.fb, &self.fonts, new);
            self.refresh(light_panel::PANEL, Waveform::Gl16, false)?;
        }
        Ok(())
    }

    fn flip_list(&mut self, delta: isize) -> io::Result<()> {
        let total = home::list_pages(self.store.list()?.len());
        let target = self.list_page as isize + delta;
        if target < 0 || target as usize >= total {
            return Ok(());
        }
        self.list_page = target as usize;
        self.go_home(false)
    }

    /// 首页上每分钟更新时钟；每小时整屏全刷一次清残影。
    fn tick_clock(&mut self) -> io::Result<()> {
        if let View::Doc {
            title,
            pages,
            page,
            minute,
            nav,
            land,
            ..
        } = &mut self.view
        {
            // 导航屏的顶栏没有时间
            if nav.is_some() {
                return Ok(());
            }
            let now = clock::minute();
            if now == *minute {
                return Ok(());
            }
            *minute = now;
            header::draw(&mut self.fb, &self.fonts, title, *page, pages.len(), *land);
            let region = header::rect(self.fb.width);
            return self.refresh(region, Waveform::Gl16, false);
        }
        let View::Home {
            minute,
            hour,
            light,
            light_button,
            ..
        } = &mut self.view
        else {
            return Ok(());
        };
        let now = clock::minute();
        if now == *minute {
            return Ok(());
        }
        *minute = now;
        if now / 60 != *hour {
            return self.go_home(true);
        }
        *light_button = home::draw_clock(&mut self.fb, &self.fonts, *light);
        self.refresh(home::CLOCK, Waveform::Gl16, false)
    }

    fn refresh(&mut self, region: eink::Rect, wf: Waveform, full: bool) -> io::Result<()> {
        let mode = if full {
            UpdateMode::Full
        } else {
            UpdateMode::Partial
        };
        let marker = self.fb.refresh(region, wf, mode)?;
        self.fb.wait(marker)
    }

    fn poll_input(&mut self) -> io::Result<Vec<Action>> {
        let ready = input::poll(&[&self.keys, &self.touch], TICK_MS)?;
        if let power::State::Sleeping { .. } = self.power {
            // 按下电源键到真正挂起约 2 分钟，这期间碰到屏幕或按键都不算操作
            if ready[0] {
                self.keys.read_events()?;
            }
            if ready[1] {
                self.touch.read_events()?;
            }
            return Ok(Vec::new());
        }
        let mut actions = Vec::new();
        if ready[0] {
            for ev in self.keys.read_events()? {
                if ev.kind == EV_KEY && ev.value == 1 {
                    if let code @ (KEY_PAGEDOWN | KEY_PAGEUP) = ev.code {
                        let rot = self.fb.rotation();
                        let action = page_action(code, self.settings.next_key, rot);
                        log!("按键 {code}（{rot:?}）→ {action:?}");
                        actions.push(action);
                    }
                }
            }
        }
        if ready[1] {
            for ev in self.touch.read_events()? {
                if let Some(t) = self.tracker.feed(ev) {
                    // 触摸屏给的是物理（竖屏）坐标，换成当前朝向的逻辑坐标
                    let (x, y) = self.touch_map.to_screen(t.x, t.y);
                    let (x, y) = self.fb.to_logical(x, y);
                    let (ex, ey) = self.touch_map.to_screen(t.end_x, t.end_y);
                    let (ex, ey) = self.fb.to_logical(ex, ey);
                    let action = touch_action((x, y), (ex, ey), t.held);
                    log!(
                        "触摸 屏幕 ({x}, {y}) → ({ex}, {ey}) 按住 {:?} → {action:?}",
                        t.held
                    );
                    actions.extend(action);
                }
            }
        }
        Ok(actions)
    }
}

/// 一次触摸 → 动作。按住 [`EXIT_PRESS`] 一律是退出：这是回到 Amazon 界面的最后出口，
/// 手指按久了难免滑开一点，不能因此失效。其余情况下移动超过 [`SWIPE_MIN`] 就是滑动，
/// 不论按了多久（慢慢滑也算）：往左滑是下一页（像翻纸），往右滑是上一页；竖着滑不做任何事
fn touch_action(down: (u32, u32), up: (u32, u32), held: Duration) -> Option<Action> {
    if held >= EXIT_PRESS {
        return Some(Action::Exit);
    }
    let dx = up.0 as i64 - down.0 as i64;
    let dy = up.1 as i64 - down.1 as i64;
    if dx.unsigned_abs().max(dy.unsigned_abs()) >= u64::from(SWIPE_MIN) {
        return match dx.abs() > 2 * dy.abs() {
            true if dx < 0 => Some(Action::Next),
            true => Some(Action::Prev),
            false => None,
        };
    }
    Some(if held >= LONG_PRESS {
        Action::Hold(down.0, down.1)
    } else {
        Action::Tap(down.0, down.1)
    })
}

/// 翻页键 → 动作。竖握、按键在右侧时上键发 KEY_PAGEUP、下键发 KEY_PAGEDOWN
/// （2026-12-13 dmesg 实测，见 docs/device.md；内核会随握持方向调换两个码）。
/// 竖屏时哪个是下一页按设定；横屏（顺时针转 90 度）时两个键到了下边，右边那个是下一页
fn page_action(code: u16, next_key: PageKey, rot: Rotation) -> Action {
    let key = if code == KEY_PAGEUP {
        PageKey::Top
    } else {
        PageKey::Bottom
    };
    let next_key = match rot {
        Rotation::Portrait => next_key,
        Rotation::Clockwise => LAND_NEXT_KEY,
    };
    if key == next_key {
        Action::Next
    } else {
        Action::Prev
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swipes_flip_and_small_moves_are_taps() {
        let ms = Duration::from_millis;
        assert_eq!(
            touch_action((900, 800), (300, 820), ms(200)),
            Some(Action::Next)
        );
        assert_eq!(
            touch_action((300, 800), (900, 780), ms(200)),
            Some(Action::Prev)
        );
        // 慢慢滑也是滑动，不是长按
        assert_eq!(
            touch_action((900, 800), (300, 800), ms(1500)),
            Some(Action::Next)
        );
        // 竖着滑：什么也不做
        assert_eq!(touch_action((600, 1200), (620, 400), ms(200)), None);
        // 手指抖一下仍是点击
        assert_eq!(
            touch_action((600, 800), (640, 830), ms(90)),
            Some(Action::Tap(600, 800))
        );
        assert_eq!(
            touch_action((600, 800), (600, 800), ms(900)),
            Some(Action::Hold(600, 800))
        );
        assert_eq!(
            touch_action((600, 800), (600, 800), ms(6000)),
            Some(Action::Exit)
        );
        // 按住 5 秒退出时手指滑开了 1 cm 多：仍是退出
        assert_eq!(
            touch_action((600, 800), (760, 800), ms(6000)),
            Some(Action::Exit)
        );
    }

    #[test]
    fn tar_splits_portrait_and_landscape_pages() {
        let mut b = tar::Builder::new(Vec::new());
        for (name, data) in [
            ("p02.png", "2"),
            ("land/p01.png", "L1"),
            ("p01.png", "1"),
            ("land/p02.png", "L2"),
            ("._p03.png", "macOS 的附带文件"),
        ] {
            let mut h = tar::Header::new_gnu();
            h.set_size(data.len() as u64);
            h.set_cksum();
            b.append_data(&mut h, name, data.as_bytes()).unwrap();
        }
        let (pages, land) = pages_from_tar(&b.into_inner().unwrap()).unwrap();
        assert_eq!(pages, [b"1".to_vec(), b"2".to_vec()]);
        assert_eq!(land, [b"L1".to_vec(), b"L2".to_vec()]);
    }

    #[test]
    fn page_keys_follow_setting() {
        // 上键发 KEY_PAGEUP，下键发 KEY_PAGEDOWN
        let p = Rotation::Portrait;
        assert_eq!(page_action(KEY_PAGEUP, PageKey::Top, p), Action::Next);
        assert_eq!(page_action(KEY_PAGEDOWN, PageKey::Top, p), Action::Prev);
        assert_eq!(page_action(KEY_PAGEUP, PageKey::Bottom, p), Action::Prev);
        assert_eq!(page_action(KEY_PAGEDOWN, PageKey::Bottom, p), Action::Next);
        // 横屏不看设定
        let l = Rotation::Clockwise;
        for setting in [PageKey::Top, PageKey::Bottom] {
            assert_eq!(page_action(KEY_PAGEUP, setting, l), Action::Next);
            assert_eq!(page_action(KEY_PAGEDOWN, setting, l), Action::Prev);
        }
    }
}
