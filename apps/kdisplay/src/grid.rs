//! 页面网格：一屏 4×4 张缩略图，点一张跳到那一页。顶栏和分段条见 nav.rs。
//!
//! ```text
//!   ┌────┐  ┌────┐  ┌────┐  ┌────┐
//!   │    │  │    │  ┃▓▓▓▓┃  │    │      当前页加粗黑框
//!   └────┘  └────┘  ┗━━━━┛  └────┘
//!     17    18 Method  19      20        一节开始的那页，页码后跟节名
//! ```

use eink::image::GrayImage;
use eink::{Framebuffer, Rect, BLACK};
use kindle_api::Heading;

use crate::fonts::Fonts;
use crate::home::GRAY;
use crate::nav::{self, outline, MARGIN, TOP, W};

pub const COLS: usize = 4;
pub const ROWS: usize = 4;
pub const PER_SCREEN: usize = COLS * ROWS;

/// 缩略图的框：宽 240，高按排版页面的比例（1264×1616）。实物约 20×26 mm，看不清字，
/// 但认得出图、表和标题的位置
pub const THUMB_W: u32 = 240;
pub const THUMB_H: u32 = 307;

const COL_GAP: u32 = (W - COLS as u32 * THUMB_W) / (COLS as u32 - 1);
/// 缩略图下面放页码的高度
const LABEL_H: u32 = 40;
const ROW_PITCH: u32 = THUMB_H + LABEL_H + 16;

const _: () =
    assert!(TOP + (ROWS as u32 - 1) * ROW_PITCH + THUMB_H + LABEL_H <= nav::CONTENT_BOTTOM);
const _: () = assert!(COL_GAP >= 24);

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

/// 点到了第几页。缩略图连同下面的页码和四周的空隙都算，手指不用点得很准
pub fn hit(x: u32, y: u32, screen: usize, pages: usize) -> Option<usize> {
    (0..PER_SCREEN).find_map(|slot| {
        let c = cell(slot);
        let zone = Rect::new(
            c.left.saturating_sub(COL_GAP / 2),
            c.top.saturating_sub(8),
            THUMB_W + COL_GAP,
            ROW_PITCH,
        );
        let page = screen * PER_SCREEN + slot;
        (page < pages && zone.contains(x, y)).then_some(page)
    })
}

/// 画网格：顶栏、空的缩略图框、页码（一节开始的页带节名）、分段条。缩略图由 [`draw_thumb`] 逐张填。
/// `current` 是正在读的页（从 0 起）。
pub fn draw_frame(
    fb: &mut Framebuffer,
    fonts: &Fonts,
    title: &str,
    toc: &[Heading],
    screen: usize,
    pages: usize,
    current: usize,
) {
    let first = screen * PER_SCREEN;
    let last = (first + PER_SCREEN).min(pages);
    let right = format!("PAGES {}–{} / {}", first + 1, last, pages);
    nav::draw_header(fb, fonts, !toc.is_empty(), nav::Tab::Pages, title, &right);

    // 只标前两级（论文的标题和节），小节太密
    let top_level = toc.iter().map(|h| h.level).min().unwrap_or(1);
    for page in first..last {
        let c = cell(page - first);
        outline(fb, c, 1, GRAY);
        let color = if page == current { BLACK } else { GRAY };
        let num = format!("{}", page + 1);
        let nw = fonts.label.measure(24.0, &num);
        let label_top = c.top + THUMB_H + 8;
        let section = toc
            .iter()
            .find(|h| h.page == page && h.level <= top_level + 1);
        match section {
            Some(h) => {
                fonts.label.draw(fb, c.left, label_top, 24.0, &num, color);
                let tx = c.left + nw + 12;
                let name = crate::home::fit(&fonts.text, 24.0, &h.title, c.left + THUMB_W - tx);
                fonts.text.draw(fb, tx, label_top + 4, 24.0, &name, BLACK);
            }
            None => {
                fonts.label.draw(
                    fb,
                    c.left + (THUMB_W - nw) / 2,
                    label_top,
                    24.0,
                    &num,
                    color,
                );
            }
        }
        if page == current {
            let frame = Rect::new(c.left - 8, c.top - 8, THUMB_W + 16, THUMB_H + 16);
            outline(fb, frame, 5, BLACK);
        }
    }
    nav::draw_bar(fb, screen, screens(pages));
}

/// 把缩略图居中放进第 `slot` 个框（旧的整屏高页面比框窄一点）。
pub fn draw_thumb(fb: &mut Framebuffer, slot: usize, img: &GrayImage) {
    let c = cell(slot);
    let left = c.left + THUMB_W.saturating_sub(img.width) / 2;
    let top = c.top + THUMB_H.saturating_sub(img.height) / 2;
    fb.blit(left, top, img.width, img.height, &img.data);
    outline(fb, c, 1, GRAY);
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
    fn taps_land_on_the_right_page() {
        let pages = 165;
        // 第 2 屏第 2 行第 3 张：第 16 + 4 + 2 = 22 页（从 0 起）
        let c = cell(6);
        assert_eq!(hit(c.left + 10, c.top + 10, 1, pages), Some(22));
        // 点在页码上也算
        assert_eq!(hit(c.left + 10, c.top + THUMB_H + 20, 1, pages), Some(22));
        // 最后一屏只有 5 页，空格子点了没反应
        assert_eq!(
            hit(cell(4).left + 10, cell(4).top + 10, 10, pages),
            Some(164)
        );
        assert_eq!(hit(cell(5).left + 10, cell(5).top + 10, 10, pages), None);
    }

    #[test]
    fn cells_stay_apart() {
        assert!(cell(PER_SCREEN - 1).left + THUMB_W <= MARGIN + W);
        assert!(!cell(0).intersects(&cell(1)));
        assert!(!cell(0).intersects(&cell(COLS)));
    }
}
