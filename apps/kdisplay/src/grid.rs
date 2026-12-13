//! 页面网格：一屏 4×4 张缩略图（横屏 5×4），点一张跳到那一页。顶栏和分段条见 nav.rs。
//!
//! ```text
//!   ┌────┐  ┌────┐  ┌────┐  ┌────┐
//!   │    │  │    │  ┃▓▓▓▓┃  │    │      当前页加粗黑框
//!   └────┘  └────┘  ┗━━━━┛  └────┘
//!     17    18 Method  19      20        一节开始的那页，页码后跟节名
//! ```

use eink::image::GrayImage;
use eink::{Framebuffer, Rect, Rotation, BLACK};
use kindle_api::Heading;

use crate::fonts::Fonts;
use crate::home::GRAY;
use crate::nav::{self, outline, Frame, MARGIN, TOP};

/// 缩略图下面放页码的高度
const LABEL_H: u32 = 40;

/// 网格的版面，随朝向变。缩略图框的比例和排版页面一致
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub frame: Frame,
    pub cols: usize,
    pub rows: usize,
    pub thumb_w: u32,
    pub thumb_h: u32,
}

/// 竖屏 4×4，框 240×307（页面 1264×1616），实物约 20×26 mm，看不清字，但认得出图、表和标题的位置。
/// 横屏 5×4，框 280×200（页面 1680×1200）
pub const fn layout(rot: Rotation) -> Layout {
    let frame = Frame::of(rot);
    match rot {
        Rotation::Portrait => Layout {
            frame,
            cols: 4,
            rows: 4,
            thumb_w: 240,
            thumb_h: 307,
        },
        Rotation::Clockwise => Layout {
            frame,
            cols: 5,
            rows: 4,
            thumb_w: 280,
            thumb_h: 200,
        },
    }
}

const fn fits(l: Layout) -> bool {
    let gap = col_gap(l);
    gap >= 24
        && TOP + (l.rows as u32 - 1) * row_pitch(l) + l.thumb_h + LABEL_H
            <= l.frame.content_bottom()
}
const _: () = assert!(fits(layout(Rotation::Portrait)));
const _: () = assert!(fits(layout(Rotation::Clockwise)));

const fn col_gap(l: Layout) -> u32 {
    (l.frame.w() - l.cols as u32 * l.thumb_w) / (l.cols as u32 - 1)
}

const fn row_pitch(l: Layout) -> u32 {
    l.thumb_h + LABEL_H + 16
}

impl Layout {
    pub const fn per_screen(self) -> usize {
        self.cols * self.rows
    }

    pub fn screens(self, pages: usize) -> usize {
        pages.div_ceil(self.per_screen()).max(1)
    }

    pub fn screen_of(self, page: usize) -> usize {
        page / self.per_screen()
    }

    /// 这一屏的第 `slot` 个（从 0 起，按行排）缩略图框。
    pub fn cell(self, slot: usize) -> Rect {
        let (col, row) = ((slot % self.cols) as u32, (slot / self.cols) as u32);
        Rect::new(
            MARGIN + col * (self.thumb_w + col_gap(self)),
            TOP + row * row_pitch(self),
            self.thumb_w,
            self.thumb_h,
        )
    }

    /// 点到了第几页。缩略图连同下面的页码和四周的空隙都算，手指不用点得很准
    pub fn hit(self, x: u32, y: u32, screen: usize, pages: usize) -> Option<usize> {
        let gap = col_gap(self);
        (0..self.per_screen()).find_map(|slot| {
            let c = self.cell(slot);
            let zone = Rect::new(
                c.left.saturating_sub(gap / 2),
                c.top.saturating_sub(8),
                self.thumb_w + gap,
                row_pitch(self),
            );
            let page = screen * self.per_screen() + slot;
            (page < pages && zone.contains(x, y)).then_some(page)
        })
    }
}

