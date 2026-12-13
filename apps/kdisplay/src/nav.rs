//! 导航屏（目录、页面网格）共用的顶栏和底部分段条。阅读时点 header 中间打开。
//!
//! ```text
//! ‹ BACK   CONTENTS   PAGES                         PAGES 17–32 / 165
//! ─────────────────────────────────────────────────────────────────────
//!   ……目录（toc.rs）或缩略图（grid.rs）……
//!   ■ ■ □ □ □ □ □ □ □ □ □                 分段条，一段一屏
//! ```
//!
//! 没有目录的文档（图片、没有书签的 PDF、旧文档）不显示标签，只有网格，标签的位置放标题。
//!
//! 横屏时屏幕变宽变矮，版面由 [`Frame`] 按当前朝向的屏幕尺寸算出。

use eink::{Framebuffer, Rect, Rotation, BLACK, WHITE};
use kindle_api::{HEADER_H, SCREEN_H, SCREEN_W};

use crate::fonts::Fonts;
use crate::header::{HOME_BUTTON, TAP_ZONE};
use crate::home::GRAY;

pub const MARGIN: u32 = 80;
/// 目录和网格的内容区从 TOP 开始，到 [`Frame::content_bottom`]
pub const TOP: u32 = HEADER_H + 32;
/// 分段条离屏幕底边的距离
const BAR_FROM_BOTTOM: u32 = 112;
const BAR_H: u32 = 20;
const BAR_GAP: u32 = 6;
/// 分段条的可点区域上下各多出这么多，好点中
const BAR_SLOP: u32 = 36;
const PAD: u32 = 40;
const TEXT_TOP: u32 = 16;
const PX: f32 = 26.0;
/// 两个标签的文字起点和可点区域（Plex Mono 26px 每字约 16px，CONTENTS 约 125px 宽）
const TABS: [(Tab, u32, Rect); 2] = [
    (Tab::Contents, 260, Rect::new(240, 0, 200, TAP_ZONE)),
    (Tab::Pages, 460, Rect::new(440, 0, 180, TAP_ZONE)),
];

const _: () = assert!(BAR_H + BAR_SLOP <= BAR_FROM_BOTTOM);
const _: () = assert!(!HOME_BUTTON.intersects(&TABS[0].2));

/// 当前朝向下的屏幕尺寸，导航屏的版面由它算出
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
}

impl Frame {
    pub const fn of(rot: Rotation) -> Self {
        match rot {
            Rotation::Portrait => Self {
                width: SCREEN_W,
                height: SCREEN_H,
            },
            Rotation::Clockwise => Self {
                width: SCREEN_H,
                height: SCREEN_W,
            },
        }
    }

    /// 内容区宽度（左右各留 [`MARGIN`]）
    pub const fn w(self) -> u32 {
        self.width - 2 * MARGIN
    }

    pub const fn bar_y(self) -> u32 {
        self.height - BAR_FROM_BOTTOM
    }

