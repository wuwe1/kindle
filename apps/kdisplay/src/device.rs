//! 读写设备状态：Amazon 的系统服务（lipc）和 Linux 的 /sys。
//! 设备上有哪些属性，用 `kindle caps` 现查（`lipc-probe -a` 的原始输出）。

use std::fs;
use std::io;
use std::process::Command;

use kindle_api::{Light, LIGHT_MAX};

const POWERD: &str = "com.lab126.powerd";
const BATTERY: &str = "/sys/class/power_supply/max77796-battery";

pub fn lipc_get(service: &str, prop: &str) -> io::Result<String> {
    let out = Command::new("lipc-get-prop")
        .args([service, prop])
        .output()?;
    if !out.status.success() {
        return Err(io::Error::other(format!(
            "lipc-get-prop {service} {prop} 失败：{}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn lipc_get_int(service: &str, prop: &str) -> io::Result<i64> {
    let s = lipc_get(service, prop)?;
    s.parse()
        .map_err(|_| io::Error::other(format!("{service} {prop} 不是整数：{s:?}")))
}

pub fn lipc_set_int(service: &str, prop: &str, value: i64) -> io::Result<()> {
    let st = Command::new("lipc-set-prop")
        .args(["-i", service, prop, &value.to_string()])
        .status()?;
    if st.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "lipc-set-prop {service} {prop} {value} 失败：{st}"
        )))
    }
}

pub fn light() -> io::Result<Light> {
    Ok(Light {
        level: lipc_get_int(POWERD, "flIntensity")? as u8,
        warmth: lipc_get_int(POWERD, "currentAmberLevel")? as u8,
        auto: lipc_get_int(POWERD, "flAuto")? == 1,
    })
}

/// 设了亮度就关掉自动亮度，否则 powerd 会按环境光改回去。
pub fn set_light(level: Option<u8>, warmth: Option<u8>, auto: Option<bool>) -> io::Result<Light> {
    if level.is_some() && auto == Some(true) {
        return Err(io::Error::other("设了亮度就不能同时打开自动亮度"));
    }
    for v in [level, warmth].into_iter().flatten() {
        if v > LIGHT_MAX {
            return Err(io::Error::other(format!(
                "亮度和色温的范围是 0–{LIGHT_MAX}"
            )));
        }
    }
    if let Some(level) = level {
        lipc_set_int(POWERD, "flAuto", 0)?;
        lipc_set_int(POWERD, "flIntensity", level.into())?;
    }
    if let Some(auto) = auto {
        lipc_set_int(POWERD, "flAuto", auto.into())?;
    }
    if let Some(warmth) = warmth {
        lipc_set_int(POWERD, "currentAmberLevel", warmth.into())?;
    }
    light()
}

pub struct Power {
    pub battery: u8,
    pub charging: bool,
    /// °C
    pub temp: f32,
}

pub fn power() -> io::Result<Power> {
    let read = |name: &str| -> io::Result<String> {
        Ok(fs::read_to_string(format!("{BATTERY}/{name}"))?
            .trim()
            .to_owned())
    };
    let num = |name: &str| -> io::Result<i64> {
        let s = read(name)?;
        s.parse()
            .map_err(|_| io::Error::other(format!("{BATTERY}/{name} 不是整数：{s:?}")))
    };
    Ok(Power {
        battery: num("capacity")? as u8,
        charging: read("status")? == "Charging",
        // 单位 0.1 °C（实测 259，同时 powerd 的 battTemperature 是 77 °F）
        temp: num("temp")? as f32 / 10.0,
    })
}

pub struct Wifi {
    /// wifid 的 cmState，如 CONNECTED
    pub state: String,
    /// 如 `5/5`
    pub signal: String,
}

pub fn wifi() -> io::Result<Wifi> {
    let signal = lipc_get("com.lab126.wifid", "signalStrength")?;
    Ok(Wifi {
        state: lipc_get("com.lab126.wifid", "cmState")?,
        signal: signal.lines().next().unwrap_or("").to_owned(),
    })
}

/// 用户分区（/mnt/us）的剩余和总空间，字节
pub fn storage() -> io::Result<(u64, u64)> {
    // volumd 的单位是 KB（实测 userstoreTotalSpace 28611696，即 27.3 GB）
    let kb = |p| lipc_get_int("com.lab126.volumd", p).map(|v| v as u64 * 1024);
    Ok((kb("userstoreFreeSpace")?, kb("userstoreTotalSpace")?))
}

pub fn lux() -> io::Result<u32> {
    lipc_get_int(POWERD, "alsLux").map(|v| v as u32)
}

pub fn uptime() -> u64 {
    fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|s| s.split('.').next()?.parse().ok())
        .unwrap_or(0)
}

/// 所有 lipc 服务的属性（`lipc-probe -a -v`）。有个别服务读不出来时它返回 1，输出照样有用。
pub fn caps() -> io::Result<String> {
    let out = Command::new("lipc-probe").args(["-a", "-v"]).output()?;
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// 一行概况，写进心跳和唤醒日志
pub fn health() -> String {
    let field = |text: &str, key: &str| {
        text.lines()
            .find(|l| l.starts_with(key))
            .and_then(|l| l.split_whitespace().nth(1))
            .unwrap_or("?")
            .to_owned()
    };
    let mem = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let me = fs::read_to_string("/proc/self/status").unwrap_or_default();
    let power = power().map_or("电量 ?".into(), |p| {
        format!(
            "电量 {}% {}",
            p.battery,
            if p.charging { "充电中" } else { "未充电" }
        )
    });
    let wifi = wifi().map_or("?".into(), |w| format!("{} {}", w.state, w.signal));
    let light = light().map_or("?".into(), |l| {
        format!("{}{}", l.level, if l.auto { "（自动）" } else { "" })
    });
    format!(
        "{power} 前光 {light} 可用内存 {} kB RSS {} kB Wi‑Fi {wifi} 运行 {} 秒",
        field(&mem, "MemAvailable:"),
        field(&me, "VmRSS:"),
        uptime(),
    )
}
