//! 电源键休眠：和 Amazon 的 powerd 配合，见 docs/power.md。
//!
//! 平时 `preventScreenSaver=1`（不自动休眠，随时能收推送），powerd 因此忽略电源键；
//! 但 hal 仍会发 `powerButtonPressed` 事件。收到后画休眠画面、解除阻止、替用户“按”一次电源键，
//! powerd 就走正常流程：screenSaver → readyToSuspend → 挂起（suspend-to-RAM）。
//! 电源键唤醒后 powerd 发 `outOfScreenSaver`，此时恢复阻止并整屏重画。

use std::io::{self, BufRead, BufReader};
#[cfg(target_os = "linux")]
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use crate::device;

#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    /// 用户按了电源键（设备醒着时）
    ButtonPressed,
    /// kdisplay 自己要休眠：空闲太久，或 `kindle sleep`
    SleepRequested,
    /// powerd 进入屏保，马上要挂起
    GoingToSleep,
    /// 从屏保或挂起中醒来
    WokeUp,
    /// 其他 powerd 事件，只记日志（如 `suspending "mem"`、`wakeupFromSuspend 264`）
    Other(String),
}

fn parse(source: &str, line: &str) -> Option<Event> {
    match (source, line.split_whitespace().next()?) {
        ("com.lab126.hal", "powerButtonPressed") => Some(Event::ButtonPressed),
        ("com.lab126.powerd", "goingToScreenSaver") => Some(Event::GoingToSleep),
        ("com.lab126.powerd", "outOfScreenSaver") => Some(Event::WokeUp),
        ("com.lab126.powerd", _) => Some(Event::Other(line.trim().to_owned())),
        _ => None,
    }
}