    pub const fn content_bottom(self) -> u32 {
        self.bar_y() - 20
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Contents,
    Pages,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Hit {
    Back,
    Tab(Tab),
    Screen(usize),
}

/// 画顶栏（先整屏刷白）。`tabs` 为假时只有网格，标签的位置放 `title`
pub fn draw_header(
    fb: &mut Framebuffer,
    fonts: &Fonts,
    tabs: bool,
    active: Tab,
    title: &str,
    right: &str,
) {
    fb.fill(fb.bounds(), WHITE);
    fonts.label.draw(fb, PAD, TEXT_TOP, PX, "‹ BACK", BLACK);
    let rw = fonts.label.measure(PX, right);
    let rx = fb.width - PAD - rw;
    fonts.label.draw(fb, rx, TEXT_TOP, PX, right, BLACK);
    if tabs {
        for (tab, x, _) in TABS {
            let text = match tab {
                Tab::Contents => "CONTENTS",
                Tab::Pages => "PAGES",
            };
            if tab == active {
                fonts.label.draw(fb, x, TEXT_TOP, PX, text, BLACK);
                let w = fonts.label.measure(PX, text);
                fb.fill(Rect::new(x, HEADER_H - 10, w, 4), BLACK);
            } else {
                fonts.label.draw(fb, x, TEXT_TOP, PX, text, GRAY);
            }
        }
    } else {
        let tx = HOME_BUTTON.width;
        let title = crate::home::fit(&fonts.text, PX, title, rx.saturating_sub(tx + 40));
        // 黑体比 Plex Mono 的 ascent 小，下移 4 像素让基线对齐（同 header.rs）
        fonts.text.draw(fb, tx, TEXT_TOP + 4, PX, &title, GRAY);
    }
    fb.fill(Rect::new(0, HEADER_H - 2, fb.width, 2), GRAY);
}

/// 分段条，一段一屏，当前屏实心。只有一屏时不画
pub fn draw_bar(fb: &mut Framebuffer, f: Frame, screen: usize, screens: usize) {
    if screens <= 1 {
        return;
    }
    for i in 0..screens {
        let r = segment(f, i, screens);
        if i == screen {
            fb.fill(r, BLACK);
        } else {
            outline(fb, r, 2, BLACK);
        }
    }
}

/// 点在顶栏或分段条上：返回点到了什么；点在内容区返回 None，由调用方判断
pub fn hit(f: Frame, x: u32, y: u32, tabs: bool, screens: usize) -> Option<Hit> {
    if HOME_BUTTON.contains(x, y) {
        return Some(Hit::Back);
    }
    if tabs {
        if let Some((tab, _, _)) = TABS.iter().find(|(_, _, r)| r.contains(x, y)) {
            return Some(Hit::Tab(*tab));
        }
    }
    let bar = Rect::new(MARGIN, f.bar_y() - BAR_SLOP, f.w(), BAR_H + 2 * BAR_SLOP);
    if screens > 1 && bar.contains(x, y) {
        return Some(Hit::Screen(
            ((x - MARGIN) as usize * screens / f.w() as usize).min(screens - 1),
        ));
    }
    None
}

fn segment(f: Frame, i: usize, n: usize) -> Rect {
    let n32 = n as u32;
    let seg_w = (f.w() - BAR_GAP * (n32 - 1)) / n32;
    Rect::new(
        MARGIN + i as u32 * (seg_w + BAR_GAP),
        f.bar_y(),
        seg_w,
        BAR_H,
    )
}

pub fn outline(fb: &mut Framebuffer, r: Rect, t: u32, gray: u8) {
    fb.fill(Rect::new(r.left, r.top, r.width, t), gray);
    fb.fill(Rect::new(r.left, r.top + r.height - t, r.width, t), gray);
    fb.fill(Rect::new(r.left, r.top, t, r.height), gray);
    fb.fill(Rect::new(r.left + r.width - t, r.top, t, r.height), gray);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_and_bar_hits() {
        let f = Frame::of(Rotation::Portrait);
        assert_eq!(f.bar_y(), 1568);
        assert_eq!(hit(f, 60, 30, true, 11), Some(Hit::Back));
        assert_eq!(hit(f, 300, 30, true, 11), Some(Hit::Tab(Tab::Contents)));
        assert_eq!(hit(f, 500, 40, true, 11), Some(Hit::Tab(Tab::Pages)));
        // 没有标签时那里点了没反应
        assert_eq!(hit(f, 300, 30, false, 11), None);
        let (bar, w) = (f.bar_y(), f.w());
        assert_eq!(hit(f, MARGIN + 2, bar + 5, true, 11), Some(Hit::Screen(0)));
        assert_eq!(
            hit(f, MARGIN + w - 2, bar - 20, true, 11),
            Some(Hit::Screen(10))
        );
        // 只有一屏时没有分段条
        assert_eq!(hit(f, MARGIN + w - 2, bar + 5, true, 1), None);
        // 内容区交给调用方
        assert_eq!(hit(f, 600, 800, true, 11), None);
        // 横屏：分段条更靠上、更宽
        let l = Frame::of(Rotation::Clockwise);
        assert_eq!(
            hit(l, MARGIN + l.w() - 2, l.bar_y() + 5, true, 11),
            Some(Hit::Screen(10))
        );
        assert_eq!(hit(l, 600, f.bar_y(), true, 11), None);
    }
}
