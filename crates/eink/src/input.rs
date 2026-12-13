//! evdev 输入设备（`/dev/input/event*`）。
//!
//! 事件按 16 字节手工解析，而不是用 `libc::input_event`：设备内核是 32 位、
//! `struct timeval` 为 2×32 位，但 musl ≥1.2 在 32 位平台上把 `time_t` 定义成 64 位，
//! libc 里的结构体会变成 24 字节，和内核实际写出来的格式对不上。

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::time::Duration;

/// Kindle Oasis 3 上的设备名（`/sys/class/input/eventN/device/name`），见 docs/device.md
pub const KEYS_DEVICE: &str = "gpio-keys";
pub const TOUCH_DEVICE: &str = "cyttsp5_mt";

pub const EV_SYN: u16 = 0x00;
pub const EV_KEY: u16 = 0x01;
pub const EV_ABS: u16 = 0x03;

pub const KEY_PAGEUP: u16 = 104;
pub const KEY_PAGEDOWN: u16 = 109;
pub const SYN_REPORT: u16 = 0;
pub const BTN_TOOL_FINGER: u16 = 0x145;
pub const BTN_TOUCH: u16 = 0x14a;
pub const ABS_MT_POSITION_X: u16 = 0x35;
pub const ABS_MT_POSITION_Y: u16 = 0x36;
pub const ABS_MT_TRACKING_ID: u16 = 0x39;
pub const ABS_MT_PRESSURE: u16 = 0x3a;

const EVENT_SIZE: usize = 16;
/// EVIOCGABS(code) = _IOR('E', 0x40 + code, struct input_absinfo)，absinfo 是 6 个 i32
const EVIOCGABS_BASE: u32 = 0x8018_4540;
pub const ABS_MT_SLOT: u16 = 0x2f;

/// `EVIOCGMTSLOTS(len)` = `_IOC(_IOC_READ, 'E', 0x0a, len)`
const fn eviocgmtslots(len: usize) -> u32 {
    (2 << 30) | ((len as u32) << 16) | (0x45 << 8) | 0x0a
}
const EVIOCGRAB: u32 = 0x4004_4590; // _IOW('E', 0x90, int)
/// _IOW('E', 0xa0, int)：选择事件时间戳用哪个时钟
const EVIOCSCLOCKID: u32 = 0x4004_45a0;
/// 按键状态位图的字节数：KEY_MAX = 0x2ff，共 KEY_MAX + 1 位
const KEY_BITMAP_LEN: usize = (0x2ff_usize + 1).div_ceil(8);
/// _IOR('E', 0x18, len)：读当前按下的键（位图）
const EVIOCGKEY: u32 = (2 << 30) | ((KEY_BITMAP_LEN as u32) << 16) | (0x45 << 8) | 0x18;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputEvent {
    pub kind: u16,
    pub code: u16,
    pub value: i32,
    /// 内核打的时间戳。时钟默认是 CLOCK_REALTIME，用 [`InputDevice::use_monotonic_clock`] 改成单调时钟
    pub time: Duration,
}

impl InputEvent {
    pub const fn new(kind: u16, code: u16, value: i32) -> Self {
        Self {
            kind,
            code,
            value,
            time: Duration::ZERO,
        }
    }

    pub const SYN: Self = Self::new(EV_SYN, SYN_REPORT, 0);

    /// 时间戳填 0：写入 evdev 后由内核在分发时打上时间。
    fn encode(&self) -> [u8; EVENT_SIZE] {
        let mut b = [0u8; EVENT_SIZE];
        b[8..10].copy_from_slice(&self.kind.to_le_bytes());
        b[10..12].copy_from_slice(&self.code.to_le_bytes());
        b[12..16].copy_from_slice(&self.value.to_le_bytes());
        b
    }

