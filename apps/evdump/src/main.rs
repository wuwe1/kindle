//! 监听全部 evdev 设备并打印原始事件（不独占，不影响 framework）。
//! 用法：evdump [秒数=20]
//! 用来确认某个物理按键 / 传感器到底对应哪个设备、发什么事件。

use std::io;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use eink::input::{self, InputDevice, EV_SYN};

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("evdump: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> io::Result<()> {
    let secs: u64 = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(20);
    let mut devs = InputDevice::all()?;
    for d in &devs {
        println!("{} {}", d.path, d.name);
    }
    println!("监听 {secs} 秒……");
    let start = Instant::now();
    let deadline = start + Duration::from_secs(secs);
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        let refs: Vec<&InputDevice> = devs.iter().collect();
        let ready = input::poll(&refs, left.as_millis().min(i32::MAX as u128) as i32)?;
        for (d, r) in devs.iter_mut().zip(ready) {
            if !r {
                continue;
            }
            for ev in d.read_events()? {
                if ev.kind == EV_SYN {
                    continue;
                }
                println!(
                    "{:>7.3}s {:<18} {} type={} code={} value={}",
                    start.elapsed().as_secs_f32(),
                    d.name,
                    d.path,
                    ev.kind,
                    ev.code,
                    ev.value
                );
            }
        }
    }
    println!("结束");
    Ok(())
}
