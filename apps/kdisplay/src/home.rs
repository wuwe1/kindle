//! 首页：时间、日期、电量、IP、前光入口（点开调节面板，见 light_panel.rs），推送过的文档列表
//! （最近读过或推送的在前；点一下打开，长按删除，翻页键翻列表）。

use std::ffi::CStr;

use eink::text::Font;
use eink::{Framebuffer, Rect, BLACK, WHITE};
use kindle_api::{Light, PageKey};

use crate::clock::{local, now_secs};
use crate::device;
use crate::fonts::Fonts;
use crate::store::Doc;

const MARGIN: u32 = 80;
/// 内容宽度（屏宽减两边边距）
const W: u32 = 1264 - 2 * MARGIN;
pub const GRAY: u8 = 0x60;
const LIGHT: u8 = 0xb0;
const WEEKDAYS: [&str; 7] = ["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT"];

// 版面（自上而下）：顶栏、时钟、四列读数、列表、底栏
const TOP_BAR: u32 = 56;
const RULE_1: u32 = 104;
/// 时钟数字的顶端。Plex 的数字高约为 px 的 0.546、ascent 约 0.788，
/// 所以从 DIGITS_TOP − (0.788 − 0.546) × px 开始画，数字顶端才落在这里
const DIGITS_TOP: u32 = 150;
const CLOCK_PX: f32 = 420.0;
const RULE_2: u32 = 430;
const READOUT_TOP: u32 = 460;
const METER_TOP: u32 = 586;
/// 时钟和读数：每分钟只局部刷新这一块。右边只到内容区边缘，右边缘留白归翻页键标签（[`EDGE`]）
pub const CLOCK: Rect = Rect::new(0, 40, MARGIN + W, 590);
const LIST_RULE: u32 = 640;
const LIST_HEADER: u32 = 664;
/// 第一行标题的位置（每行的可点区域从它上面 20 像素开始）
const FIRST_ROW: u32 = 730;
const ROW_H: u32 = 120;
/// 每页列表行数
pub const ROWS_PER_PAGE: usize = 7;
const BOTTOM_RULE: u32 = 1586;
const BOTTOM_BAR: u32 = 1606;
/// 四列读数的列宽
const COL: u32 = W / 4;
/// 两个实体翻页键的中心正对的屏幕 y 坐标，和按键的长度（竖握、按键在右侧）。
/// 标定（2026-12-13）：从正面拍一张首页的照片，用列表分隔线（屏幕 y 已知）换算比例，
/// 量出按键在照片里的位置再换算到屏幕坐标。照片比在屏幕边缘对着按键点准：
/// 实测点的位置偏到了标签上
const KEY_TOP_Y: u32 = 668;
const KEY_BOTTOM_Y: u32 = 1014;
const KEY_LEN: u32 = 156;
/// 丝印标签所在的右边缘留白（内容区右边到屏幕边）
const EDGE: Rect = Rect::new(
    MARGIN + W,
    KEY_TOP_Y - 100,
    1264 - MARGIN - W,
    KEY_BOTTOM_Y - KEY_TOP_Y + 200,
);
// 编译期检查布局：各块互不重叠
const _: () = {
    assert!(
        CLOCK.top + CLOCK.height <= LIST_RULE,
        "时钟区压住了列表：调小 CLOCK"
    );
    assert!(
        FIRST_ROW - 20 + ROWS_PER_PAGE as u32 * ROW_H <= BOTTOM_RULE,
        "列表压住了底栏：减少 ROWS_PER_PAGE 或 ROW_H"
    );
    // 时钟每分钟重画时先整块涂白，和标签区重叠就会擦掉一截竖线（2026-12-13 实际出过）
    assert!(
        !CLOCK.intersects(&EDGE),
        "时钟区和翻页键标签区重叠：CLOCK 的右边不要超过内容区（MARGIN + W）"
    );
};

/// 首页上能点的东西
pub struct Hits {
    pub rows: Vec<Row>,
    /// 读数里的 LIGHT 一列，点开调节面板
    pub light: Rect,
    /// 右边缘的翻页键标签，点一下对调上下键
    pub keys: Rect,
}

/// 首页上可点击的一行
pub struct Row {
    pub rect: Rect,
    pub id: String,
    pub title: String,
}

