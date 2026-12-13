//! `kindle`：把内容推到 Kindle 上看，并管理它。
//! Kindle 端是 apps/kdisplay；两边的约定（包括转发给 Kindle 的那些子命令）定义在 crates/kindle-api。

mod client;
mod render;
mod web;

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use clap::{Args, Parser, Subcommand};
use kindle_api::{DocMeta, PageKey, Remote, Request, Response, Status, View};

#[derive(Parser)]
#[command(
    name = "kindle",
    version,
    about = "把内容推到 Kindle 上看，并管理它",
    after_help = "\
配置：~/.config/kindle/env 里写 KINDLE_HOST=… 和 KINDLE_TOKEN=…（KINDLE_PORT 默认 8266），同名环境变量优先。
Kindle 睡着时连不上，按电源键唤醒后再试。"
)]
struct Cli {
    /// 输出原始 JSON（给脚本和 agent 用）
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// 排版并推送到 Kindle，默认立刻显示
    Push(PushArgs),
    /// 只在本机排版到目录，不推送（检查排版用）
    Preview {
        #[command(flatten)]
        src: Source,
        /// 输出目录，每页一张 PNG
        out: PathBuf,
    },
    /// 设置休眠画面（图片缩放到整屏）；--clear 恢复为“休眠中”
    Wallpaper {
        /// 图片：png、jpg、gif、svg、webp
        #[arg(required_unless_present = "clear")]
        image: Option<PathBuf>,
        #[arg(long, conflicts_with = "image")]
        clear: bool,
    },
    /// 截取 Kindle 当前屏幕，存成 PNG
    Screen {
        /// 输出文件
        out: PathBuf,
    },
    #[command(flatten)]
    Remote(Remote),
}

#[derive(Args)]
struct Source {
    /// 文件：Markdown、Typst、HTML、PDF、图片（png、jpg、gif、svg、webp）；`-` 从 stdin 读 Markdown；
    /// 网址：网页（提取正文）、PDF、图片，arXiv 摘要页自动换成论文 PDF
    source: String,
    /// 标题（首页列表和阅读页 header）。默认取网页标题或 Markdown 的第一个一级标题，没有就用文件名
    #[arg(long)]
    title: Option<String>,
}

#[derive(Args)]
struct PushArgs {
    #[command(flatten)]
    src: Source,
    /// 同 key 的新推送替换旧的，如每天的天气用 --key weather 只留一份。推网址时默认就是网址
    #[arg(long)]
    key: Option<String>,
    /// 只保存，不打断 Kindle 当前画面
    #[arg(long)]
    quiet: bool,
    /// 推送者，显示在推送记录里。默认是当前目录名（项目名）
    #[arg(long)]
    from: Option<String>,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("kindle: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<(), String> {
    let json = cli.json;
    match cli.cmd {
        Cmd::Push(a) => {
            let doc = render::render(&a.src.source, a.src.title, render::Layout::Document)?;
            let meta = DocMeta {
                title: doc.title.clone(),
                source: Some(doc.source.clone()),
                from: a.from.or_else(current_dir_name),
                key: a
                    .key
                    .or_else(|| web::is_url(&a.src.source).then(|| a.src.source.clone())),
                outline: doc.outline.clone(),
                outline_land: doc
                    .land
                    .as_ref()
                    .map(|l| l.outline.clone())
                    .unwrap_or_default(),
            };
            let tar = doc.tar()?;
            let resp = client::call(
                Request::Push {
                    meta,
                    show: !a.quiet,
                },
                &tar,
            )?
            .0;
            print(json, &resp, || match &resp {
                Response::Pushed { id, replaced } if replaced.is_empty() => {
                    format!("已推送 {id}：{}（{} 页）", doc.title, doc.pages.len())
                }
                Response::Pushed { id, replaced } => format!(
                    "已推送 {id}：{}（{} 页），替换了 {}",
                    doc.title,
                    doc.pages.len(),
                    replaced.join(" ")
                ),
                other => format!("{other:?}"),
            });
        }
        Cmd::Preview { src, out } => {
            let doc = render::render(&src.source, src.title, render::Layout::Document)?;
            doc.copy_to(&out)?;
            println!("已渲染 {} 页到 {}", doc.pages.len(), out.display());
            if let Some(land) = &doc.land {
                println!(
                    "横屏 {} 页在 {}",
                    land.files.len(),
                    out.join(kindle_api::LAND_DIR).display()
                );
            }
            if !doc.outline.is_empty() {
                println!("目录 {} 项：", doc.outline.len());
                for h in &doc.outline {
                    let indent = "  ".repeat(usize::from(h.level.saturating_sub(1)));
                    println!("  {indent}{}  p{}", h.title, h.page + 1);
                }
            }
        }
        Cmd::Wallpaper { image, clear } => {
            let png = match (image, clear) {
                (_, true) => Vec::new(),
                (Some(image), false) => {
                    let doc =
                        render::render(&image.to_string_lossy(), None, render::Layout::Wallpaper)?;
                    doc.single_page()?
                }
                (None, false) => unreachable!("clap 要求 image 或 --clear"),
            };
            let resp = client::call(Request::Wallpaper, &png)?.0;
            print(json, &resp, || {
                if clear {
                    "已删除壁纸，休眠画面恢复为“休眠中”".into()
                } else {
                    "已设置壁纸，下次休眠时显示".into()
                }
            });
        }
        Cmd::Screen { out } => {
            let (_, png) = client::call(Request::Screen, b"")?;
            std::fs::write(&out, png).map_err(|e| format!("{}: {e}", out.display()))?;
            println!("{}", out.display());
        }
        Cmd::Remote(remote) => {
            let resp = client::call(Request::Remote(remote.clone()), b"")?.0;
            print(json, &resp, || describe(&remote, &resp));
        }
    }
    Ok(())
}

fn print(json: bool, resp: &Response, human: impl FnOnce() -> String) {
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(resp).expect("响应能序列化")
        );
    } else {
        let s = human();
        if !s.is_empty() {
            println!("{s}");
        }
    }
}

