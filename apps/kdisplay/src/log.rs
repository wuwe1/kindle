//! 日志：带本地时间戳，写到 `<目录>/kdisplay.log`，超过 [`MAX`] 就把旧的改名为 `.1`（只留一份）。
//!
//! kdisplay.sh 也往同一个文件追加（O_APPEND，按行写，不会互相截断）。

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

const MAX: u64 = 1 << 20;

static LOG: Mutex<Option<(PathBuf, File)>> = Mutex::new(None);

pub fn init(path: PathBuf) -> std::io::Result<()> {
    let f = OpenOptions::new().create(true).append(true).open(&path)?;
    *LOG.lock().unwrap() = Some((path, f));
    Ok(())
}

pub fn write(msg: &str) {
    let line = format!("{} kdisplay: {msg}\n", crate::clock::stamp());
    let mut guard = LOG.lock().unwrap();
    let Some((path, f)) = guard.as_mut() else {
        eprint!("{line}");
        return;
    };
    if f.metadata().is_ok_and(|m| m.len() > MAX) {
        let _ = fs::rename(&*path, path.with_extension("log.1"));
        if let Ok(nf) = OpenOptions::new().create(true).append(true).open(&*path) {
            *f = nf;
        }
    }
    let _ = f.write_all(line.as_bytes());
}

/// 和 eprintln! 一样的用法，写进日志文件
macro_rules! log {
    ($($arg:tt)*) => { $crate::log::write(&format!($($arg)*)) };
}
