//! 阅读页顶部的 header：`‹ HOME`、标题、电量、页码、时间、`ROTATE`，底边是阅读进度条。
//! 点 `‹ HOME` 回首页，点 `ROTATE` 切换横竖屏，点 header 其余位置打开导航屏（[`crate::nav`]）。
//!
//! ```text
//! ‹ HOME   Attention Is All You Need     CHG 66%   12/44   20:15   ROTATE
//! ━━━━━━━━━━━━━━━━━━━━━━━━──────────────────────────────────────────────
//! ```
//!
//! 文档页面按 [`kindle_api::PAGE_H`]（横屏 [`kindle_api::LAND_PAGE_H`]）排版，画在 header 下面；
//! 旧文档是整屏高，header 盖住它的上边距。没有横屏页面的文档（2026-12-13 之前推送的）不显示 `ROTATE`。

use eink::{Framebuffer, Rect, BLACK, WHITE};
use kindle_api::HEADER_H;

use crate::clock::{local, now_secs};
use crate::device;
use crate::fonts::Fonts;
use crate::home::GRAY;

/// `‹ HOME` 的可点区域：比文字大一圈，往下伸进页面一点，好点中
pub const HOME_BUTTON: Rect = Rect::new(0, 0, 240, HEADER_H + 24);
/// header 下沿这么多像素内的点击也算点在 header 上（不翻页），免得想点 HOME 时手偏了翻了页
pub const TAP_ZONE: u32 = HEADER_H + 24;
const ROTATE: &str = "ROTATE";
/// `ROTATE` 可点区域的宽度（文字约 96 像素宽）
const ROTATE_W: u32 = 200;

/// 当前朝向下 header 的区域（`width` 是屏幕的逻辑宽度）
pub fn rect(width: u32) -> Rect {
    Rect::new(0, 0, width, HEADER_H)
}

/// `ROTATE` 的可点区域，在 header 右端
pub fn rotate_button(width: u32) -> Rect {
    Rect::new(width - ROTATE_W, 0, ROTATE_W, TAP_ZONE)
}
const PAD: u32 = 40;
const TEXT_TOP: u32 = 16;
const PROGRESS_H: u32 = 4;

/// 画 header（调用方负责刷新 [`rect`]）。`page` 从 0 起；`rotate` 为真时右端有 `ROTATE`。
pub fn draw(
    fb: &mut Framebuffer,
    fonts: &Fonts,
    title: &str,
    page: usize,
    pages: usize,
    rotate: bool,
) {
    let width = fb.width;
    fb.fill(rect(width), WHITE);
    fonts.label.draw(fb, PAD, TEXT_TOP, 26.0, "‹ HOME", BLACK);
    let mut right_end = width - PAD;
    if rotate {
        let w = fonts.label.measure(26.0, ROTATE);
        fonts
            .label
            .draw(fb, right_end - w, TEXT_TOP, 26.0, ROTATE, BLACK);
        // 和左边的读数隔开一段，跟 ROTATE 的可点区域对齐
        right_end = rotate_button(width).left;
    }

    let t = local(now_secs());
    // 充电时标 CHG（和首页读数的 BAT CHG 一致）；读不到电量就不显示
    let bat = match device::power() {
        Ok(p) if p.charging => format!("CHG {}%   ", p.battery),
        Ok(p) => format!("{}%   ", p.battery),
        Err(_) => String::new(),
    };
    let right = format!("{bat}{}/{}   {:02}:{:02}", page + 1, pages, t.hour, t.min);
    let rw = fonts.label.measure(26.0, &right);
    let rx = right_end - rw;
    fonts.label.draw(fb, rx, TEXT_TOP, 26.0, &right, BLACK);

    let tx = HOME_BUTTON.width;
    let max_w = rx.saturating_sub(tx + 40);
    let title = crate::home::fit(&fonts.text, 26.0, title, max_w);
    // 黑体的 ascent 比 Plex Mono 小，同样的 top 会高出约 6 像素；下移让两种字体的基线对齐（截图实测）
    fonts.text.draw(fb, tx, TEXT_TOP + 4, 26.0, &title, GRAY);

    // 进度条：细灰线是全文，黑色那段是读到的位置（含当前页）
    let y = HEADER_H - PROGRESS_H;
    fb.fill(Rect::new(0, y + PROGRESS_H - 2, width, 2), GRAY);
    fb.fill(
        Rect::new(0, y, progress(width, page, pages), PROGRESS_H),
        BLACK,
    );
}

fn progress(width: u32, page: usize, pages: usize) -> u32 {
    (width as usize * (page + 1) / pages.max(1)) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_spans_the_screen() {
        let w = kindle_api::SCREEN_W;
        assert_eq!(progress(w, 0, 1), w);
        assert_eq!(progress(w, 43, 44), w);
        assert_eq!(progress(w, 0, 2), w / 2);
        assert_eq!(progress(w, 0, 0), w);
        assert_eq!(progress(1680, 0, 2), 840);
    }

    #[test]
    fn buttons_do_not_overlap() {
        for w in [kindle_api::SCREEN_W, kindle_api::SCREEN_H] {
            let r = rotate_button(w);
            assert!(!r.intersects(&HOME_BUTTON));
            assert_eq!(r.left + r.width, w);
            assert!(r.contains(w - 60, 30));
        }
    }
}
