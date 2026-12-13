//! `/dev/fb0` 的 8bpp 灰度 framebuffer。
//!
//! 坐标和灰度都用逻辑值：(0,0) 在左上角，`0` 是黑、`255` 是白。
//! 如果设备报告的是反色灰度（`GRAYSCALE_8BIT_INVERTED`），由这里负责翻转。
//! 屏幕朝向也在这里换算（[`Rotation`]）：`width`/`height` 是当前朝向下的逻辑尺寸，
//! 上层按它画，不用关心设备怎么拿；截屏（读 `get`）得到的也是逻辑方向的画面。

use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;

use crate::mxcfb::{self, Rect, UpdateMode, Waveform};

pub const BLACK: u8 = 0;
pub const WHITE: u8 = 255;

const FBIOGET_VSCREENINFO: u32 = 0x4600;
const FBIOGET_FSCREENINFO: u32 = 0x4602;
const GRAYSCALE_8BIT_INVERTED: u32 = 0x2;

/// `struct fb_var_screeninfo`：40 个 u32，这里只用前几个字段。
#[repr(C)]
struct VarScreenInfo([u32; 40]);
const _: () = assert!(std::mem::size_of::<VarScreenInfo>() == 160);
const VAR_XRES: usize = 0;
const VAR_YRES: usize = 1;
const VAR_XOFFSET: usize = 4;
const VAR_YOFFSET: usize = 5;
const VAR_BPP: usize = 6;
const VAR_GRAYSCALE: usize = 7;

/// `struct fb_fix_screeninfo`；含 `unsigned long`，大小随指针宽度变化。
#[repr(C)]
struct FixScreenInfo {
    id: [u8; 16],
    smem_start: libc::c_ulong,
    smem_len: u32,
    type_: u32,
    type_aux: u32,
    visual: u32,
    xpanstep: u16,
    ypanstep: u16,
    ywrapstep: u16,
    line_length: u32,
    mmio_start: libc::c_ulong,
    mmio_len: u32,
    accel: u32,
    capabilities: u16,
    reserved: [u16; 2],
}
#[cfg(target_pointer_width = "32")]
const _: () = assert!(std::mem::size_of::<FixScreenInfo>() == 68);

/// 屏幕朝向。framebuffer 物理上永远是竖屏（1264×1680）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Rotation {
    #[default]
    Portrait,
    /// 横屏：设备顺时针转 90 度，竖握时在右侧的翻页键到了下边
    Clockwise,
}

pub struct Framebuffer {
    file: File,
    map: *mut u8,
    map_len: usize,
    /// 可见区域在映射里的字节偏移
    origin: usize,
    stride: usize,
    /// 当前朝向下的逻辑尺寸，由 [`Framebuffer::set_rotation`] 维护，不要直接改
    pub width: u32,
    pub height: u32,
    phys_w: u32,
    phys_h: u32,
    rotation: Rotation,
    inverted: bool,
    next_marker: u32,
}

