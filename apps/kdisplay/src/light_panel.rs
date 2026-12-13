//! 前光调节面板：平时不显示，点首页状态行末尾的“前光”打开，从底部盖住列表的下半部分。
//!
//! ```text
//! BRIGHTNESS                                 OFF
//! [OFF] ▢ ▢ ▢ ▢ ▢ ▢ ▢ ▢ ▢ ▢ ▢ ▢       点哪格就设到哪档（0、2、…、24）
//! WARMTH                                      20
//! [0]   ■ ■ ■ ■ ■ ■ ■ ■ ■ ■ ▢ ▢
//! ☐ AUTO                                  [DONE]
//! ```
//!
//! 格子的位置只在 [`cell`] 等几个函数里算，画和判断点击共用，不会对不上。

use eink::{Framebuffer, Rect, BLACK, WHITE};
use kindle_api::{Light, LIGHT_MAX};

use crate::fonts::Fonts;
use crate::home::GRAY;

pub const PANEL: Rect = Rect::new(0, 1080, 1264, 600);
const MARGIN: u32 = 80;
/// 每格代表的档数：0、2、…、24 共 13 格
const STEP: u8 = 2;
const CELLS: u8 = LIGHT_MAX / STEP + 1;
const CELL_W: u32 = 72;
const CELL_H: u32 = 72;
const GAP: u32 = 12;
const BORDER: u32 = 3;
// 编译期检查：13 格放得下
const _: () = assert!(
    MARGIN + CELLS as u32 * CELL_W + (CELLS as u32 - 1) * GAP <= PANEL.width - MARGIN,
    "前光面板的格子超出屏幕宽度：减小 CELL_W 或 GAP"
);

/// 面板上点到了什么
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Level(u8),
    Warmth(u8),
    Auto,
    Done,
}

#[derive(Clone, Copy)]
enum Slider {
    Level,
    Warmth,
}

impl Slider {
    fn label_top(self) -> u32 {
        PANEL.top
            + match self {
                Slider::Level => 50,
                Slider::Warmth => 240,
            }
    }

    fn hit(self, value: u8) -> Hit {
        match self {
            Slider::Level => Hit::Level(value),
            Slider::Warmth => Hit::Warmth(value),
        }
    }
}

/// 第 i 格（从 0 起）
fn cell(slider: Slider, i: u8) -> Rect {
    Rect::new(
        MARGIN + i as u32 * (CELL_W + GAP),
        slider.label_top() + 70,
        CELL_W,
        CELL_H,
    )
}

fn auto_box() -> Rect {
    Rect::new(MARGIN, PANEL.top + 440, 56, 56)
}

fn done_button() -> Rect {
    Rect::new(PANEL.width - MARGIN - 200, PANEL.top + 420, 200, 96)
}

/// 值对应的格（不是 2 的倍数时取最近的一格）
fn index(value: u8) -> u8 {
    value.div_ceil(STEP).min(CELLS - 1)
}

/// 点在面板内某处时点到了什么；空白处为 None。调用方先判断点是否在 [`PANEL`] 内。
pub fn hit(x: u32, y: u32) -> Option<Hit> {
    for slider in [Slider::Level, Slider::Warmth] {
        for i in 0..CELLS {
            // 可点区域上下各放宽一点，格子之间的缝也算前一格
            let c = cell(slider, i);
            let r = Rect::new(c.left, c.top - 20, CELL_W + GAP, CELL_H + 40);
            if r.contains(x, y) {
                return Some(slider.hit(i * STEP));
            }
        }
    }
    // “自动亮度”连同文字一起可点
    let a = auto_box();
    if Rect::new(a.left, a.top - 20, 420, a.height + 40).contains(x, y) {
        return Some(Hit::Auto);
    }
    if done_button().contains(x, y) {
        return Some(Hit::Done);
    }
    None
}

