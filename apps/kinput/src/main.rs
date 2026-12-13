//! kinput：往真实输入设备注入触摸和按键，让脚本或 AI agent 能自己操作 Kindle、自己验证。
//!
//! 坐标用屏幕像素（1264×1680，左上角为原点），自动换算成触摸屏坐标。
//! 事件顺序照抄真实触摸（docs/device.md「触摸事件序列」），Amazon 界面和 kdisplay 都分不出真假。
//!
//!   kinput tap X Y                 点一下
//!   kinput hold X Y 毫秒           按住
//!   kinput swipe X1 Y1 X2 Y2 毫秒  滑动
//!   kinput key pageup|pagedown|<键码> [按住毫秒]
//!   kinput held                       打印此刻按住的键码
//!   kinput held pageup pagedown …     其中任一键按住时退出码 0，否则 1（开机脚本用）

use std::io;
use std::process::ExitCode;
use std::thread::sleep;
use std::time::Duration;

use eink::input::{
    InputDevice, InputEvent, TouchMap, ABS_MT_POSITION_X, ABS_MT_POSITION_Y, ABS_MT_PRESSURE,
    ABS_MT_SLOT, ABS_MT_TRACKING_ID, BTN_TOOL_FINGER, BTN_TOUCH, EV_ABS, EV_KEY, KEYS_DEVICE,
    KEY_PAGEDOWN, KEY_PAGEUP, TOUCH_DEVICE,
};
use eink::Framebuffer;

/// 点击时手指停留的时间：太短的话部分界面不认
const TAP: Duration = Duration::from_millis(80);
/// 滑动时每步间隔（约 60 Hz，和真实触摸屏的上报频率同量级）
const STEP: Duration = Duration::from_millis(16);

const USAGE: &str = "用法：kinput tap X Y | hold X Y 毫秒 | swipe X1 Y1 X2 Y2 毫秒 \
                     | key pageup|pagedown|<键码> [按住毫秒] | held [键…]";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("kinput: {e}");
            ExitCode::FAILURE
        }
    }
}

fn key_code(name: &str) -> io::Result<u16> {
    match name {
        "pageup" => Ok(KEY_PAGEUP),
        "pagedown" => Ok(KEY_PAGEDOWN),
        n => n
            .parse()
            .map_err(|_| io::Error::other(format!("不认识的键：{n}\n{USAGE}"))),
    }
}

fn run(args: &[String]) -> io::Result<ExitCode> {
    if args.first().map(String::as_str) == Some("held") {
        let held = InputDevice::open_by_name(KEYS_DEVICE)?.pressed_keys()?;
        if args.len() == 1 {
            println!(
                "{}",
                held.iter()
                    .map(u16::to_string)
                    .collect::<Vec<_>>()
                    .join(" ")
            );
            return Ok(ExitCode::SUCCESS);
        }
        let wanted = args[1..]
            .iter()
            .map(|a| key_code(a))
            .collect::<io::Result<Vec<_>>>()?;
        let any = wanted.iter().any(|k| held.contains(k));
        return Ok(if any {
            ExitCode::SUCCESS
        } else {
            ExitCode::from(1)
        });
    }
    inject(args).map(|()| ExitCode::SUCCESS)
}