impl Framebuffer {
    pub fn open(path: &str) -> io::Result<Self> {
        let file = OpenOptions::new().read(true).write(true).open(path)?;
        let fd = file.as_raw_fd();

        let mut var = VarScreenInfo([0; 40]);
        // SAFETY: var 大小与内核结构一致（编译期断言）
        if unsafe { libc::ioctl(fd, FBIOGET_VSCREENINFO as _, &mut var) } < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: 全零是 FixScreenInfo 的合法值
        let mut fix: FixScreenInfo = unsafe { std::mem::zeroed() };
        // SAFETY: 同上
        if unsafe { libc::ioctl(fd, FBIOGET_FSCREENINFO as _, &mut fix) } < 0 {
            return Err(io::Error::last_os_error());
        }

        let v = &var.0;
        if v[VAR_BPP] != 8 {
            return Err(io::Error::other(format!(
                "只支持 8bpp，设备是 {}bpp",
                v[VAR_BPP]
            )));
        }
        let stride = fix.line_length as usize;
        let map_len = fix.smem_len as usize;
        let origin = v[VAR_YOFFSET] as usize * stride + v[VAR_XOFFSET] as usize;

        // SAFETY: 映射整个显存；fd 在 self.file 里，活得比映射久（Drop 先 munmap）
        let map = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                map_len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                fd,
                0,
            )
        };
        if map == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }

        Ok(Self {
            file,
            map: map.cast(),
            map_len,
            origin,
            stride,
            width: v[VAR_XRES],
            height: v[VAR_YRES],
            phys_w: v[VAR_XRES],
            phys_h: v[VAR_YRES],
            rotation: Rotation::Portrait,
            inverted: v[VAR_GRAYSCALE] == GRAYSCALE_8BIT_INVERTED,
            next_marker: 1,
        })
    }

    pub fn describe(&self) -> String {
        format!(
            "{}x{} 8bpp, stride={}, 显存 {} 字节, 可见区偏移 {}, 灰度{}",
            self.width,
            self.height,
            self.stride,
            self.map_len,
            self.origin,
            if self.inverted { "反色" } else { "正常" }
        )
    }

    pub fn rotation(&self) -> Rotation {
        self.rotation
    }

    /// 换朝向：之后的画图和刷新都按新朝向的逻辑坐标。显存里已有的内容不动，调用方要整屏重画
    pub fn set_rotation(&mut self, r: Rotation) {
        self.rotation = r;
        (self.width, self.height) = match r {
            Rotation::Portrait => (self.phys_w, self.phys_h),
            Rotation::Clockwise => (self.phys_h, self.phys_w),
        };
    }

    /// 物理坐标（如触摸屏换算出的屏幕像素）→ 当前朝向的逻辑坐标
    pub fn to_logical(&self, px: u32, py: u32) -> (u32, u32) {
        rotate_to_logical(self.rotation, self.phys_h, px, py)
    }

    fn phys(&self, x: u32, y: u32) -> (u32, u32) {
        rotate_to_phys(self.rotation, self.phys_h, x, y)
    }

    /// 已裁剪的逻辑矩形 → 物理矩形
    fn phys_rect(&self, r: Rect) -> Rect {
        rotate_rect(self.rotation, self.phys_h, r)
    }

    pub fn bounds(&self) -> Rect {
        Rect::new(0, 0, self.width, self.height)
    }

    fn raw(&self, gray: u8) -> u8 {
        if self.inverted {
            !gray
        } else {
            gray
        }
    }

    fn offset(&self, x: u32, y: u32) -> usize {
        self.origin + y as usize * self.stride + x as usize
    }

    pub fn get(&self, x: u32, y: u32) -> u8 {
        debug_assert!(x < self.width && y < self.height);
        let (x, y) = self.phys(x, y);
        // SAFETY: (x,y) 在可见区内，offset 落在映射范围内
        let raw = unsafe { *self.map.add(self.offset(x, y)) };
        self.raw(raw)
    }

    pub fn set(&mut self, x: u32, y: u32, gray: u8) {
        if x >= self.width || y >= self.height {
            return;
        }
        let raw = self.raw(gray);
        let (x, y) = self.phys(x, y);
        // SAFETY: 同上
        unsafe { *self.map.add(self.offset(x, y)) = raw };
    }

    pub fn fill(&mut self, r: Rect, gray: u8) {
        let r = self.phys_rect(self.clip(r));
        let raw = self.raw(gray);
        for y in r.top..r.top + r.height {
            let start = self.offset(r.left, y);
            // SAFETY: clip 后整行都在可见区内
            unsafe { std::ptr::write_bytes(self.map.add(start), raw, r.width as usize) };
        }
    }

    /// 把 8 位灰度图（逻辑值，行优先，`data.len() == w*h`）画到 (left, top)，超出屏幕的部分裁掉。
    pub fn blit(&mut self, left: u32, top: u32, w: u32, h: u32, data: &[u8]) {
        assert_eq!(data.len(), (w * h) as usize, "blit 数据长度与尺寸不符");
        let r = self.clip(Rect::new(left, top, w, h));
        if self.rotation == Rotation::Clockwise {
            // 物理的一行是逻辑的一列（x 固定），从源图里隔行取，连续写进显存
            let p = self.phys_rect(r);
            let mut line = vec![0u8; p.width as usize];
            for prow in 0..p.height {
                let x = self.phys_h - 1 - (p.top + prow); // 逻辑 x
                let sx = (x - left) as usize;
                for (i, d) in line.iter_mut().enumerate() {
                    let sy = (r.top - top) as usize + i; // 逻辑 y = 物理 x
                    let v = data[sy * w as usize + sx];
                    *d = if self.inverted { !v } else { v };
                }
                let dst = self.offset(p.left, p.top + prow);
                // SAFETY: phys_rect(clip(..)) 的这一行都在可见区内
                unsafe {
                    std::ptr::copy_nonoverlapping(line.as_ptr(), self.map.add(dst), line.len())
                };
            }
            return;
        }
        for row in 0..r.height {
            let src = &data[(row * w) as usize..][..r.width as usize];
            let dst = self.offset(r.left, r.top + row);
            // SAFETY: clip 后这一行都在可见区内
            let dst =
                unsafe { std::slice::from_raw_parts_mut(self.map.add(dst), r.width as usize) };
            if self.inverted {
                for (d, s) in dst.iter_mut().zip(src) {
                    *d = !*s;
                }
            } else {
                dst.copy_from_slice(src);
            }
        }
    }

    pub fn clip(&self, r: Rect) -> Rect {
        let left = r.left.min(self.width);
        let top = r.top.min(self.height);
        Rect::new(
            left,
            top,
            r.width.min(self.width - left),
            r.height.min(self.height - top),
        )
    }

    /// 把 `region` 刷到屏幕上，返回这次刷新的 marker，可传给 [`Self::wait`]。
    pub fn refresh(&mut self, region: Rect, wf: Waveform, mode: UpdateMode) -> io::Result<u32> {
        let marker = self.next_marker;
        self.next_marker = self.next_marker.wrapping_add(1).max(1);
        let region = self.phys_rect(self.clip(region));
        mxcfb::send_update(self.file.as_raw_fd(), region, wf, mode, marker)?;
        Ok(marker)
    }

    /// 阻塞到 `marker` 对应的刷新完成（驱动侧超时 5 秒）。
    pub fn wait(&self, marker: u32) -> io::Result<()> {
        mxcfb::wait_for_complete(self.file.as_raw_fd(), marker)
    }
}

