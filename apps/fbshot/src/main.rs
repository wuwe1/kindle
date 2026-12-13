//! 把屏幕当前内容（framebuffer 可见区）编码成 8 位灰度 PNG 写到 stdout。
//! 只读，不刷新屏幕，不需要暂停 framework。
//! 用法：fbshot > shot.png（Mac 上用 scripts/shot.sh）

use std::io::{self, IsTerminal, Write};
use std::process::ExitCode;

use eink::Framebuffer;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("fbshot: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> io::Result<()> {
    let stdout = io::stdout();
    if stdout.is_terminal() {
        return Err(io::Error::other(
            "stdout 是终端；请重定向到文件：fbshot > shot.png",
        ));
    }
    let fb = Framebuffer::open("/dev/fb0")?;
    let png = eink::image::encode_screen_png(&fb)?;
    let mut out = stdout.lock();
    out.write_all(&png)?;
    out.flush()
}
