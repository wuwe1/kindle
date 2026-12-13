//! `/dev/fb0` 的 8bpp 灰度 framebuffer。
//!
//! 坐标和灰度都用逻辑值：(0,0) 在左上角，`0` 是黑、`255` 是白。
//! 如果设备报告的是反色灰度（`GRAYSCALE_8BIT_INVERTED`），由这里负责翻转。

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

pub struct Framebuffer {
    file: File,
    map: *mut u8,
    map_len: usize,
    /// 可见区域在映射里的字节偏移
    origin: usize,
    stride: usize,
    pub width: u32,
    pub height: u32,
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
        // SAFETY: (x,y) 在可见区内，offset 落在映射范围内
        let raw = unsafe { *self.map.add(self.offset(x, y)) };
        self.raw(raw)
    }

    pub fn set(&mut self, x: u32, y: u32, gray: u8) {
        if x >= self.width || y >= self.height {
            return;
        }
        let raw = self.raw(gray);
        // SAFETY: 同上
        unsafe { *self.map.add(self.offset(x, y)) = raw };
    }

    pub fn fill(&mut self, r: Rect, gray: u8) {
        let r = self.clip(r);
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
        mxcfb::send_update(self.file.as_raw_fd(), self.clip(region), wf, mode, marker)?;
        Ok(marker)
    }

    /// 阻塞到 `marker` 对应的刷新完成（驱动侧超时 5 秒）。
    pub fn wait(&self, marker: u32) -> io::Result<()> {
        mxcfb::wait_for_complete(self.file.as_raw_fd(), marker)
    }
}

impl Drop for Framebuffer {
    fn drop(&mut self) {
        // SAFETY: map/map_len 来自 open 中成功的 mmap
        unsafe { libc::munmap(self.map.cast(), self.map_len) };
    }
}
