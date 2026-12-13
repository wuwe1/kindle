//! i.MX EPDC（`mxc_epdc_fb`）刷新接口，Kindle "Zelda" 平台（Oasis 2 / Oasis 3）。
//!
//! 结构体和常量照抄 FBInk 的 `eink/mxcfb-kindle.h`（`mxcfb_update_data_zelda` 等），
//! 填字段的方式照着 `fbink.c` 的 `refresh_kindle_zelda()`。
//! 布局写错时内核会读到错位的数据：下面的编译期断言把大小和 ioctl 编号钉死。

use std::io;
use std::mem::size_of;
use std::os::fd::RawFd;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub top: u32,
    pub left: u32,
    pub width: u32,
    pub height: u32,
}

impl Rect {
    pub const fn new(left: u32, top: u32, width: u32, height: u32) -> Self {
        Self {
            top,
            left,
            width,
            height,
        }
    }

    /// 两个矩形是否有重叠的像素
    pub const fn intersects(&self, other: &Rect) -> bool {
        self.left < other.left + other.width
            && other.left < self.left + self.width
            && self.top < other.top + other.height
            && other.top < self.top + self.height
    }

    /// 点 (x, y) 是否落在矩形内（左上含、右下不含）
    pub const fn contains(&self, x: u32, y: u32) -> bool {
        x >= self.left && x < self.left + self.width && y >= self.top && y < self.top + self.height
    }
}

#[repr(C)]
#[derive(Default)]
struct AltBufferData {
    phys_addr: u32,
    width: u32,
    height: u32,
    alt_update_region: Rect,
}

#[repr(C)]
#[derive(Default)]
struct UpdateDataZelda {
    update_region: Rect,
    waveform_mode: u32,
    update_mode: u32,
    update_marker: u32,
    temp: i32,
    flags: u32,
    dither_mode: i32,
    quant_bit: i32,
    alt_buffer_data: AltBufferData,
    hist_bw_waveform_mode: u32,
    hist_gray_waveform_mode: u32,
    ts_pxp: u32,
    ts_epdc: u32,
}

#[repr(C)]
struct UpdateMarkerData {
    update_marker: u32,
    collision_test: u32,
}

// Linux 通用 ioctl 编码（ARM 与 x86 相同）：dir(2) | size(14) | type(8) | nr(8)
const fn ioc(dir: u32, ty: u8, nr: u8, size: usize) -> u32 {
    (dir << 30) | ((size as u32) << 16) | ((ty as u32) << 8) | nr as u32
}
const IOC_WRITE: u32 = 1;
const IOC_READ_WRITE: u32 = 3;

const MXCFB_SEND_UPDATE_ZELDA: u32 = ioc(IOC_WRITE, b'F', 0x2E, size_of::<UpdateDataZelda>());
const MXCFB_WAIT_FOR_UPDATE_COMPLETE: u32 =
    ioc(IOC_READ_WRITE, b'F', 0x2F, size_of::<UpdateMarkerData>());

const _: () = assert!(
    size_of::<UpdateDataZelda>() == 88,
    "mxcfb_update_data_zelda 必须是 88 字节"
);
const _: () = assert!(size_of::<UpdateMarkerData>() == 8);
const _: () = assert!(MXCFB_SEND_UPDATE_ZELDA == 0x4058_462E);
const _: () = assert!(MXCFB_WAIT_FOR_UPDATE_COMPLETE == 0xC008_462F);

const UPDATE_MODE_PARTIAL: u32 = 0;
const UPDATE_MODE_FULL: u32 = 1;
const TEMP_USE_AMBIENT: i32 = 0x1000;
const EPDC_FLAG_FORCE_MONOCHROME: u32 = 0x02;

/// 墨水屏波形。数值是 Zelda 平台的（KOA2 起和旧机型不兼容）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Waveform {
    /// 清屏到白
    Init = 0x0,
    /// 只有黑白两级，快
    Du = 0x1,
    /// 16 级灰度，最高保真，全刷时会闪
    Gc16 = 0x2,
    /// 16 级灰度，适合白底上的文字和界面，不闪
    Gl16 = 0x3,
    /// 最快，只有黑白，适合动画和拖动
    A2 = 0x6,
    /// 交给驱动自动选
    Auto = 257,
}

/// 刷新方式：`Full` 会整块闪一下黑再显示，能清除残影；`Partial` 只改变化的像素。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateMode {
    Partial,
    Full,
}

pub(crate) fn send_update(
    fd: RawFd,
    region: Rect,
    wf: Waveform,
    mode: UpdateMode,
    marker: u32,
) -> io::Result<()> {
    let mut data = UpdateDataZelda {
        update_region: region,
        waveform_mode: wf as u32,
        update_mode: match mode {
            UpdateMode::Partial => UPDATE_MODE_PARTIAL,
            UpdateMode::Full => UPDATE_MODE_FULL,
        },
        update_marker: marker,
        temp: TEMP_USE_AMBIENT,
        flags: if wf == Waveform::A2 {
            EPDC_FLAG_FORCE_MONOCHROME
        } else {
            0
        },
        hist_bw_waveform_mode: Waveform::Du as u32,
        hist_gray_waveform_mode: Waveform::Gc16 as u32,
        ..Default::default()
    };
    // SAFETY: data 是与内核约定布局一致的 #[repr(C)] 结构体，生命周期覆盖整个调用
    let rv = unsafe { libc::ioctl(fd, MXCFB_SEND_UPDATE_ZELDA as _, &mut data) };
    if rv < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub(crate) fn wait_for_complete(fd: RawFd, marker: u32) -> io::Result<()> {
    let mut data = UpdateMarkerData {
        update_marker: marker,
        collision_test: 0,
    };
    // SAFETY: 同上
    let rv = unsafe { libc::ioctl(fd, MXCFB_WAIT_FOR_UPDATE_COMPLETE as _, &mut data) };
    if rv < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intersects_only_when_pixels_overlap() {
        let a = Rect::new(0, 0, 10, 10);
        assert!(a.intersects(&Rect::new(9, 9, 5, 5)));
        assert!(!a.intersects(&Rect::new(10, 0, 5, 5)), "相邻不算重叠");
        assert!(!a.intersects(&Rect::new(0, 10, 5, 5)));
        assert!(Rect::new(2, 2, 2, 2).intersects(&a), "包含也算");
    }
}
