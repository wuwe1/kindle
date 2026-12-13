//! 阅读页顶部的 header：`‹ HOME`、标题、电量、页码、时间，底边是阅读进度条。
//! 点 `‹ HOME` 回首页，点 header 其余位置打开页面网格（[`crate::grid`]）。
//!
//! ```text
//! ‹ HOME   Attention Is All You Need       CHG 66%   12/44   20:15
//! ━━━━━━━━━━━━━━━━━━━━━━━━──────────────────────────────────────────
//! ```
//!
//! 文档页面按 [`kindle_api::PAGE_H`] 排版，画在 header 下面；旧文档是整屏高，header 盖住它的上边距。

use eink::{Framebuffer, Rect, BLACK, WHITE};
use kindle_api::{HEADER_H, SCREEN_W};

use crate::clock::{local, now_secs};
use crate::device;
use crate::fonts::Fonts;
use crate::home::GRAY;

pub const HEADER: Rect = Rect::new(0, 0, SCREEN_W, HEADER_H);
/// `‹ HOME` 的可点区域：比文字大一圈，往下伸进页面一点，好点中
pub const HOME_BUTTON: Rect = Rect::new(0, 0, 240, HEADER_H + 24);
/// header 下沿这么多像素内的点击也算点在 header 上（不翻页），免得想点 HOME 时手偏了翻了页
pub const TAP_ZONE: u32 = HEADER_H + 24;
const PAD: u32 = 40;
const TEXT_TOP: u32 = 16;
const PROGRESS_H: u32 = 4;

/// 画 header（调用方负责刷新 [`HEADER`]）。`page` 从 0 起。
pub fn draw(fb: &mut Framebuffer, fonts: &Fonts, title: &str, page: usize, pages: usize) {
    fb.fill(HEADER, WHITE);
    fonts.label.draw(fb, PAD, TEXT_TOP, 26.0, "‹ HOME", BLACK);

    let t = local(now_secs());
    // 充电时标 CHG（和首页读数的 BAT CHG 一致）；读不到电量就不显示
    let bat = match device::power() {
        Ok(p) if p.charging => format!("CHG {}%   ", p.battery),
        Ok(p) => format!("{}%   ", p.battery),
        Err(_) => String::new(),
    };
    let right = format!("{bat}{}/{}   {:02}:{:02}", page + 1, pages, t.hour, t.min);
    let rw = fonts.label.measure(26.0, &right);
    let rx = SCREEN_W - PAD - rw;
    fonts.label.draw(fb, rx, TEXT_TOP, 26.0, &right, BLACK);

    let tx = HOME_BUTTON.width;
    let max_w = rx.saturating_sub(tx + 40);
    let title = crate::home::fit(&fonts.text, 26.0, title, max_w);
    // 黑体的 ascent 比 Plex Mono 小，同样的 top 会高出约 6 像素；下移让两种字体的基线对齐（截图实测）
    fonts.text.draw(fb, tx, TEXT_TOP + 4, 26.0, &title, GRAY);

    // 进度条：细灰线是全文，黑色那段是读到的位置（含当前页）
    let y = HEADER_H - PROGRESS_H;
    fb.fill(Rect::new(0, y + PROGRESS_H - 2, SCREEN_W, 2), GRAY);
    fb.fill(Rect::new(0, y, progress(page, pages), PROGRESS_H), BLACK);
}

fn progress(page: usize, pages: usize) -> u32 {
    (SCREEN_W as usize * (page + 1) / pages.max(1)) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_spans_the_screen() {
        assert_eq!(progress(0, 1), SCREEN_W);
        assert_eq!(progress(43, 44), SCREEN_W);
        assert_eq!(progress(0, 2), SCREEN_W / 2);
        assert_eq!(progress(0, 0), SCREEN_W);
    }
}