/// 逻辑 → 物理。顺时针转 90 度时，逻辑的上边是物理的左边、逻辑的右边是物理的上边
fn rotate_to_phys(r: Rotation, phys_h: u32, x: u32, y: u32) -> (u32, u32) {
    match r {
        Rotation::Portrait => (x, y),
        Rotation::Clockwise => (y, phys_h - 1 - x),
    }
}

fn rotate_to_logical(r: Rotation, phys_h: u32, px: u32, py: u32) -> (u32, u32) {
    match r {
        Rotation::Portrait => (px, py),
        Rotation::Clockwise => (phys_h - 1 - py.min(phys_h - 1), px),
    }
}

fn rotate_rect(r: Rotation, phys_h: u32, rect: Rect) -> Rect {
    match r {
        Rotation::Portrait => rect,
        Rotation::Clockwise => Rect::new(
            rect.top,
            phys_h - rect.left - rect.width,
            rect.height,
            rect.width,
        ),
    }
}

impl Drop for Framebuffer {
    fn drop(&mut self) {
        // SAFETY: map/map_len 来自 open 中成功的 mmap
        unsafe { libc::munmap(self.map.cast(), self.map_len) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const H: u32 = 1680;

    #[test]
    fn clockwise_maps_corners_and_back() {
        let cw = Rotation::Clockwise;
        // 逻辑左上角是物理左下角（设备顺时针转后，原来的左下角到了左上）
        assert_eq!(rotate_to_phys(cw, H, 0, 0), (0, H - 1));
        // 逻辑右上角是物理左上角
        assert_eq!(rotate_to_phys(cw, H, H - 1, 0), (0, 0));
        // 逻辑右下角是物理右上角（翻页键所在的右边，现在在下边）
        assert_eq!(rotate_to_phys(cw, H, H - 1, 1263), (1263, 0));
        for (x, y) in [(0, 0), (100, 200), (H - 1, 1263), (840, 632)] {
            let (px, py) = rotate_to_phys(cw, H, x, y);
            assert_eq!(rotate_to_logical(cw, H, px, py), (x, y));
        }
        assert_eq!(rotate_to_phys(Rotation::Portrait, H, 5, 7), (5, 7));
    }

    #[test]
    fn clockwise_rect_covers_the_same_pixels() {
        let r = Rect::new(100, 20, 300, 50); // 逻辑：x 100..400，y 20..70
        let p = rotate_rect(Rotation::Clockwise, H, r);
        assert_eq!(p, Rect::new(20, H - 400, 50, 300));
        // 四个角都落在物理矩形里
        for (x, y) in [(100, 20), (399, 20), (100, 69), (399, 69)] {
            let (px, py) = rotate_to_phys(Rotation::Clockwise, H, x, y);
            assert!(p.contains(px, py), "({x},{y}) → ({px},{py}) 不在 {p:?}");
        }
    }
}