/// 长按一行后，这一行换成删除确认：灰色的标题，右边 `CANCEL` 和带框的 `DELETE`。
/// 返回 `DELETE` 的可点区域；点别处都算取消。调用方负责刷新 `row`
pub fn draw_confirm(fb: &mut Framebuffer, fonts: &Fonts, row: Rect, title: &str) -> Rect {
    fb.fill(row, WHITE);
    let (bw, bh) = (200, 76);
    let button = Rect::new(
        row.left + row.width - bw,
        row.top + (row.height - bh) / 2,
        bw,
        bh,
    );
    crate::nav::outline(fb, button, 3, BLACK);
    let dw = fonts.label.measure(28.0, "DELETE");
    fonts.label.draw(
        fb,
        button.left + (bw - dw) / 2,
        button.top + (bh - 28) / 2 - 4,
        28.0,
        "DELETE",
        BLACK,
    );
    let cw = fonts.label.measure(28.0, "CANCEL");
    let cx = button.left - 48 - cw;
    fonts
        .label
        .draw(fb, cx, button.top + (bh - 28) / 2 - 4, 28.0, "CANCEL", GRAY);
    let title_x = row.left + 76;
    let max_w = cx.saturating_sub(title_x + 40);
    fonts.text.draw(
        fb,
        title_x,
        row.top + 20,
        42.0,
        &fit(&fonts.text, 42.0, title, max_w),
        GRAY,
    );
    fb.fill(
        Rect::new(row.left, row.top + row.height - 1, row.width, 1),
        LIGHT,
    );
    button
}

/// 列表共几页（至少 1 页）
pub fn list_pages(docs: usize) -> usize {
    docs.div_ceil(ROWS_PER_PAGE).max(1)
}

/// 画首页（列表第 `list_page` 页，从 0 起），返回能点的东西的位置。
/// `light` 为 None 表示读不到前光设置。
pub fn draw(
    fb: &mut Framebuffer,
    fonts: &Fonts,
    docs: &[Doc],
    list_page: usize,
    light: Option<Light>,
    next_key: PageKey,
) -> Hits {
    fb.fill(fb.bounds(), WHITE);
    let light = draw_clock(fb, fonts, light);

    fb.fill(Rect::new(MARGIN, LIST_RULE, W, 2), BLACK);
    fonts.label.draw(
        fb,
        MARGIN,
        LIST_HEADER,
        26.0,
        &format!("DOCS  {:02}", docs.len()),
        GRAY,
    );
    let total = list_pages(docs.len());
    if total > 1 {
        right(
            fb,
            &fonts.label,
            LIST_HEADER,
            26.0,
            &format!("{}/{}", list_page + 1, total),
            GRAY,
        );
    }

    let mut rows = Vec::new();
    if docs.is_empty() {
        let font = &fonts.text;
        font.draw(fb, MARGIN, FIRST_ROW, 36.0, "还没有推送过文档。", GRAY);
        font.draw(
            fb,
            MARGIN,
            FIRST_ROW + 60,
            36.0,
            "在 Mac 上运行：kindle push 文件.md",
            GRAY,
        );
    }
    let mut y = FIRST_ROW;
    let title_x = MARGIN + 76;
    for (i, doc) in docs
        .iter()
        .enumerate()
        .skip(list_page * ROWS_PER_PAGE)
        .take(ROWS_PER_PAGE)
    {
        fonts
            .label
            .draw(fb, MARGIN, y + 8, 28.0, &format!("{:02}", i + 1), GRAY);
        let pages = format!("{}P", doc.pages);
        let pw = right(fb, &fonts.label, y + 8, 28.0, &pages, GRAY);
        let title = if doc.meta.title.is_empty() {
            "（无标题）"
        } else {
            &doc.meta.title
        };
        let max_w = MARGIN + W - pw - 40 - title_x;
        fonts.text.draw(
            fb,
            title_x,
            y,
            42.0,
            &fit(&fonts.text, 42.0, title, max_w),
            BLACK,
        );
        let t = local(doc.time);
        let mut meta = format!("{:02}.{:02} {:02}:{:02}", t.month, t.day, t.hour, t.min);
        if doc.read > 0 {
            meta += &format!("  READ {}/{}", doc.read + 1, doc.pages);
        }
        fonts.label.draw(fb, title_x, y + 58, 24.0, &meta, GRAY);
        fb.fill(Rect::new(MARGIN, y - 20 + ROW_H - 1, W, 1), LIGHT);
        rows.push(Row {
            rect: Rect::new(MARGIN, y - 20, W, ROW_H),
            id: doc.id.clone(),
            title: title.to_owned(),
        });
        y += ROW_H;
    }

    fb.fill(Rect::new(MARGIN, BOTTOM_RULE, W, 2), BLACK);
    let ip = wlan_ip().unwrap_or_else(|| "NO WI-FI".into());
    fonts.label.draw(fb, MARGIN, BOTTOM_BAR, 24.0, &ip, GRAY);
    let keys = draw_keys(fb, fonts, next_key);
    Hits { rows, light, keys }
}