    fn parse(b: &[u8; EVENT_SIZE]) -> Self {
        // 布局：tv_sec(4) tv_usec(4) type(2) code(2) value(4)，小端
        let sec = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        let usec = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
        Self {
            kind: u16::from_le_bytes([b[8], b[9]]),
            code: u16::from_le_bytes([b[10], b[11]]),
            value: i32::from_le_bytes([b[12], b[13], b[14], b[15]]),
            time: Duration::new(sec.into(), usec.min(999_999) * 1000),
        }
    }
}

pub struct InputDevice {
    file: File,
    pub name: String,
    pub path: String,
}

impl InputDevice {
    /// 打开 `/dev/input/eventN`，设备名从 sysfs 读。
    pub fn open(node: &str) -> io::Result<Self> {
        let name = fs::read_to_string(format!("/sys/class/input/{node}/device/name"))?
            .trim()
            .to_owned();
        let path = format!("/dev/input/{node}");
        let file =
            File::open(&path).map_err(|e| io::Error::new(e.kind(), format!("{path}: {e}")))?;
        Ok(Self { file, name, path })
    }

    /// 打开全部 evdev 设备，按编号排序。
    pub fn all() -> io::Result<Vec<Self>> {
        let mut nodes: Vec<String> = fs::read_dir("/sys/class/input")?
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with("event"))
            .collect();
        nodes.sort_by_key(|n| n["event".len()..].parse::<u32>().unwrap_or(u32::MAX));
        nodes.iter().map(|n| Self::open(n)).collect()
    }

    /// 按内核报告的设备名（`/sys/class/input/eventN/device/name`）查找并打开。
    /// 不写死 `eventN`，因为编号会随驱动加载顺序变化。
    pub fn open_by_name(name: &str) -> io::Result<Self> {
        Self::all()?
            .into_iter()
            .find(|d| d.name == name)
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, format!("找不到输入设备 {name:?}"))
            })
    }

    /// 事件时间戳改用单调时钟（CLOCK_MONOTONIC）：默认的系统时间会被校时改动，算出的按住时长就不对了。
    pub fn use_monotonic_clock(&self) -> io::Result<()> {
        // Linux 的 CLOCK_MONOTONIC；不用 libc 常量，它在 macOS 上类型不同，宿主机编译不过
        let clock: libc::c_int = 1;
        // SAFETY: EVIOCSCLOCKID 读一个 int 指针参数
        if unsafe { libc::ioctl(self.file.as_raw_fd(), EVIOCSCLOCKID as _, &clock) } < 0 {
            let err = io::Error::last_os_error();
            return Err(io::Error::new(
                err.kind(),
                format!("{} EVIOCSCLOCKID: {err}", self.path),
            ));
        }
        Ok(())
    }

    /// 独占这个设备：之后其他进程（包括 Amazon 的 framework）收不到它的事件。
    /// 文件关闭时内核自动释放。
    pub fn grab(&self) -> io::Result<()> {
        let one: libc::c_int = 1;
        // SAFETY: EVIOCGRAB 接受一个 int 值参数
        if unsafe { libc::ioctl(self.file.as_raw_fd(), EVIOCGRAB as _, one) } < 0 {
            let err = io::Error::last_os_error();
            let hint = if err.raw_os_error() == Some(libc::EBUSY) {
                "：已被其他进程独占，常见的是前台的 Jobman 或 KOReader，先退出它们"
            } else {
                ""
            };
            return Err(io::Error::new(
                err.kind(),
                format!("独占 {}（{}）失败：{err}{hint}", self.path, self.name),
            ));
        }
        Ok(())
    }

    /// 此刻按住的键（内核维护的状态，不受 `EVIOCGRAB` 影响，注入的事件也算）。
    pub fn pressed_keys(&self) -> io::Result<Vec<u16>> {
        let mut bits = [0u8; KEY_BITMAP_LEN];
        // SAFETY: EVIOCGKEY 的长度编码为 bits 的大小，内核最多写这么多字节
        if unsafe { libc::ioctl(self.file.as_raw_fd(), EVIOCGKEY as _, bits.as_mut_ptr()) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(keys_in_bitmap(&bits))
    }

    /// 绝对坐标轴（如 `ABS_MT_POSITION_X`）的取值范围 (min, max)。
    pub fn abs_range(&self, code: u16) -> io::Result<(i32, i32)> {
        self.abs_info(code).map(|i| (i[1], i[2]))
    }

    /// 多点触控坐标轴（`ABS_MT_*`）在第 0 个触点上的当前值。内核按触点分别存这些值，
    /// 也按它过滤重复上报；`EVIOCGABS` 读到的是 0（2026-12-13 实测），要用 `EVIOCGMTSLOTS`
    pub fn mt_value(&self, code: u16) -> io::Result<i32> {
        let slots = (self.abs_range(ABS_MT_SLOT)?.1.max(0) + 1) as usize;
        // struct input_mt_request_layout { __u32 code; __s32 values[slots]; }
        let mut buf = vec![0i32; 1 + slots];
        buf[0] = i32::from(code);
        // SAFETY: buf 的长度和传给内核的 len 一致
        if unsafe {
            libc::ioctl(
                self.file.as_raw_fd(),
                eviocgmtslots(buf.len() * 4) as _,
                buf.as_mut_ptr(),
            )
        } < 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(buf[1])
    }

    /// struct input_absinfo：value, minimum, maximum, fuzz, flat, resolution
    fn abs_info(&self, code: u16) -> io::Result<[i32; 6]> {
        let mut info = [0i32; 6];
        // SAFETY: info 与 struct input_absinfo 布局一致（6 个 i32）
        if unsafe {
            libc::ioctl(
                self.file.as_raw_fd(),
                (EVIOCGABS_BASE + code as u32) as _,
                info.as_mut_ptr(),
            )
        } < 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(info)
    }

    /// 注入事件：写进这个设备节点，内核把它们当作该设备产生的输入分发给所有读者。
    /// 设备被其他进程 `EVIOCGRAB` 独占时，事件照样送到独占者（实测，docs/device.md）。
    /// 一组事件要以 [`InputEvent::SYN`] 结尾，读者才会处理。
    pub fn inject(&self, events: &[InputEvent]) -> io::Result<()> {
        let bytes: Vec<u8> = events.iter().flat_map(InputEvent::encode).collect();
        OpenOptions::new()
            .write(true)
            .open(&self.path)
            .and_then(|mut f| f.write_all(&bytes))
            .map_err(|e| io::Error::new(e.kind(), format!("写入 {}: {e}", self.path)))
    }

    /// 读出当前可读的事件。没有事件时会阻塞，先用 [`poll`] 判断。
    pub fn read_events(&mut self) -> io::Result<Vec<InputEvent>> {
        let mut buf = [0u8; EVENT_SIZE * 64];
        let n = self.file.read(&mut buf)?;
        if n % EVENT_SIZE != 0 {
            return Err(io::Error::other(format!(
                "{}: 读到 {n} 字节，不是 {EVENT_SIZE} 的倍数",
                self.path
            )));
        }
        Ok(buf[..n]
            .as_chunks::<EVENT_SIZE>()
            .0
            .iter()
            .map(InputEvent::parse)
            .collect())
    }
}

