//! Hello world：接管屏幕显示文字，翻页键计数（局部刷新），点一下屏幕退出。
//!
//! 需要先暂停 Amazon 的 framework，否则它会把屏幕画回去：用 scripts/kindle/run.sh 启动。

use std::io;
use std::process::ExitCode;

use eink::input::{
    self, InputDevice, ABS_MT_TRACKING_ID, BTN_TOUCH, EV_ABS, EV_KEY, KEYS_DEVICE, KEY_PAGEDOWN,
    KEY_PAGEUP, TOUCH_DEVICE,
};
use eink::text::Font;
use eink::{Framebuffer, Rect, UpdateMode, Waveform, BLACK, WHITE};

const FONT_PATH: &str = "/usr/java/lib/fonts/STHeitiMedium.ttf";

const COUNTER_TOP: u32 = 860;
const COUNTER_PX: f32 = 64.0;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("hello: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> io::Result<()> {
    eink::session::ensure_native_ui_stopped()?;
    let mut fb = Framebuffer::open("/dev/fb0")?;
    eprintln!("framebuffer: {}", fb.describe());
    let font = Font::load(FONT_PATH)?;
    eprintln!("字体已加载，{}", rss());

    let mut keys = InputDevice::open_by_name(KEYS_DEVICE)?;
    let mut touch = InputDevice::open_by_name(TOUCH_DEVICE)?;
    keys.grab()?;
    touch.grab()?;
    eprintln!(
        "输入: {}={}, {}={}",
        keys.name, keys.path, touch.name, touch.path
    );

    draw_static(&mut fb, &font);
    let mut counts = Counts::default();
    draw_counter(&mut fb, &font, &counts);
    let t = std::time::Instant::now();
    let m = fb.refresh(fb.bounds(), Waveform::Gc16, UpdateMode::Full)?;
    fb.wait(m)?;
    eprintln!("全屏 GC16 刷新完成，用时 {:?}，{}", t.elapsed(), rss());

    loop {
        let ready = input::poll(&[&keys, &touch], -1)?;
        if ready[0] {
            for ev in keys.read_events()? {
                if ev.kind != input::EV_SYN {
                    eprintln!("  keys  {ev:?}");
                }
                // value: 1 按下，0 松开，2 长按重复
                if ev.kind != EV_KEY || ev.value != 1 {
                    continue;
                }
                match ev.code {
                    KEY_PAGEUP => counts.up += 1,
                    KEY_PAGEDOWN => counts.down += 1,
                    other => {
                        eprintln!("未知按键 {other}");
                        continue;
                    }
                }
                let region = draw_counter(&mut fb, &font, &counts);
                let t = std::time::Instant::now();
                let m = fb.refresh(region, Waveform::Gl16, UpdateMode::Partial)?;
                fb.wait(m)?;
                eprintln!(
                    "按键 {} → {counts:?}，局部 GL16 刷新 {:?}",
                    ev.code,
                    t.elapsed()
                );
            }
        }
        if ready[1] {
            // 松手时才退出，免得按下事件之后 framework 收到一个没有开头的抬起事件
            let events = touch.read_events()?;
            for ev in events
                .iter()
                .filter(|e| e.kind == EV_KEY || (e.kind == EV_ABS && e.code == ABS_MT_TRACKING_ID))
            {
                eprintln!("  touch {ev:?}");
            }
            let released = events.iter().any(|ev| {
                (ev.kind == EV_KEY && ev.code == BTN_TOUCH && ev.value == 0)
                    || (ev.kind == EV_ABS && ev.code == ABS_MT_TRACKING_ID && ev.value == -1)
            });
            if released {
                eprintln!("触摸 → 退出");
                break;
            }
        }
    }

    fb.fill(fb.bounds(), WHITE);
    let mid = fb.height / 2 - 40;
    font.draw_centered(&mut fb, mid, 56.0, "再见", BLACK);
    let m = fb.refresh(fb.bounds(), Waveform::Gc16, UpdateMode::Full)?;
    fb.wait(m)?;
    Ok(())
}

#[derive(Debug, Default)]
struct Counts {
    up: u32,
    down: u32,
}

fn draw_static(fb: &mut Framebuffer, font: &Font) {
    fb.fill(fb.bounds(), WHITE);
    // 细边框，确认坐标和可见区对得上
    let (w, h) = (fb.width, fb.height);
    for r in [
        Rect::new(40, 40, w - 80, 4),
        Rect::new(40, h - 44, w - 80, 4),
        Rect::new(40, 40, 4, h - 80),
        Rect::new(w - 44, 40, 4, h - 80),
    ] {
        fb.fill(r, BLACK);
    }
    font.draw_centered(fb, 300, 120.0, "你好，Kindle", BLACK);
    font.draw_centered(fb, 500, 52.0, "这块屏幕现在归我们管了", 0x40);
    font.draw_centered(fb, 1360, 44.0, "按翻页键试试局部刷新", 0x60);
    font.draw_centered(fb, 1440, 44.0, "点一下屏幕退出", 0x60);
}

/// 重画计数那一行，返回需要刷新的区域
fn draw_counter(fb: &mut Framebuffer, font: &Font, c: &Counts) -> Rect {
    let region = Rect::new(
        60,
        COUNTER_TOP,
        fb.width - 120,
        font.line_height(COUNTER_PX) + 20,
    );
    fb.fill(region, WHITE);
    let text = format!("上一页 × {}    下一页 × {}", c.up, c.down);
    font.draw_centered(fb, COUNTER_TOP + 10, COUNTER_PX, &text, BLACK);
    region
}

/// 当前和峰值常驻内存，设备只有 482MB，要盯着
fn rss() -> String {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let field = |k: &str| {
        status
            .lines()
            .find(|l| l.starts_with(k))
            .map_or("?", |l| l[k.len()..].trim())
            .to_owned()
    };
    format!("RSS {}（峰值 {}）", field("VmRSS:"), field("VmHWM:"))
}
