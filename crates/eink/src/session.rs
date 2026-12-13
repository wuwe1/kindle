//! 运行前提检查。

use std::fs;
use std::io;

/// 确认 Amazon 原生界面（Java 进程 `cvm`）没有在运行。
///
/// 它在运行时会随时把屏幕画回去，也会响应同一批触摸和按键。停掉它：`stop lab126_gui`
/// （kdisplay.sh、run.sh 会做；恢复：`start lab126_gui`）。
pub fn ensure_native_ui_stopped() -> io::Result<()> {
    for entry in fs::read_dir("/proc")?.flatten() {
        if fs::read_to_string(entry.path().join("comm")).is_ok_and(|c| c.trim() == "cvm") {
            return Err(io::Error::other(format!(
                "Amazon 原生界面（cvm，pid {}）还在运行。先停掉它：stop lab126_gui",
                entry.file_name().to_string_lossy()
            )));
        }
    }
    Ok(())
}
