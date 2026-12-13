//! 用 TrueType/OpenType 字体在 framebuffer 上画文字（ab_glyph 栅格化，按覆盖率与底色混合）。
//!
//! 为什么不用 fontdue：它在 `Font::from_bytes` 时就解析全部字形。设备自带的
//! STHeitiMedium.ttf（10.5MB，几万个汉字）加载完占 250MB 以上，在只有 482MB 内存的
//! Kindle 上直接被 OOM killer 杀掉（2026-12-04 实测）。ab_glyph 是按需解析的，
//! 常驻内存基本就是字体文件本身。

use std::fs;
use std::io;

use ab_glyph::{point, Font as _, FontArc, GlyphId, PxScale, PxScaleFont, ScaleFont};

use crate::fb::Framebuffer;

/// 一组按顺序回退的字体：每个字符用第一个有这个字形的字体画。
/// 例如 [Plex Sans, 华文黑体]：字母和数字用 Plex，汉字回退到黑体。
#[derive(Clone)]
pub struct Font {
    faces: Vec<FontArc>,
}

impl Font {
    pub fn load(path: &str) -> io::Result<Self> {
        let bytes = fs::read(path)?;
        let face =
            FontArc::try_from_vec(bytes).map_err(|e| io::Error::other(format!("{path}: {e}")))?;
        Ok(Self { faces: vec![face] })
    }

    /// 编译进二进制的字体（`include_bytes!`）
    pub fn from_static(name: &str, bytes: &'static [u8]) -> io::Result<Self> {
        let face =
            FontArc::try_from_slice(bytes).map_err(|e| io::Error::other(format!("{name}: {e}")))?;
        Ok(Self { faces: vec![face] })
    }

    /// 在后面接上回退字体（共享字体数据，不复制）
    pub fn fallback(mut self, other: &Font) -> Self {
        self.faces.extend(other.faces.iter().cloned());
        self
    }

    /// 各字体按 `px` 缩放后的度量。`px` 按第一个字体解释（ab_glyph 的 PxScale：ascent − descent 的像素高度），
    /// 回退字体换算成相同的 em 大小，同一行里两种字体的字号才一致。
    fn scaled(&self, px: f32) -> Vec<PxScaleFont<&FontArc>> {
        let em = |f: &FontArc| f.units_per_em().unwrap_or(1000.0);
        let first = &self.faces[0];
        let em_px = px * em(first) / first.height_unscaled();
        self.faces
            .iter()
            .map(|f| f.as_scaled(PxScale::from(em_px * f.height_unscaled() / em(f))))
            .collect()
    }

    /// 字形：(第几个字体, 字形)。所有字体都没有的排版字符（如不换行连字符 U+2011，系统黑体里没有）
    /// 换成形状相同的普通字符，否则画出来是方框（2026-12-04 首页上的 “Wi‑Fi” 实测）。
    fn glyph(&self, c: char) -> (usize, GlyphId) {
        let find = |c: char| {
            self.faces
                .iter()
                .enumerate()
                .find_map(|(i, f)| Some((i, f.glyph_id(c))).filter(|(_, id)| id.0 != 0))
        };
        if let Some(g) = find(c) {
            return g;
        }
        let similar = match c {
            '\u{2010}' | '\u{2011}' | '\u{2012}' | '\u{2212}' => '-',
            '\u{00a0}' | '\u{2007}' | '\u{202f}' => ' ',
            _ => return (0, GlyphId(0)),
        };
        find(similar).unwrap_or((0, GlyphId(0)))
    }

    /// 逐字排版：每个字形的 (字体, 字形, 笔位 x)，以及总宽度。字距调整只在同一字体的相邻字形之间做。
    fn layout(
        &self,
        scaled: &[PxScaleFont<&FontArc>],
        text: &str,
    ) -> (Vec<(usize, GlyphId, f32)>, f32) {
        let mut pen = 0.0;
        let mut prev: Option<(usize, GlyphId)> = None;
        let mut glyphs = Vec::new();
        for c in text.chars() {
            let (i, id) = self.glyph(c);
            if let Some((pi, p)) = prev {
                if pi == i {
                    pen += scaled[i].kern(p, id);
                }
            }
            glyphs.push((i, id, pen));
            pen += scaled[i].h_advance(id);
            prev = Some((i, id));
        }
        (glyphs, pen)
    }

