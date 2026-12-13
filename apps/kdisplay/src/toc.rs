//! 目录：一屏 20 行，一行一个标题，子级缩进，右边是页码；正在读的那一节左边有黑条。
//! 点一行跳到那一页。顶栏和分段条见 nav.rs，目录本身由 kindle 命令排版时生成（DocMeta::outline）。
//!
//! ```text
//!    Attention Is All You Need                           1
//!      1. Introduction                                     2
//!  ▌   2. Background                                       3    ← 正在读
//!      3. Model Architecture                               3
//!        3.1. Encoder and Decoder Stacks                   4
//! ```

use eink::{Framebuffer, Rect, BLACK};
use kindle_api::Heading;

use crate::fonts::Fonts;
use crate::home::GRAY;
use crate::nav::{self, Frame, MARGIN, TOP};

const ROW_H: u32 = 72;
/// 每深一级缩进这么多，最多缩进两级（再深的和第三级对齐）
const INDENT: u32 = 48;

/// 一屏几行：竖屏 20 行，横屏 14 行
pub fn rows(f: Frame) -> usize {
    ((f.content_bottom() - TOP) / ROW_H) as usize
}

pub fn screens(f: Frame, entries: usize) -> usize {
    entries.div_ceil(rows(f)).max(1)
}

pub fn screen_of(f: Frame, entry: usize) -> usize {
    entry / rows(f)
}

/// 正在读的那一节：开始页不晚于当前页的最后一个标题
pub fn current(toc: &[Heading], page: usize) -> Option<usize> {
    toc.iter().rposition(|h| h.page <= page)
}

fn row(f: Frame, slot: usize) -> Rect {
    Rect::new(MARGIN, TOP + slot as u32 * ROW_H, f.w(), ROW_H)
}

/// 点到了第几项
pub fn hit(f: Frame, x: u32, y: u32, screen: usize, entries: usize) -> Option<usize> {
    (0..rows(f)).find_map(|slot| {
        let i = screen * rows(f) + slot;
        // 整行都算，左右也放宽到屏幕边
        let r = row(f, slot);
        let zone = Rect::new(0, r.top, f.width, ROW_H);
        (i < entries && zone.contains(x, y)).then_some(i)
    })
}

/// 版面按屏幕当前的朝向（调用方先把 fb 转到文档的朝向）
pub fn draw(
    fb: &mut Framebuffer,
    fonts: &Fonts,
    toc: &[Heading],
    screen: usize,
    page: usize,
    pages: usize,
) {
    let f = Frame::of(fb.rotation());
    let right = format!("PAGE {} / {}", page + 1, pages);
    nav::draw_header(fb, fonts, true, nav::Tab::Contents, "", &right);
    let top_level = toc.iter().map(|h| h.level).min().unwrap_or(1);
    let cur = current(toc, page);
    let first = screen * rows(f);
    for (slot, h) in toc
        .iter()
        .enumerate()
        .skip(first)
        .take(rows(f))
        .map(|(i, h)| (i - first, h))
    {
        let i = first + slot;
        let r = row(f, slot);
        let depth = u32::from(h.level.saturating_sub(top_level)).min(2);
        // 顶级标题之间画一条细线，把各节分开
        if depth == 0 && slot > 0 {
            fb.fill(Rect::new(r.left, r.top, r.width, 1), GRAY);
        }
        let px = if depth == 0 { 32.0 } else { 28.0 };
        let color = if depth >= 2 { GRAY } else { BLACK };
        let num = format!("{}", h.page + 1);
        let nw = fonts.label.measure(24.0, &num);
        let is_cur = cur == Some(i);
        fonts.label.draw(
            fb,
            r.left + r.width - nw,
            r.top + (ROW_H - 24) / 2 - 4,
            24.0,
            &num,
            if is_cur { BLACK } else { GRAY },
        );
        let tx = r.left + depth * INDENT;
        let max_w = (r.left + r.width - nw).saturating_sub(tx + 32);
        let title = crate::home::fit(&fonts.text, px, &h.title, max_w);
        fonts.text.draw(
            fb,
            tx,
            r.top + (ROW_H - px as u32) / 2 - 2,
            px,
            &title,
            color,
        );
        if is_cur {
            fb.fill(Rect::new(MARGIN - 32, r.top + 14, 8, ROW_H - 28), BLACK);
        }
    }
    nav::draw_bar(fb, f, screen, screens(f, toc.len()));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(level: u8, page: usize) -> Heading {
        Heading {
            level,
            title: String::new(),
            page,
        }
    }

    #[test]
    fn current_section_is_the_last_one_started() {
        let toc = [h(1, 0), h(2, 1), h(2, 8), h(3, 8), h(2, 18)];
        assert_eq!(current(&toc, 0), Some(0));
        assert_eq!(current(&toc, 7), Some(1));
        // 同一页上开始的几节，取最后一个（最具体的）
        assert_eq!(current(&toc, 8), Some(3));
        assert_eq!(current(&toc, 100), Some(4));
        // 第一个标题之前（封面）没有当前节
        assert_eq!(current(&[h(1, 2)], 0), None);
    }

    #[test]
    fn rows_fit_and_taps_map_to_entries() {
        let f = Frame::of(eink::Rotation::Portrait);
        assert_eq!(rows(f), 20);
        assert!(row(f, rows(f) - 1).top + ROW_H <= f.content_bottom());
        assert_eq!(screens(f, 30), 2);
        assert_eq!(screen_of(f, 25), 1);
        // 第 2 屏第 3 行 = 第 22 项；最后一屏只有 10 项，第 11 行点了没反应
        let r = row(f, 2);
        assert_eq!(hit(f, 600, r.top + 10, 1, 30), Some(22));
        assert_eq!(hit(f, 20, r.top + 10, 1, 30), Some(22), "行的左右空白也算");
        assert_eq!(hit(f, 600, row(f, 10).top + 10, 1, 30), None);
        // 横屏一屏 14 行，30 项分 3 屏
        let l = Frame::of(eink::Rotation::Clockwise);
        assert_eq!(rows(l), 14);
        assert!(row(l, rows(l) - 1).top + ROW_H <= l.content_bottom());
        assert_eq!(screens(l, 30), 3);
        assert_eq!(hit(l, 1600, row(l, 2).top + 10, 1, 30), Some(16));
    }
}