/// 后台监听 lipc 事件；`lipc-wait-event` 退出就隔几秒重启它。
pub fn listen(tx: mpsc::Sender<Event>) {
    for (source, events) in [
        ("com.lab126.hal", "powerButtonPressed"),
        // 后几个只记日志：挂起/唤醒的完整过程，以及挂了多久（wakeupFromSuspend 的参数，秒）
        (
            "com.lab126.powerd",
            "goingToScreenSaver,outOfScreenSaver,readyToSuspend,suspending,resuming,wakeupFromSuspend,battLevelChanged",
        ),
    ] {
        let tx = tx.clone();
        thread::spawn(move || loop {
            let mut cmd = Command::new("lipc-wait-event");
            cmd.args(["-m", source, events]).stdout(Stdio::piped());
            // kdisplay 退出时让内核杀掉它，否则会一直留着（实测：每次重启 kdisplay 留下一对）。
            // prctl 只有 Linux 有；在 Mac 上编译只是为了跑单元测试
            #[cfg(target_os = "linux")]
            // SAFETY: pre_exec 里只调用 async-signal-safe 的 prctl
            unsafe {
                cmd.pre_exec(|| {
                    if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) < 0 {
                        return Err(io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
            match cmd.spawn() {
                Ok(mut child) => {
                    let out = child.stdout.take().expect("已设置 piped");
                    for line in BufReader::new(out).lines().map_while(Result::ok) {
                        if let Some(ev) = parse(source, &line) {
                            if tx.send(ev).is_err() {
                                let _ = child.kill();
                                return;
                            }
                        }
                    }
                    let _ = child.wait();
                    log!("lipc-wait-event {source} 退出了，重启");
                }
                Err(e) => log!("启动 lipc-wait-event 失败：{e}"),
            }
            thread::sleep(Duration::from_secs(3));
        });
    }
}

/// 唤醒后这么久内的电源键事件都当作“唤醒的那一下”：唤醒按键在醒来后也会以
/// powerButtonPressed 发出，和 outOfScreenSaver 几乎同时到达，先后不定（实测）。
const WAKE_GRACE: Duration = Duration::from_secs(3);
/// 请求休眠后这么久还醒着（powerd 没有执行），就放弃等待，让电源键重新可用。
/// 用单调时钟计时，挂起期间不计入。
const SLEEP_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Awake,
    Sleeping { since: Instant },
    JustWoke { at: Instant },
}

/// 收到事件后该做什么
#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    /// 画休眠画面并请求休眠
    Sleep,
    /// 只画休眠画面（powerd 自己决定的休眠）
    DrawSleepScreen,
    /// 恢复阻止自动休眠并整屏重画
    Wake,
    Ignore,
}

impl State {
    pub fn on(self, ev: &Event, now: Instant) -> (State, Action) {
        let state = match self {
            State::Sleeping { since } if now.duration_since(since) > SLEEP_TIMEOUT => State::Awake,
            State::JustWoke { at } if now.duration_since(at) > WAKE_GRACE => State::Awake,
            s => s,
        };
        match (state, ev) {
            (State::Awake, Event::ButtonPressed) => (State::Sleeping { since: now }, Action::Sleep),
            (_, Event::ButtonPressed) => (state, Action::Ignore),
            (State::Awake | State::JustWoke { .. }, Event::SleepRequested) => {
                (State::Sleeping { since: now }, Action::Sleep)
            }
            (State::Sleeping { .. }, Event::SleepRequested) => (state, Action::Ignore),
            (State::Sleeping { .. }, Event::GoingToSleep) => (state, Action::Ignore),
            (_, Event::GoingToSleep) => (State::Sleeping { since: now }, Action::DrawSleepScreen),
            (_, Event::WokeUp) => (State::JustWoke { at: now }, Action::Wake),
            (_, Event::Other(_)) => (state, Action::Ignore),
        }
    }
}

/// 是否阻止自动休眠（同时决定 powerd 理不理会电源键）
pub fn prevent_sleep(on: bool) -> io::Result<()> {
    device::lipc_set_int(POWERD, "preventScreenSaver", on.into())
}

/// 让 powerd 进入休眠流程（等同按电源键）
pub fn request_sleep() -> io::Result<()> {
    prevent_sleep(false)?;
    device::lipc_set_int(POWERD, "powerButton", 1)
}

/// kdisplay 启动时系统可能还在休眠：插着电时 powerd 停在 screenSaver，不真的挂起，
/// Wi‑Fi 还连着，所以能部署、重启 kdisplay。这时触摸屏是锁着的（dmesg：`cyttsp5 … command=lock`），
/// 新进程画出了页面，人却怎么点都没反应（2026-12-13）。用 `wakeUp` 让 powerd 醒来，
/// 它会发 `outOfScreenSaver`，照常走唤醒流程。返回是否唤醒了
pub fn wake_if_asleep() -> io::Result<bool> {
    let state = device::lipc_get(POWERD, "state")?;
    if state.trim() == "active" {
        return Ok(false);
    }
    device::lipc_set_int(POWERD, "wakeUp", 1)?;
    Ok(true)
}

const POWERD: &str = "com.lab126.powerd";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lipc_wait_event_lines() {
        // 实测输出（lipc-wait-event -m）：事件名后跟参数
        assert_eq!(
            parse("com.lab126.powerd", "goingToScreenSaver 2"),
            Some(Event::GoingToSleep)
        );
        assert_eq!(
            parse("com.lab126.powerd", "outOfScreenSaver 1"),
            Some(Event::WokeUp)
        );
        assert_eq!(
            parse("com.lab126.hal", "powerButtonPressed"),
            Some(Event::ButtonPressed)
        );
        assert_eq!(
            parse("com.lab126.powerd", "readyToSuspend 7"),
            Some(Event::Other("readyToSuspend 7".into()))
        );
        assert_eq!(parse("com.lab126.hal", "somethingElse"), None);
        assert_eq!(parse("com.lab126.powerd", ""), None);
    }

    #[test]
    fn wake_press_does_not_put_it_back_to_sleep() {
        let t0 = Instant::now();
        let s = State::Awake;
        let (s, a) = s.on(&Event::ButtonPressed, t0);
        assert_eq!(a, Action::Sleep);
        let (s, a) = s.on(&Event::GoingToSleep, t0 + Duration::from_secs(1));
        assert_eq!(a, Action::Ignore, "休眠画面已经画过");
        // 唤醒：按键事件可能先到也可能后到，都要忽略
        let (s1, a) = s.on(&Event::ButtonPressed, t0 + Duration::from_secs(2));
        assert_eq!(a, Action::Ignore, "按键先于醒来事件到达");
        let (s1, a) = s1.on(&Event::WokeUp, t0 + Duration::from_secs(2));
        assert_eq!(a, Action::Wake);
        let (s2, a) = s.on(&Event::WokeUp, t0 + Duration::from_secs(2));
        assert_eq!(a, Action::Wake);
        let (_, a) = s2.on(&Event::ButtonPressed, t0 + Duration::from_secs(3));
        assert_eq!(a, Action::Ignore, "按键晚于醒来事件到达");
        // 醒来一会儿之后再按，就是新的休眠请求
        let (_, a) = s1.on(&Event::ButtonPressed, t0 + Duration::from_secs(10));
        assert_eq!(a, Action::Sleep);
    }

    #[test]
    fn sleep_request_only_when_awake() {
        let t0 = Instant::now();
        let (s, a) = State::Awake.on(&Event::SleepRequested, t0);
        assert_eq!(a, Action::Sleep);
        let (_, a) = s.on(&Event::SleepRequested, t0 + Duration::from_secs(1));
        assert_eq!(a, Action::Ignore, "已经在休眠流程里");
        let (s, _) = s.on(&Event::WokeUp, t0 + Duration::from_secs(60));
        let (_, a) = s.on(&Event::SleepRequested, t0 + Duration::from_secs(61));
        assert_eq!(a, Action::Sleep, "刚醒来也可以远程让它睡");
    }

    #[test]
    fn button_works_again_if_powerd_never_slept() {
        let t0 = Instant::now();
        let (s, _) = State::Awake.on(&Event::ButtonPressed, t0);
        let (_, a) = s.on(&Event::ButtonPressed, t0 + Duration::from_secs(5));
        assert_eq!(a, Action::Ignore);
        let (_, a) = s.on(
            &Event::ButtonPressed,
            t0 + SLEEP_TIMEOUT + Duration::from_secs(1),
        );
        assert_eq!(a, Action::Sleep);
    }
}