fn inject(args: &[String]) -> io::Result<()> {
    let nums = |from: usize, n: usize| -> io::Result<Vec<u32>> {
        let v = args
            .get(from..from + n)
            .filter(|_| args.len() == from + n)
            .ok_or_else(|| io::Error::other(USAGE))?;
        v.iter()
            .map(|s| {
                s.parse()
                    .map_err(|_| io::Error::other(format!("不是非负整数：{s}\n{USAGE}")))
            })
            .collect()
    };
    match args.first().map(String::as_str) {
        Some("tap") => {
            let p = nums(1, 2)?;
            Touch::open()?.stroke(&[(p[0], p[1])], TAP)
        }
        Some("hold") => {
            let p = nums(1, 3)?;
            Touch::open()?.stroke(&[(p[0], p[1])], Duration::from_millis(p[2].into()))
        }
        Some("swipe") => {
            let p = nums(1, 5)?;
            let steps = (p[4] / STEP.as_millis() as u32).max(2);
            let path: Vec<(u32, u32)> = (0..=steps)
                .map(|i| (lerp(p[0], p[2], i, steps), lerp(p[1], p[3], i, steps)))
                .collect();
            Touch::open()?.stroke(&path, STEP)
        }
        Some("key") => {
            let code = key_code(args.get(1).ok_or_else(|| io::Error::other(USAGE))?)?;
            let held = match args.get(2) {
                Some(ms) => Duration::from_millis(ms.parse().map_err(|_| io::Error::other(USAGE))?),
                None => TAP,
            };
            let keys = InputDevice::open_by_name(KEYS_DEVICE)?;
            keys.inject(&[InputEvent::new(EV_KEY, code, 1), InputEvent::SYN])?;
            sleep(held);
            keys.inject(&[InputEvent::new(EV_KEY, code, 0), InputEvent::SYN])
        }
        _ => Err(io::Error::other(USAGE)),
    }
}

fn lerp(a: u32, b: u32, i: u32, n: u32) -> u32 {
    (i64::from(a) + (i64::from(b) - i64::from(a)) * i64::from(i) / i64::from(n)) as u32
}

struct Touch {
    dev: InputDevice,
    map: TouchMap,
    pressure: i32,
}

impl Touch {
    fn open() -> io::Result<Self> {
        let fb = Framebuffer::open("/dev/fb0")?;
        let dev = InputDevice::open_by_name(TOUCH_DEVICE)?;
        let map = TouchMap::new(&dev, fb.width, fb.height)?;
        let (lo, hi) = dev.abs_range(ABS_MT_PRESSURE)?;
        Ok(Self {
            dev,
            map,
            pressure: lo + (hi - lo) / 2,
        })
    }

    /// 在 path[0] 按下，依次移到后面的点（每点停 dwell），最后在终点抬起。
    fn stroke(&self, path: &[(u32, u32)], dwell: Duration) -> io::Result<()> {
        let pos = |&(x, y): &(u32, u32)| {
            let (tx, ty) = self.map.to_touch(x, y);
            [
                InputEvent::new(EV_ABS, ABS_MT_POSITION_X, tx),
                InputEvent::new(EV_ABS, ABS_MT_POSITION_Y, ty),
            ]
        };
        let (first, rest) = path
            .split_first()
            .ok_or_else(|| io::Error::other("空路径"))?;
        let mut down = vec![
            // 写进第 0 个触点，和真实的单指触摸一样：不指定的话，事件进的是内核“当前”的触点，
            // 坐标存在别处，和真实触摸的重复过滤、kdisplay 启动时读的初始坐标都对不上（2026-12-13）
            InputEvent::new(EV_ABS, ABS_MT_SLOT, 0),
            InputEvent::new(EV_KEY, BTN_TOUCH, 1),
            InputEvent::new(EV_ABS, ABS_MT_TRACKING_ID, 0),
        ];
        down.extend(pos(first));
        down.extend([
            InputEvent::new(EV_ABS, ABS_MT_PRESSURE, self.pressure),
            InputEvent::new(EV_KEY, BTN_TOOL_FINGER, 1),
            InputEvent::SYN,
        ]);
        self.dev.inject(&down)?;
        sleep(dwell);
        for p in rest {
            let mut ev = pos(p).to_vec();
            ev.push(InputEvent::SYN);
            self.dev.inject(&ev)?;
            sleep(dwell);
        }
        self.dev.inject(&[
            InputEvent::new(EV_ABS, ABS_MT_TRACKING_ID, -1),
            InputEvent::new(EV_KEY, BTN_TOUCH, 0),
            InputEvent::new(EV_KEY, BTN_TOOL_FINGER, 0),
            InputEvent::SYN,
        ])
    }
}