    /// 一行文字的宽度（像素），含字距调整
    pub fn measure(&self, px: f32, text: &str) -> u32 {
        self.layout(&self.scaled(px), text).1.round() as u32
    }

    /// 行高（第一个字体的 ascent - descent + line gap），用于排版
    pub fn line_height(&self, px: f32) -> u32 {
        let s = &self.scaled(px)[0];
        (s.height() + s.line_gap()).round() as u32
    }

    /// 以 (x, top) 为左上角画一行文字，返回画出的宽度。基线按第一个字体的 ascent 定，
    /// 回退字体的字形（如汉字）可能略微超出 top。
    pub fn draw(
        &self,
        fb: &mut Framebuffer,
        x: u32,
        top: u32,
        px: f32,
        text: &str,
        gray: u8,
    ) -> u32 {
        let scaled = self.scaled(px);
        let baseline = top as f32 + scaled[0].ascent();
        let (glyphs, width) = self.layout(&scaled, text);
        for (i, id, pen) in glyphs {
            let glyph =
                id.with_scale_and_position(scaled[i].scale(), point(x as f32 + pen, baseline));
            if let Some(outline) = self.faces[i].outline_glyph(glyph) {
                let b = outline.px_bounds();
                outline.draw(|gx, gy, coverage| {
                    let (px_x, px_y) = (b.min.x as i64 + gx as i64, b.min.y as i64 + gy as i64);
                    if px_x < 0 || px_y < 0 || px_x >= fb.width as i64 || px_y >= fb.height as i64 {
                        return;
                    }
                    let (px_x, px_y) = (px_x as u32, px_y as u32);
                    let a = (coverage.clamp(0.0, 1.0) * 255.0).round() as u32;
                    let bg = fb.get(px_x, px_y) as u32;
                    fb.set(px_x, px_y, ((bg * (255 - a) + gray as u32 * a) / 255) as u8);
                });
            }
        }
        width.round() as u32
    }

    /// 在 [0, width) 内水平居中画一行
    pub fn draw_centered(
        &self,
        fb: &mut Framebuffer,
        top: u32,
        px: f32,
        text: &str,
        gray: u8,
    ) -> u32 {
        let w = self.measure(px, text);
        let x = fb.width.saturating_sub(w) / 2;
        self.draw(fb, x, top, px, text, gray)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 测试用字体：仓库里嵌给 kdisplay 的那几个
    fn plex() -> Font {
        Font::from_static(
            "plex",
            include_bytes!("../../../assets/fonts/IBMPlexSans-Light.otf"),
        )
        .unwrap()
    }
    fn mono() -> Font {
        Font::from_static(
            "mono",
            include_bytes!("../../../assets/fonts/IBMPlexMono-Regular.otf"),
        )
        .unwrap()
    }

    #[test]
    fn falls_back_per_character() {
        let f = plex().fallback(&mono());
        // Plex Sans 有 'A'，用第一个字体
        assert_eq!(f.glyph('A').0, 0);
        // 汉字两个都没有：回退链里没有黑体时返回 notdef，不 panic
        assert_eq!(f.glyph('汉'), (0, GlyphId(0)));
    }

    #[test]
    fn single_face_scale_is_unchanged() {
        // 只有一个字体时 px 的含义和以前一样（ab_glyph 的 PxScale），已有界面的字号不变
        let f = plex();
        let s = &f.scaled(100.0)[0];
        assert!((s.height() - 100.0).abs() < 0.01, "{}", s.height());
    }

    #[test]
    fn fallback_face_gets_same_em() {
        let f = plex().fallback(&mono());
        let s = f.scaled(100.0);
        let em = |i: usize| {
            s[i].scale().y * f.faces[i].units_per_em().unwrap() / f.faces[i].height_unscaled()
        };
        assert!((em(0) - em(1)).abs() < 0.01, "{} != {}", em(0), em(1));
    }

    #[test]
    fn digits_are_tabular() {
        // 时钟换数字时不跳动：靠字体本身的数字等宽（渲染器不做 OpenType tnum 替换）
        let f = plex();
        let w: Vec<u32> = ('0'..='9')
            .map(|d| f.measure(200.0, &d.to_string()))
            .collect();
        assert!(w.iter().all(|&x| x == w[0]), "{w:?}");
    }
}