/// 画网格：顶栏、空的缩略图框、页码（一节开始的页带节名）、分段条。缩略图由 [`draw_thumb`] 逐张填。
/// `current` 是正在读的页（从 0 起）。
/// 版面按屏幕当前的朝向（调用方先把 fb 转到文档的朝向）。
pub fn draw_frame(
    fb: &mut Framebuffer,
    fonts: &Fonts,
    title: &str,
    toc: &[Heading],
    screen: usize,
    pages: usize,
    current: usize,
) {
    let l = layout(fb.rotation());
    let first = screen * l.per_screen();
    let last = (first + l.per_screen()).min(pages);
    let right = format!("PAGES {}–{} / {}", first + 1, last, pages);
    nav::draw_header(fb, fonts, !toc.is_empty(), nav::Tab::Pages, title, &right);

    // 只标前两级（论文的标题和节），小节太密
    let top_level = toc.iter().map(|h| h.level).min().unwrap_or(1);
    for page in first..last {
        let c = l.cell(page - first);
        outline(fb, c, 1, GRAY);
        let color = if page == current { BLACK } else { GRAY };
        let num = format!("{}", page + 1);
        let nw = fonts.label.measure(24.0, &num);
        let label_top = c.top + l.thumb_h + 8;
        let section = toc
            .iter()
            .find(|h| h.page == page && h.level <= top_level + 1);
        match section {
            Some(h) => {
                fonts.label.draw(fb, c.left, label_top, 24.0, &num, color);
                let tx = c.left + nw + 12;
                let name = crate::home::fit(&fonts.text, 24.0, &h.title, c.left + l.thumb_w - tx);
                fonts.text.draw(fb, tx, label_top + 4, 24.0, &name, BLACK);
            }
            None => {
                fonts.label.draw(
                    fb,
                    c.left + (l.thumb_w - nw) / 2,
                    label_top,
                    24.0,
                    &num,
                    color,
                );
            }
        }
        if page == current {
            let frame = Rect::new(c.left - 8, c.top - 8, l.thumb_w + 16, l.thumb_h + 16);
            outline(fb, frame, 5, BLACK);
        }
    }
    nav::draw_bar(fb, l.frame, screen, l.screens(pages));
}

/// 把缩略图居中放进第 `slot` 个框（旧的整屏高页面比框窄一点）。
pub fn draw_thumb(fb: &mut Framebuffer, slot: usize, img: &GrayImage) {
    let l = layout(fb.rotation());
    let c = l.cell(slot);
    let left = c.left + l.thumb_w.saturating_sub(img.width) / 2;
    let top = c.top + l.thumb_h.saturating_sub(img.height) / 2;
    fb.blit(left, top, img.width, img.height, &img.data);
    outline(fb, c, 1, GRAY);
}

#[cfg(test)]
mod tests {
    use super::*;

    const P: Layout = layout(Rotation::Portrait);
    const L: Layout = layout(Rotation::Clockwise);

    #[test]
    fn screens_cover_all_pages() {
        assert_eq!(P.screens(0), 1);
        assert_eq!(P.screens(16), 1);
        assert_eq!(P.screens(17), 2);
        assert_eq!(P.screens(165), 11);
        assert_eq!(P.screen_of(15), 0);
        assert_eq!(P.screen_of(16), 1);
        assert_eq!(P.screen_of(164), 10);
        assert_eq!(L.per_screen(), 20);
        assert_eq!(L.screens(83), 5);
    }

    #[test]
    fn taps_land_on_the_right_page() {
        let pages = 165;
        // 第 2 屏第 2 行第 3 张：第 16 + 4 + 2 = 22 页（从 0 起）
        let c = P.cell(6);
        assert_eq!(P.hit(c.left + 10, c.top + 10, 1, pages), Some(22));
        // 点在页码上也算
        assert_eq!(
            P.hit(c.left + 10, c.top + P.thumb_h + 20, 1, pages),
            Some(22)
        );
        // 最后一屏只有 5 页，空格子点了没反应
        let (c4, c5) = (P.cell(4), P.cell(5));
        assert_eq!(P.hit(c4.left + 10, c4.top + 10, 10, pages), Some(164));
        assert_eq!(P.hit(c5.left + 10, c5.top + 10, 10, pages), None);
        // 横屏一行 5 张：第 2 行第 1 张是第 5 页
        let c = L.cell(5);
        assert_eq!(L.hit(c.left + 10, c.top + 10, 0, 83), Some(5));
    }

    #[test]
    fn cells_stay_apart() {
        for l in [P, L] {
            let last = l.cell(l.per_screen() - 1);
            assert!(last.left + l.thumb_w <= MARGIN + l.frame.w());
            assert!(last.top + l.thumb_h <= l.frame.content_bottom());
            assert!(!l.cell(0).intersects(&l.cell(1)));
            assert!(!l.cell(0).intersects(&l.cell(l.cols)));
        }
    }
}