/// 画面板（调用方负责刷新 [`PANEL`]）。
pub fn draw(fb: &mut Framebuffer, fonts: &Fonts, light: Light) {
    fb.fill(PANEL, WHITE);
    fb.fill(Rect::new(0, PANEL.top, PANEL.width, BORDER), BLACK);
    for (slider, label, value, zero) in [
        (Slider::Level, "BRIGHTNESS", light.level, "OFF"),
        (Slider::Warmth, "WARMTH", light.warmth, "0"),
    ] {
        let top = slider.label_top();
        fonts.label.draw(fb, MARGIN, top + 10, 26.0, label, GRAY);
        let v = if value == 0 {
            zero.to_owned()
        } else {
            value.to_string()
        };
        let w = fonts.value.measure(56.0, &v);
        fonts
            .value
            .draw(fb, PANEL.width - MARGIN - w, top - 6, 56.0, &v, BLACK);
        let sel = index(value);
        for i in 0..CELLS {
            let c = cell(slider, i);
            if i > 0 && i <= sel {
                fb.fill(c, BLACK);
            } else {
                // 选中“OFF”/“0”那格时边框加粗
                outline(
                    fb,
                    c,
                    if i == 0 && sel == 0 {
                        3 * BORDER
                    } else {
                        BORDER
                    },
                );
            }
            if i == 0 {
                let tw = fonts.label.measure(22.0, zero);
                fonts.label.draw(
                    fb,
                    c.left + (CELL_W - tw) / 2,
                    c.top + 22,
                    22.0,
                    zero,
                    BLACK,
                );
            }
        }
    }
    let a = auto_box();
    outline(fb, a, BORDER);
    if light.auto {
        fb.fill(
            Rect::new(a.left + 12, a.top + 12, a.width - 24, a.height - 24),
            BLACK,
        );
    }
    fonts
        .label
        .draw(fb, a.left + a.width + 20, a.top + 12, 28.0, "AUTO", BLACK);
    let d = done_button();
    outline(fb, d, BORDER);
    let tw = fonts.label.measure(30.0, "DONE");
    fonts.label.draw(
        fb,
        d.left + (d.width - tw) / 2,
        d.top + 30,
        30.0,
        "DONE",
        BLACK,
    );
}

fn outline(fb: &mut Framebuffer, r: Rect, t: u32) {
    for edge in [
        Rect::new(r.left, r.top, r.width, t),
        Rect::new(r.left, r.top + r.height - t, r.width, t),
        Rect::new(r.left, r.top, t, r.height),
        Rect::new(r.left + r.width - t, r.top, t, r.height),
    ] {
        fb.fill(edge, BLACK);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn center(r: Rect) -> (u32, u32) {
        (r.left + r.width / 2, r.top + r.height / 2)
    }

    #[test]
    fn every_cell_maps_to_its_value() {
        for i in 0..CELLS {
            let (x, y) = center(cell(Slider::Level, i));
            assert_eq!(hit(x, y), Some(Hit::Level(i * STEP)));
            let (x, y) = center(cell(Slider::Warmth, i));
            assert_eq!(hit(x, y), Some(Hit::Warmth(i * STEP)));
        }
        assert_eq!(
            hit(
                center(cell(Slider::Level, CELLS - 1)).0,
                cell(Slider::Level, 0).top
            ),
            Some(Hit::Level(LIGHT_MAX))
        );
    }

    #[test]
    fn buttons_and_blank_space() {
        let (x, y) = center(auto_box());
        assert_eq!(hit(x, y), Some(Hit::Auto));
        let (x, y) = center(done_button());
        assert_eq!(hit(x, y), Some(Hit::Done));
        assert_eq!(hit(PANEL.width - 10, PANEL.top + 10), None);
    }

    #[test]
    fn odd_values_round_to_nearest_cell() {
        assert_eq!(index(0), 0);
        assert_eq!(index(1), 1);
        assert_eq!(index(18), 9);
        assert_eq!(index(24), 12);
        assert_eq!(index(30), 12);
    }

    #[test]
    fn panel_fits_on_screen() {
        assert!(done_button().top + done_button().height <= PANEL.top + PANEL.height);
        let last = cell(Slider::Warmth, CELLS - 1);
        assert!(last.top + last.height < auto_box().top);
    }
}