/// 只重画右边缘的翻页键标签（调用方负责刷新返回的区域），返回可点区域。
/// 像机身上的丝印：正对每个实体键，一条贴着屏幕边缘的短竖线加小号标签。
pub fn draw_keys(fb: &mut Framebuffer, fonts: &Fonts, next_key: PageKey) -> Rect {
    fb.fill(EDGE, WHITE);
    for (key, y) in [(PageKey::Top, KEY_TOP_Y), (PageKey::Bottom, KEY_BOTTOM_Y)] {
        fb.fill(Rect::new(1264 - 6, y - KEY_LEN / 2, 6, KEY_LEN), BLACK);
        let text = if key == next_key { "NEXT" } else { "PREV" };
        let w = fonts.label.measure(20.0, text);
        fonts
            .label
            .draw(fb, 1264 - 16 - w, y - 14, 20.0, text, GRAY);
    }
    EDGE
}

/// 休眠画面（没有壁纸时）：挂起期间墨水屏一直显示它，所以不放时间之类会过时的信息。
pub fn draw_sleep(fb: &mut Framebuffer, font: &Font) {
    fb.fill(fb.bounds(), WHITE);
    font.draw_centered(fb, fb.height / 2 - 80, 120.0, "休眠中", BLACK);
}

/// 只重画时钟区域（顶栏、时钟、读数；调用方负责刷新 [`CLOCK`]），返回 LIGHT 一列的可点区域。
pub fn draw_clock(fb: &mut Framebuffer, fonts: &Fonts, light: Option<Light>) -> Rect {
    fb.fill(CLOCK, WHITE);
    let t = local(now_secs());
    fonts.label.draw(fb, MARGIN, TOP_BAR, 26.0, "KINDLE", GRAY);
    let date = format!(
        "{}.{:02}.{:02}  {}",
        t.year, t.month, t.day, WEEKDAYS[t.wday]
    );
    right(fb, &fonts.label, TOP_BAR, 26.0, &date, GRAY);
    fb.fill(Rect::new(MARGIN, RULE_1, W, 2), BLACK);

    let lift = ((0.788 - 0.546) * CLOCK_PX) as u32;
    let time = format!("{:02}:{:02}", t.hour, t.min);
    // 左移几像素：数字字形左侧自带的留白，让笔画和下面的标签对齐
    fonts
        .clock
        .draw(fb, MARGIN - 10, DIGITS_TOP - lift, CLOCK_PX, &time, BLACK);
    fb.fill(Rect::new(MARGIN, RULE_2, W, 2), BLACK);

    for (i, r) in readouts(light).iter().enumerate() {
        let x = MARGIN + i as u32 * COL;
        fonts.label.draw(fb, x, READOUT_TOP, 24.0, r.label, GRAY);
        fonts
            .value
            .draw(fb, x, READOUT_TOP + 34, 72.0, &r.value, BLACK);
        meter(fb, x, METER_TOP, r.segments, r.filled);
    }
    // LIGHT 是第 3 列；可点区域覆盖整列，上下各放宽一点
    Rect::new(
        MARGIN + 2 * COL,
        READOUT_TOP - 20,
        COL,
        METER_TOP + 40 - READOUT_TOP,
    )
}

/// 一列读数：标签、数值、电平表（共 `segments` 格，涂黑 `filled` 格）
struct Readout {
    label: &'static str,
    value: String,
    segments: u32,
    filled: u32,
}