/// 一次完整的触摸：按下位置、抬起位置（触摸屏坐标）和按住时长。
/// 两个位置不同就是滑动，由调用方按距离判断。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Touch {
    pub x: i32,
    pub y: i32,
    pub end_x: i32,
    pub end_y: i32,
    pub held: Duration,
}

/// 把触摸屏的事件流整理成一次次 [`Touch`]（单指）。
///
/// 按住时长用内核给事件打的时间戳相减，而不是读到事件的时刻：kdisplay 刷新屏幕时
/// 读得晚，按读到的时刻算，一次快点曾被记成按住 431 ms（2026-12-13 实测），再慢一点就成了长按。
///
/// 坐标要跨触摸保留：多点触控协议只在数值变化时上报，内核也会过滤与上次相同的值，
/// 所以在同一个 x 上再按一次，这次按下根本没有 X 事件（实测，见 docs/device.md）。
/// 同理，初始值要从内核读（[`TouchTracker::new`]），不能从 0 开始：kdisplay 重启后第一次点在
/// 和重启前最后一次相同的 x 上，会被当成 x = 0，点到了左上角的 HOME（2026-12-13 实测）。
/// 所以没有 `Default`。
#[derive(Debug)]
pub struct TouchTracker {
    x: i32,
    y: i32,
    /// 按下事件的时间戳；按下位置在这一帧的 SYN 时才确定
    down: Option<(Duration, Option<(i32, i32)>)>,
}

