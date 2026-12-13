//! 页面网格：一屏 4×4 张缩略图，点一张跳到那一页；底部分段条每段是一屏，点一段直接到那一屏。
//! 阅读时点 header 中间打开（见 docs/kdisplay.md）。
//!
//! ```text
//! ‹ BACK   Attention Is All You Need              PAGES 17–32 / 165
//! ──────────────────────────────────────────────────────────────────
//!   ┌────┐  ┌────┐  ┌────┐  ┌────┐
//!   │    │  │    │  ┃▓▓▓▓┃  │    │      当前页加粗黑框
//!   └────┘  └────┘  ┗━━━━┛  └────┘
//!     17      18      19      20
//!   ……共 4 行……
//!   ■ ■ □ □ □ □ □ □ □ □ □                 分段条，一段一屏
//! ```

use eink::image::GrayImage;
use eink::{Framebuffer, Rect, BLACK, WHITE};
use kindle_api::{HEADER_H, SCREEN_H, SCREEN_W};

use crate::fonts::Fonts;
use crate::header::HOME_BUTTON;
use crate::home::GRAY;

pub const COLS: usize = 4;
pub const ROWS: usize = 4;
pub const PER_SCREEN: usize = COLS * ROWS;

/// 缩略图的框：宽 240，高按排版页面的比例（1264×1616）。实物约 20×26 mm，看不清字，
/// 但认得出图、表和标题的位置
pub const THUMB_W: u32 = 240;
pub const THUMB_H: u32 = 307;

const MARGIN: u32 = 80;
const W: u32 = SCREEN_W - 2 * MARGIN;
const COL_GAP: u32 = (W - COLS as u32 * THUMB_W) / (COLS as u32 - 1);
const TOP: u32 = HEADER_H + 32;
/// 缩略图下面放页码的高度
const LABEL_H: u32 = 40;
const ROW_PITCH: u32 = THUMB_H + LABEL_H + 16;
const BAR_Y: u32 = TOP + ROWS as u32 * ROW_PITCH + 20;
const BAR_H: u32 = 20;
const BAR_GAP: u32 = 6;
/// 分段条的可点区域上下各多出这么多，好点中
const BAR_SLOP: u32 = 36;
const PAD: u32 = 40;
const TEXT_TOP: u32 = 16;

// 网格加分段条要放得进屏幕，底下还留点边
const _: () = assert!(BAR_Y + BAR_H + BAR_SLOP <= SCREEN_H);
const _: () = assert!(COL_GAP >= 24);

/// 在网格上点到了什么。
#[derive(Debug, PartialEq, Eq)]
pub enum Hit {
    Back,
    Page(usize),
    Screen(usize),
}

pub fn screens(pages: usize) -> usize {
    pages.div_ceil(PER_SCREEN).max(1)
}

pub fn screen_of(page: usize) -> usize {
    page / PER_SCREEN
}

/// 这一屏的第 `slot` 个（从 0 起，按行排）缩略图框。
pub fn cell(slot: usize) -> Rect {
    let (col, row) = ((slot % COLS) as u32, (slot / COLS) as u32);
    Rect::new(
        MARGIN + col * (THUMB_W + COL_GAP),
        TOP + row * ROW_PITCH,
        THUMB_W,
        THUMB_H,
    )
}

fn segment(i: usize, n: usize) -> Rect {
    let n32 = n as u32;
    let seg_w = (W - BAR_GAP * (n32 - 1)) / n32;
    Rect::new(MARGIN + i as u32 * (seg_w + BAR_GAP), BAR_Y, seg_w, BAR_H)
}

pub fn hit(x: u32, y: u32, screen: usize, pages: usize) -> Option<Hit> {
    if HOME_BUTTON.contains(x, y) {
        return Some(Hit::Back);
    }
    let n = screens(pages);
    let bar = Rect::new(MARGIN, BAR_Y - BAR_SLOP, W, BAR_H + 2 * BAR_SLOP);
    if n > 1 && bar.contains(x, y) {
        return Some(Hit::Screen(
            ((x - MARGIN) as usize * n / W as usize).min(n - 1),
        ));
    }
    // 缩略图连同下面的页码和四周的空隙都算，手指不用点得很准
    (0..PER_SCREEN).find_map(|slot| {
        let c = cell(slot);
        let zone = Rect::new(
            c.left.saturating_sub(COL_GAP / 2),
            c.top.saturating_sub(8),
            THUMB_W + COL_GAP,
            ROW_PITCH,
        );
        let page = screen * PER_SCREEN + slot;
        (page < pages && zone.contains(x, y)).then_some(Hit::Page(page))
    })
}