fn readouts(light: Option<Light>) -> [Readout; 4] {
    let unknown = |label, segments| Readout {
        label,
        value: "?".into(),
        segments,
        filled: 0,
    };
    let bat = match device::power() {
        Ok(p) => Readout {
            label: if p.charging { "BAT CHG" } else { "BAT" },
            value: format!("{}%", p.battery),
            segments: 10,
            filled: (u32::from(p.battery) + 5) / 10,
        },
        Err(_) => unknown("BAT", 10),
    };
    let wifi = match device::wifi() {
        Ok(w) if w.state == "CONNECTED" => {
            // signalStrength 形如 "5/5"
            let n = w
                .signal
                .split('/')
                .next()
                .and_then(|n| n.parse().ok())
                .unwrap_or(0);
            Readout {
                label: "WI-FI",
                value: w.signal,
                segments: 5,
                filled: n,
            }
        }
        Ok(_) => Readout {
            label: "WI-FI",
            value: "OFF".into(),
            segments: 5,
            filled: 0,
        },
        Err(_) => unknown("WI-FI", 5),
    };
    let light = match light {
        Some(l) => Readout {
            label: "LIGHT ›",
            value: if l.auto {
                "AUTO".into()
            } else if l.level == 0 {
                "OFF".into()
            } else {
                l.level.to_string()
            },
            segments: 12,
            filled: u32::from(l.level).div_ceil(2),
        },
        None => unknown("LIGHT ›", 12),
    };
    let free = match device::storage() {
        Ok((free, total)) => Readout {
            label: "FREE",
            value: format!("{:.1}G", free as f64 / (1u64 << 30) as f64),
            segments: 10,
            filled: (free * 10).div_ceil(total.max(1)) as u32,
        },
        Err(_) => unknown("FREE", 10),
    };
    [bat, wifi, light, free]
}

/// 分段电平表：涂黑的是当前值，其余是线框
fn meter(fb: &mut Framebuffer, x: u32, y: u32, segments: u32, filled: u32) {
    const SEG_W: u32 = 16;
    const SEG_H: u32 = 16;
    const GAP: u32 = 5;
    for i in 0..segments {
        let r = Rect::new(x + i * (SEG_W + GAP), y, SEG_W, SEG_H);
        if i < filled {
            fb.fill(r, BLACK);
        } else {
            for edge in [
                Rect::new(r.left, r.top, SEG_W, 2),
                Rect::new(r.left, r.top + SEG_H - 2, SEG_W, 2),
                Rect::new(r.left, r.top, 2, SEG_H),
                Rect::new(r.left + SEG_W - 2, r.top, 2, SEG_H),
            ] {
                fb.fill(edge, BLACK);
            }
        }
    }
}

/// 右对齐到内容区右边缘画一行，返回宽度
fn right(fb: &mut Framebuffer, font: &Font, top: u32, px: f32, text: &str, gray: u8) -> u32 {
    let w = font.measure(px, text);
    font.draw(fb, MARGIN + W - w, top, px, text, gray);
    w
}

fn wlan_ip() -> Option<String> {
    let mut addrs: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs 分配链表，用完 freeifaddrs
    if unsafe { libc::getifaddrs(&mut addrs) } != 0 {
        return None;
    }
    let mut found = None;
    let mut p = addrs;
    while !p.is_null() {
        // SAFETY: p 是 getifaddrs 返回链表中的有效节点
        let a = unsafe { &*p };
        let name = unsafe { CStr::from_ptr(a.ifa_name) }.to_string_lossy();
        if name == "wlan0"
            && !a.ifa_addr.is_null()
            && i32::from(unsafe { (*a.ifa_addr).sa_family }) == libc::AF_INET
        {
            // SAFETY: sa_family 是 AF_INET，所以是 sockaddr_in
            let sin = unsafe { &*(a.ifa_addr as *const libc::sockaddr_in) };
            found = Some(std::net::Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr)).to_string());
            break;
        }
        p = a.ifa_next;
    }
    unsafe { libc::freeifaddrs(addrs) };
    found
}

/// 超出宽度就截断并加省略号
pub fn fit(font: &Font, px: f32, text: &str, max_w: u32) -> String {
    if font.measure(px, text) <= max_w {
        return text.to_owned();
    }
    let mut s: String = text.to_owned();
    while !s.is_empty() && font.measure(px, &format!("{s}…")) > max_w {
        s.pop();
    }
    format!("{s}…")
}