impl TouchTracker {
    /// 从内核读出触摸屏当前的坐标作为初始值。
    pub fn new(touch: &InputDevice) -> io::Result<Self> {
        Ok(Self::at(
            touch.mt_value(ABS_MT_POSITION_X)?,
            touch.mt_value(ABS_MT_POSITION_Y)?,
        ))
    }

    fn at(x: i32, y: i32) -> Self {
        Self { x, y, down: None }
    }

    /// 喂一个事件；抬起的那一帧（SYN）返回这次触摸。
    pub fn feed(&mut self, ev: InputEvent) -> Option<Touch> {
        match (ev.kind, ev.code, ev.value) {
            (EV_ABS, ABS_MT_POSITION_X, x) => self.x = x,
            (EV_ABS, ABS_MT_POSITION_Y, y) => self.y = y,
            (EV_KEY, BTN_TOUCH, 1) => self.down = Some((ev.time, None)),
            (EV_KEY, BTN_TOUCH, 0) => {
                let (t, at) = self.down.take()?;
                let (x, y) = at.unwrap_or((self.x, self.y));
                return Some(Touch {
                    x,
                    y,
                    end_x: self.x,
                    end_y: self.y,
                    held: ev.time.saturating_sub(t),
                });
            }
            (EV_SYN, SYN_REPORT, _) => {
                if let Some((_, at @ None)) = &mut self.down {
                    *at = Some((self.x, self.y));
                }
            }
            _ => {}
        }
        None
    }

    /// 丢掉进行中的触摸。休眠前后调用：挂起期间单调时钟不走，跨过休眠的“按下 + 抬起”
    /// 会被算成一次长按（实测 2026-12-05：按电源键时手指碰到屏幕，醒来算出按住 120 秒，
    /// 触发了长按退出）。
    pub fn cancel(&mut self) {
        self.down = None;
    }
}

/// 屏幕像素坐标与触摸屏坐标的换算，按两者的范围线性缩放。
///
/// 前提是触摸坐标与屏幕方向一致（x 向右、y 向下增大、不交换）。
/// 验证过：注入到 Amazon 界面的点击落在预期的按钮上（docs/device.md）。
#[derive(Clone, Copy, Debug)]
pub struct TouchMap {
    x: (i32, i32),
    y: (i32, i32),
    width: u32,
    height: u32,
}

impl TouchMap {
    pub fn new(touch: &InputDevice, width: u32, height: u32) -> io::Result<Self> {
        Ok(Self {
            x: touch.abs_range(ABS_MT_POSITION_X)?,
            y: touch.abs_range(ABS_MT_POSITION_Y)?,
            width,
            height,
        })
    }

    pub fn to_touch(&self, x: u32, y: u32) -> (i32, i32) {
        (scale(x, self.width, self.x), scale(y, self.height, self.y))
    }

    pub fn to_screen(&self, tx: i32, ty: i32) -> (u32, u32) {
        (
            unscale(tx, self.x, self.width),
            unscale(ty, self.y, self.height),
        )
    }
}

fn scale(p: u32, size: u32, (min, max): (i32, i32)) -> i32 {
    let p = i64::from(p.min(size.saturating_sub(1)));
    let span = i64::from(size.saturating_sub(1)).max(1);
    (i64::from(min) + p * i64::from(max - min) / span) as i32
}