fn describe(remote: &Remote, resp: &Response) -> String {
    match (remote, resp) {
        (_, Response::Status(s)) => status_text(s),
        (_, Response::Docs(docs)) if docs.is_empty() => "还没有推送".into(),
        (_, Response::Docs(docs)) => {
            let now = now_secs();
            docs.iter()
                .map(|d| {
                    let mut line =
                        format!("{}  {:<8}  {:>3} 页  ", d.id, ago(now - d.time), d.pages);
                    if d.read > 1 {
                        line += &format!("读到 {:<3} ", d.read);
                    } else {
                        line += "         ";
                    }
                    line += &d.meta.title;
                    if let Some(from) = &d.meta.from {
                        line += &format!("  〔{from}〕");
                    }
                    if let Some(key) = &d.meta.key {
                        line += &format!("  key={key}");
                    }
                    line
                })
                .collect::<Vec<_>>()
                .join("\n")
        }
        (_, Response::Light(l)) => format!(
            "前光：亮度 {}，色温 {}，自动亮度{}",
            l.level,
            l.warmth,
            if l.auto { "开" } else { "关" }
        ),
        (_, Response::Text(t)) => t.trim_end().to_owned(),
        (_, Response::Keys { next }) => {
            let name = |k| match k {
                PageKey::Top => "上键",
                PageKey::Bottom => "下键",
            };
            format!(
                "翻页键：{}是下一页，{}是上一页",
                name(*next),
                name(next.other())
            )
        }
        (Remote::Open { id }, _) => format!("已在 Kindle 上打开 {id}"),
        (Remote::Rm { id }, _) => format!("已删除 {id}"),
        (Remote::Home, _) => "已回首页".into(),
        (Remote::Sleep, _) => "Kindle 正在进入休眠，按电源键唤醒".into(),
        (_, other) => format!("{other:?}"),
    }
}

fn status_text(s: &Status) -> String {
    let view = match &s.view {
        View::Home => "首页".to_owned(),
        View::Doc {
            title,
            page,
            pages,
            landscape,
            ..
        } => format!(
            "{title}，第 {page}/{pages} 页{}",
            if *landscape { "（横屏）" } else { "" }
        ),
    };
    let gb = |b: u64| b as f64 / (1u64 << 30) as f64;
    [
        format!("画面      {view}"),
        format!(
            "电量      {}%（{}，{:.1} °C）",
            s.battery,
            if s.charging { "充电中" } else { "未充电" },
            s.battery_temp
        ),
        format!("Wi‑Fi     {} {}", s.wifi, s.signal),
        format!(
            "前光      亮度 {}，色温 {}，自动亮度{}；环境光 {} lux",
            s.light.level,
            s.light.warmth,
            if s.light.auto { "开" } else { "关" },
            s.lux
        ),
        format!(
            "空间      剩 {:.1} GB / 共 {:.1} GB",
            gb(s.free_bytes),
            gb(s.total_bytes)
        ),
        format!(
            "自动休眠  {} 分钟后（没有操作时）",
            s.idle_sleep_in.div_ceil(60)
        ),
        format!(
            "kdisplay  {}，开机 {}",
            s.version,
            ago(s.uptime as i64).trim_end_matches('前')
        ),
    ]
    .join("\n")
}

fn ago(secs: i64) -> String {
    match secs {
        ..60 => "刚刚".into(),
        60..3600 => format!("{} 分钟前", secs / 60),
        3600..86400 => format!("{} 小时前", secs / 3600),
        _ => format!("{} 天前", secs / 86400),
    }
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn current_dir_name() -> Option<String> {
    std::env::current_dir()
        .ok()?
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn remote_commands_parse_from_command_line() {
        let cli = Cli::try_parse_from(["kindle", "light", "0", "--warmth", "10"]).unwrap();
        assert!(matches!(
            cli.cmd,
            Cmd::Remote(Remote::Light {
                level: Some(0),
                warmth: Some(10),
                auto: None
            })
        ));
        let cli = Cli::try_parse_from(["kindle", "light", "--auto", "on"]).unwrap();
        assert!(matches!(
            cli.cmd,
            Cmd::Remote(Remote::Light {
                auto: Some(true),
                ..
            })
        ));
        assert!(
            Cli::try_parse_from(["kindle", "light", "25"]).is_err(),
            "超出 0–24"
        );
        let cli = Cli::try_parse_from(["kindle", "rm", "1765000000"]).unwrap();
        assert!(matches!(cli.cmd, Cmd::Remote(Remote::Rm { .. })));
    }
}