/// 画网格的框架：header、空的缩略图框、页码、分段条。缩略图由 [`draw_thumb`] 逐张填。
/// `current` 是正在读的页（从 0 起）。
pub fn draw_frame(
    fb: &mut Framebuffer,
    fonts: &Fonts,
    title: &str,
    screen: usize,
    pages: usize,
    current: usize,
) {
    fb.fill(fb.bounds(), WHITE);
    fonts.label.draw(fb, PAD, TEXT_TOP, 26.0, "‹ BACK", BLACK);
    let first = screen * PER_SCREEN;
    let last = (first + PER_SCREEN).min(pages);
    let right = format!("PAGES {}–{} / {}", first + 1, last, pages);
    let rw = fonts.label.measure(26.0, &right);
    let rx = SCREEN_W - PAD - rw;
    fonts.label.draw(fb, rx, TEXT_TOP, 26.0, &right, BLACK);
    let tx = HOME_BUTTON.width;
    let title = crate::home::fit(&fonts.text, 26.0, title, rx.saturating_sub(tx + 40));
    fonts.text.draw(fb, tx, TEXT_TOP + 4, 26.0, &title, GRAY);
    fb.fill(Rect::new(0, HEADER_H - 2, SCREEN_W, 2), GRAY);

    for page in first..last {
        let c = cell(page - first);
        outline(fb, c, 1, GRAY);
        let label = format!("{}", page + 1);
        let lw = fonts.label.measure(24.0, &label);
        let color = if page == current { BLACK } else { GRAY };
        fonts.label.draw(
            fb,
            c.left + (THUMB_W - lw) / 2,
            c.top + THUMB_H + 8,
            24.0,
            &label,
            color,
        );
        if page == current {
            let frame = Rect::new(c.left - 8, c.top - 8, THUMB_W + 16, THUMB_H + 16);
            outline(fb, frame, 5, BLACK);
        }
    }

    let n = screens(pages);
    if n > 1 {
        for i in 0..n {
            let r = segment(i, n);
            if i == screen {
                fb.fill(r, BLACK);
            } else {
                outline(fb, r, 2, BLACK);
            }
        }
    }
}

/// 把缩略图居中放进第 `slot` 个框（旧的整屏高页面比框窄一点）。
pub fn draw_thumb(fb: &mut Framebuffer, slot: usize, img: &GrayImage) {
    let c = cell(slot);
    let left = c.left + THUMB_W.saturating_sub(img.width) / 2;
    let top = c.top + THUMB_H.saturating_sub(img.height) / 2;
    fb.blit(left, top, img.width, img.height, &img.data);
    outline(fb, c, 1, GRAY);
}

fn outline(fb: &mut Framebuffer, r: Rect, t: u32, gray: u8) {
    fb.fill(Rect::new(r.left, r.top, r.width, t), gray);
    fb.fill(Rect::new(r.left, r.top + r.height - t, r.width, t), gray);
    fb.fill(Rect::new(r.left, r.top, t, r.height), gray);
    fb.fill(Rect::new(r.left + r.width - t, r.top, t, r.height), gray);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screens_cover_all_pages() {
        assert_eq!(screens(0), 1);
        assert_eq!(screens(16), 1);
        assert_eq!(screens(17), 2);
        assert_eq!(screens(165), 11);
        assert_eq!(screen_of(15), 0);
        assert_eq!(screen_of(16), 1);
        assert_eq!(screen_of(164), 10);
    }

    #[test]
    fn taps_land_on_the_right_thing() {
        let pages = 165;
        // 第 2 屏第 2 行第 3 张：第 16 + 4 + 2 = 22 页（从 0 起）
        let c = cell(6);
        assert_eq!(hit(c.left + 10, c.top + 10, 1, pages), Some(Hit::Page(22)));
        // 点在页码上也算
        assert_eq!(
            hit(c.left + 10, c.top + THUMB_H + 20, 1, pages),
            Some(Hit::Page(22))
        );
        // 最后一屏只有 5 页，空格子点了没反应
        assert_eq!(
            hit(cell(4).left + 10, cell(4).top + 10, 10, pages),
            Some(Hit::Page(164))
        );
        assert_eq!(hit(cell(5).left + 10, cell(5).top + 10, 10, pages), None);
        // 分段条：最左一段、最右一段
        assert_eq!(hit(MARGIN + 2, BAR_Y + 5, 0, pages), Some(Hit::Screen(0)));
        assert_eq!(
            hit(MARGIN + W - 2, BAR_Y - 20, 0, pages),
            Some(Hit::Screen(10))
        );
        // 只有一屏时没有分段条
        assert_eq!(hit(MARGIN + W - 2, BAR_Y + 5, 0, 10), None);
        assert_eq!(hit(60, 30, 3, pages), Some(Hit::Back));
    }

    #[test]
    fn cells_stay_on_screen_and_apart() {
        let last = cell(PER_SCREEN - 1);
        assert!(last.left + last.width <= SCREEN_W - MARGIN);
        let bottom = cell(PER_SCREEN - 1);
        assert!(bottom.top + THUMB_H + LABEL_H < BAR_Y);
        assert!(!cell(0).intersects(&cell(1)));
        assert!(!cell(0).intersects(&cell(COLS)));
    }
}