fn unscale(v: i32, (min, max): (i32, i32), size: u32) -> u32 {
    let v = i64::from(v.clamp(min, max) - min);
    let span = i64::from(max - min).max(1);
    (v * i64::from(size.saturating_sub(1)) / span) as u32
}

/// 等待任一设备可读，返回每个设备是否可读。`timeout_ms < 0` 表示一直等。
fn keys_in_bitmap(bits: &[u8]) -> Vec<u16> {
    (0..bits.len() * 8)
        .filter(|&i| bits[i / 8] & (1 << (i % 8)) != 0)
        .map(|i| i as u16)
        .collect()
}

pub fn poll(devices: &[&InputDevice], timeout_ms: i32) -> io::Result<Vec<bool>> {
    let mut fds: Vec<libc::pollfd> = devices
        .iter()
        .map(|d| libc::pollfd {
            fd: d.file.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        })
        .collect();
    loop {
        // SAFETY: fds 是有效的 pollfd 数组
        let rv = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, timeout_ms) };
        if rv >= 0 {
            break;
        }
        let err = io::Error::last_os_error();
        if err.kind() != io::ErrorKind::Interrupted {
            return Err(err);
        }
    }
    Ok(fds.iter().map(|p| p.revents & libc::POLLIN != 0).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_32bit_kernel_event() {
        // KEY_PAGEDOWN 按下
        let mut b = [0u8; 16];
        b[8..10].copy_from_slice(&EV_KEY.to_le_bytes());
        b[10..12].copy_from_slice(&KEY_PAGEDOWN.to_le_bytes());
        b[12..16].copy_from_slice(&1i32.to_le_bytes());
        assert_eq!(
            InputEvent::parse(&b),
            InputEvent::new(EV_KEY, KEY_PAGEDOWN, 1)
        );
    }

    #[test]
    fn parses_kernel_timestamp() {
        let mut b = [0u8; EVENT_SIZE];
        b[0..4].copy_from_slice(&12u32.to_le_bytes());
        b[4..8].copy_from_slice(&345_678u32.to_le_bytes());
        assert_eq!(
            InputEvent::parse(&b).time,
            Duration::from_micros(12_345_678)
        );
    }

    #[test]
    fn encode_roundtrips() {
        for ev in [
            InputEvent::new(EV_ABS, ABS_MT_TRACKING_ID, -1),
            InputEvent::new(EV_KEY, KEY_PAGEUP, 1),
            InputEvent::SYN,
        ] {
            assert_eq!(InputEvent::parse(&ev.encode()), ev);
        }
    }

    /// 打上时间戳（测试里代替内核）
    fn at(ev: InputEvent, time: Duration) -> InputEvent {
        InputEvent { time, ..ev }
    }

    fn tap(x: Option<i32>, t: &mut TouchTracker, start: Duration, ms: u64) -> Option<Touch> {
        let mut frame = vec![
            InputEvent::new(EV_KEY, BTN_TOUCH, 1),
            InputEvent::new(EV_ABS, ABS_MT_TRACKING_ID, 0),
        ];
        frame.extend(x.map(|x| InputEvent::new(EV_ABS, ABS_MT_POSITION_X, x)));
        frame.push(InputEvent::SYN);
        for ev in frame {
            assert_eq!(t.feed(at(ev, start)), None);
        }
        let end = start + Duration::from_millis(ms);
        let up = [
            InputEvent::new(EV_ABS, ABS_MT_TRACKING_ID, -1),
            InputEvent::new(EV_KEY, BTN_TOUCH, 0),
            InputEvent::SYN,
        ];
        up.into_iter().find_map(|ev| t.feed(at(ev, end)))
    }

    #[test]
    fn repeated_tap_at_same_x_keeps_position() {
        let mut t = TouchTracker::at(0, 0);
        let now = Duration::from_secs(100);
        assert_eq!(
            tap(Some(100), &mut t, now, 90),
            Some(Touch {
                x: 100,
                y: 0,
                end_x: 100,
                end_y: 0,
                held: Duration::from_millis(90)
            })
        );
        // 第二次点在同一个 x：内核不再发 X 事件
        assert_eq!(
            tap(None, &mut t, now, 1200).map(|t| (t.x, t.held)),
            Some((100, Duration::from_millis(1200)))
        );
    }

    #[test]
    fn first_tap_at_the_kernels_last_x_uses_it() {
        // 重启前最后一次点在 x = 640，内核记着；这次又点在 640，没有 X 事件
        let mut t = TouchTracker::at(640, 30);
        let got = tap(None, &mut t, Duration::from_secs(100), 90);
        assert_eq!(got.map(|t| t.x), Some(640));
    }

    #[test]
    fn cancel_drops_touch_in_progress() {
        let mut t = TouchTracker::at(0, 0);
        let now = Duration::from_secs(100);
        t.feed(at(InputEvent::new(EV_KEY, BTN_TOUCH, 1), now));
        t.feed(at(InputEvent::SYN, now));
        t.cancel();
        let later = now + Duration::from_secs(120);
        assert_eq!(
            t.feed(at(InputEvent::new(EV_KEY, BTN_TOUCH, 0), later)),
            None
        );
        // 之后的触摸照常
        assert!(tap(Some(10), &mut t, later, 50).is_some());
    }

    #[test]
    fn position_is_where_finger_went_down() {
        let mut t = TouchTracker::at(0, 0);
        let now = Duration::from_secs(100);
        for ev in [
            InputEvent::new(EV_KEY, BTN_TOUCH, 1),
            InputEvent::new(EV_ABS, ABS_MT_POSITION_X, 50),
            InputEvent::SYN,
        ] {
            t.feed(at(ev, now));
        }
        // 拖到 900 再抬起：位置仍按按下的算，抬起位置另记（滑动）
        t.feed(at(InputEvent::new(EV_ABS, ABS_MT_POSITION_X, 900), now));
        t.feed(at(InputEvent::SYN, now));
        let up = t.feed(at(InputEvent::new(EV_KEY, BTN_TOUCH, 0), now));
        assert_eq!(up.map(|t| (t.x, t.end_x)), Some((50, 900)));
    }

    #[test]
    fn touch_map_roundtrips_corners() {
        let m = TouchMap {
            x: (0, 1263),
            y: (0, 2047),
            width: 1264,
            height: 1680,
        };
        assert_eq!(m.to_touch(0, 0), (0, 0));
        assert_eq!(m.to_touch(1263, 1679), (1263, 2047));
        assert_eq!(m.to_screen(1263, 2047), (1263, 1679));
        let (tx, ty) = m.to_touch(600, 800);
        let (x, y) = m.to_screen(tx, ty);
        assert!(x.abs_diff(600) <= 1 && y.abs_diff(800) <= 1, "{x},{y}");
    }

    #[test]
    fn eviocgmtslots_matches_linux_header() {
        // EVIOCGMTSLOTS(len) = _IOC(_IOC_READ, 'E', 0x0a, len)；len = 4 * (1 + 10 个触点)
        assert_eq!(eviocgmtslots(44), 0x802c_450a);
    }

    #[test]
    fn eviocgkey_matches_linux_header() {
        // _IOR('E', 0x18, char[96])，与 linux/input.h 的 EVIOCGKEY(len) 一致
        assert_eq!(EVIOCGKEY, 0x8060_4518);
        let mut bits = [0u8; KEY_BITMAP_LEN];
        bits[usize::from(KEY_PAGEUP) / 8] |= 1 << (KEY_PAGEUP % 8);
        bits[usize::from(KEY_PAGEDOWN) / 8] |= 1 << (KEY_PAGEDOWN % 8);
        assert_eq!(keys_in_bitmap(&bits), vec![KEY_PAGEUP, KEY_PAGEDOWN]);
    }
}
