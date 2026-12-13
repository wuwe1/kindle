//! PNG 与 8 位灰度之间的转换。

use std::io::{self, Cursor};

use crate::fb::Framebuffer;

/// 8 位灰度图：`data.len() == width * height`，0 黑 255 白。
pub struct GrayImage {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

/// 解码任意 PNG（灰度/RGB，带不带 alpha，8/16 位，调色板）为 8 位灰度；
/// 透明部分按白底合成。
pub fn decode_png_gray(bytes: &[u8]) -> io::Result<GrayImage> {
    let mut dec = png::Decoder::new(Cursor::new(bytes));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = dec.read_info().map_err(io::Error::other)?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).map_err(io::Error::other)?;
    let channels = match info.color_type {
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        png::ColorType::Indexed => return Err(io::Error::other("调色板 PNG 未被展开")),
    };
    let (w, h) = (info.width as usize, info.height as usize);
    let mut data = Vec::with_capacity(w * h);
    for row in buf[..info.line_size * h].chunks_exact(info.line_size) {
        for px in row[..w * channels].chunks_exact(channels) {
            let (luma, alpha) = match channels {
                1 => (px[0] as u32, 255),
                2 => (px[0] as u32, px[1] as u32),
                3 => (luma(px[0], px[1], px[2]), 255),
                _ => (luma(px[0], px[1], px[2]), px[3] as u32),
            };
            data.push(((luma * alpha + 255 * (255 - alpha)) / 255) as u8);
        }
    }
    Ok(GrayImage {
        width: info.width,
        height: info.height,
        data,
    })
}

/// ITU-R BT.601 亮度
fn luma(r: u8, g: u8, b: u8) -> u32 {
    (r as u32 * 299 + g as u32 * 587 + b as u32 * 114) / 1000
}

/// 把屏幕可见区编码成 8 位灰度 PNG。
pub fn encode_screen_png(fb: &Framebuffer) -> io::Result<Vec<u8>> {
    let (w, h) = (fb.width, fb.height);
    let mut data = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            data.push(fb.get(x, y));
        }
    }
    encode_png_gray(&GrayImage {
        width: w,
        height: h,
        data,
    })
}

/// 编码成 8 位灰度 PNG。
pub fn encode_png_gray(img: &GrayImage) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, img.width, img.height);
    enc.set_color(png::ColorType::Grayscale);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()
        .and_then(|mut wr| wr.write_image_data(&img.data))
        .map_err(io::Error::other)?;
    Ok(out)
}

/// 保持比例缩小到能放进 `max_w × max_h` 的最大尺寸，每个目标像素取它覆盖的源像素的平均值
/// （box filter）。缩略图要缩 5 倍左右，只取最近邻会把细线和小字丢成随机的点。
pub fn fit_down(img: &GrayImage, max_w: u32, max_h: u32) -> GrayImage {
    let scale = (max_w as f64 / img.width as f64)
        .min(max_h as f64 / img.height as f64)
        .min(1.0);
    let w = ((img.width as f64 * scale).round() as u32).max(1);
    let h = ((img.height as f64 * scale).round() as u32).max(1);
    let (sw, sh) = (img.width as usize, img.height as usize);
    // 每一列、每一行对应的源像素区间 [start, end)，至少一个像素
    let span = |i: u32, n: u32, src: usize| {
        let a = i as usize * src / n as usize;
        let b = ((i as usize + 1) * src / n as usize).max(a + 1);
        (a, b.min(src))
    };
    let cols: Vec<(usize, usize)> = (0..w).map(|x| span(x, w, sw)).collect();
    let mut data = Vec::with_capacity((w * h) as usize);
    let mut sums = vec![0u32; w as usize];
    for y in 0..h {
        let (y0, y1) = span(y, h, sh);
        sums.iter_mut().for_each(|s| *s = 0);
        for row in img.data[y0 * sw..y1 * sw].chunks_exact(sw) {
            for (sum, &(x0, x1)) in sums.iter_mut().zip(&cols) {
                *sum += row[x0..x1].iter().map(|&p| p as u32).sum::<u32>();
            }
        }
        for (sum, &(x0, x1)) in sums.iter().zip(&cols) {
            let n = ((x1 - x0) * (y1 - y0)) as u32;
            data.push(((sum + n / 2) / n) as u8);
        }
    }
    GrayImage {
        width: w,
        height: h,
        data,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode(w: u32, h: u32, color: png::ColorType, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(color);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header().unwrap().write_image_data(data).unwrap();
        out
    }

    #[test]
    fn rgba_transparent_becomes_white_and_rgb_becomes_luma() {
        // 像素：透明黑、不透明纯红
        let png = encode(2, 1, png::ColorType::Rgba, &[0, 0, 0, 0, 255, 0, 0, 255]);
        let img = decode_png_gray(&png).unwrap();
        assert_eq!((img.width, img.height), (2, 1));
        assert_eq!(img.data, vec![255, 76]);
    }

    #[test]
    fn fit_down_averages_and_keeps_aspect() {
        // 4×2：左半黑、右半白，缩到 2×1：两个像素分别是左右两块的平均
        let img = GrayImage {
            width: 4,
            height: 2,
            data: vec![0, 0, 255, 255, 0, 100, 255, 255],
        };
        let small = fit_down(&img, 2, 2);
        assert_eq!((small.width, small.height), (2, 1));
        assert_eq!(small.data, vec![25, 255]);

        // 一页（1264×1616）放进 240×307 的格子
        let page = GrayImage {
            width: 1264,
            height: 1616,
            data: vec![255; 1264 * 1616],
        };
        let t = fit_down(&page, 240, 307);
        assert_eq!((t.width, t.height), (240, 307));
        assert!(t.data.iter().all(|&p| p == 255));
        // 整屏高的旧页面（1264×1680）按高度缩
        let old = GrayImage {
            width: 1264,
            height: 1680,
            data: vec![0; 1264 * 1680],
        };
        assert_eq!((fit_down(&old, 240, 307).width, 307), (231, 307));
        // 本来就小的不放大
        assert_eq!(fit_down(&small, 100, 100).width, 2);
    }

    #[test]
    fn png_gray_roundtrips() {
        let img = GrayImage {
            width: 3,
            height: 2,
            data: vec![0, 1, 2, 253, 254, 255],
        };
        assert_eq!(
            decode_png_gray(&encode_png_gray(&img).unwrap())
                .unwrap()
                .data,
            img.data
        );
    }

    #[test]
    fn gray_passes_through() {
        let png = encode(3, 1, png::ColorType::Grayscale, &[0, 128, 255]);
        assert_eq!(decode_png_gray(&png).unwrap().data, vec![0, 128, 255]);
    }
    #[test]
    fn decodes_4bit_grayscale_full_range() {
        // kindle 命令把页面转成 4 位灰度（墨水屏只有 16 级）以减小体积
        let mut bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut bytes, 4, 1);
            enc.set_color(png::ColorType::Grayscale);
            enc.set_depth(png::BitDepth::Four);
            let mut w = enc.write_header().unwrap();
            w.write_image_data(&[0x0f, 0x8f]).unwrap(); // 像素 0, 15, 8, 15
        }
        let img = decode_png_gray(&bytes).unwrap();
        assert_eq!(img.data, [0, 255, 136, 255]);
    }
}
