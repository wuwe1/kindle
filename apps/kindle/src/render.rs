//! 排版：把各种输入转成 Kindle 的页面（1264×1680、4 位灰度 PNG，每页一张）。
//!
//! 统一转成 Typst 再由 typst 渲染：Markdown 和 HTML 经 pandoc 转 Typst（share/filters.lua 处理图片、
//! 表格、公式），PDF 和图片直接按页嵌入。要支持新的输入，就是把它转成这几种之一（网址见 web.rs）。
//! 外部命令（pandoc、typst、magick、qpdf、curl、trafilatura）和字体由 flake 打包进来（`nix profile add git+https://github.com/wuwe1/kindle#kindle`）。

use std::ffi::OsStr;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

const KINDLE_TYP: &str = include_str!("../share/kindle.typ");
const PANDOC_TYP: &str = include_str!("../share/pandoc.typ");
const FILTERS_LUA: &str = include_str!("../share/filters.lua");

/// 数学公式占位符的首尾，见 [`protect_inline_math`]。Unicode 私用区，正文里不会出现
const MATH_OPEN: char = '\u{E000}';
const MATH_CLOSE: char = '\u{E001}';

pub enum Layout {
    /// 文档：正文有页边距；PDF 和图片整页铺满。页高留出 Kindle 阅读页的 header
    Document,
    /// 壁纸：只接受图片，必须正好一页
    Wallpaper,
}

pub struct Rendered {
    pub title: String,
    /// 文件的绝对路径、网址，或 `stdin`
    pub source: String,
    pub pages: Vec<PathBuf>,
    /// 目录（标题和所在页）
    pub outline: Vec<kindle_api::Heading>,
    /// 横屏那套页面（文档才有，壁纸没有）
    pub land: Option<Pages>,
    /// 页面文件在这个临时目录里，Rendered 释放时一起删掉
    _work: WorkDir,
}

pub struct Pages {
    pub files: Vec<PathBuf>,
    pub outline: Vec<kindle_api::Heading>,
}

impl Rendered {
    /// 竖屏页面在顶层、横屏的在 `land/` 下（kdisplay 按文件名排序作为各页）
    fn sets(&self) -> Vec<(Option<&str>, &[PathBuf])> {
        let mut sets = vec![(None, self.pages.as_slice())];
        if let Some(land) = &self.land {
            sets.push((Some(kindle_api::LAND_DIR), land.files.as_slice()));
        }
        sets
    }

    pub fn tar(&self) -> Result<Vec<u8>, String> {
        let mut tar = tar::Builder::new(Vec::new());
        for (dir, files) in self.sets() {
            for p in files {
                let file = Path::new(p.file_name().expect("页面文件有名字"));
                let name = dir.map_or(file.to_path_buf(), |d| Path::new(d).join(file));
                tar.append_path_with_name(p, name)
                    .map_err(|e| format!("打包 {}：{e}", p.display()))?;
            }
        }
        tar.into_inner().map_err(|e| format!("打包：{e}"))
    }

    pub fn copy_to(&self, dir: &Path) -> Result<(), String> {
        for (sub, files) in self.sets() {
            let dir = sub.map_or(dir.to_path_buf(), |s| dir.join(s));
            fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            for p in files {
                let to = dir.join(p.file_name().expect("页面文件有名字"));
                fs::copy(p, &to).map_err(|e| format!("{}: {e}", to.display()))?;
            }
        }
        Ok(())
    }

    pub fn single_page(&self) -> Result<Vec<u8>, String> {
        match self.pages.as_slice() {
            [p] => fs::read(p).map_err(|e| e.to_string()),
            pages => Err(format!("渲染出了 {} 页，应为 1 页", pages.len())),
        }
    }
}

pub(crate) enum Kind {
    Markdown,
    Html,
    Typst,
    Pdf,
    Image,
}

pub fn render(source: &str, title: Option<String>, layout: Layout) -> Result<Rendered, String> {
    let work = WorkDir::new()?;
    let (src, kind, default_title, source_desc) = if crate::web::is_url(source) {
        let f = crate::web::fetch(source, &work.path)?;
        let title = f.title.unwrap_or_else(|| {
            f.path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default()
        });
        (f.path, f.kind, title, source.to_owned())
    } else if source == "-" {
        let mut text = String::new();
        std::io::stdin()
            .read_to_string(&mut text)
            .map_err(|e| format!("读 stdin：{e}"))?;
        let src = work.path.join("stdin.md");
        write(&src, &text)?;
        let title = first_heading(&text).unwrap_or_else(|| "未命名".into());
        (src, Kind::Markdown, title, "stdin".to_owned())
    } else {
        let src = fs::canonicalize(source).map_err(|e| format!("{source}: {e}"))?;
        let ext = src
            .extension()
            .and_then(OsStr::to_str)
            .unwrap_or("")
            .to_lowercase();
        let kind = match ext.as_str() {
            "md" | "markdown" => Kind::Markdown,
            "html" | "htm" => Kind::Html,
            "typ" => Kind::Typst,
            "pdf" => Kind::Pdf,
            "png" | "jpg" | "jpeg" | "gif" | "svg" | "webp" => Kind::Image,
            _ => {
                return Err(format!(
                    "不支持 .{ext}（支持 md、html、typ、pdf、png、jpg、gif、svg、webp）"
                ))
            }
        };
        let stem = src
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let title = match kind {
            Kind::Markdown => fs::read_to_string(&src)
                .ok()
                .and_then(|t| first_heading(&t))
                .unwrap_or(stem),
            _ => stem,
        };
        let desc = src.display().to_string();
        (src, kind, title, desc)
    };
    if matches!(layout, Layout::Wallpaper) && !matches!(kind, Kind::Image) {
        return Err("壁纸只接受图片（png、jpg、gif、svg、webp）".into());
    }
    let title = title.unwrap_or(default_title);

    for (name, text) in [
        ("kindle.typ", KINDLE_TYP),
        ("pandoc.typ", PANDOC_TYP),
        ("filters.lua", FILTERS_LUA),
    ] {
        write(&work.path.join(name), text)?;
    }
    let srcdir = src.parent().expect("绝对路径有上级目录").to_path_buf();
    // 正文：竖屏横屏通常是同一份，只是页面尺寸不同；PDF 的横屏另有一份（按宽度放大，一页切成几屏）
    let (body, land_body, bare) = match kind {
        Kind::Markdown => {
            let text = fs::read_to_string(&src).map_err(|e| format!("{}: {e}", src.display()))?;
            let (text, maths) = protect_inline_math(&text);
            let md = work.path.join("content.md");
            write(&md, &text)?;
            write(
                &work.path.join("math.json"),
                &serde_json::to_string(&maths).expect("字符串数组"),
            )?;
            pandoc(&work, &md, "gfm", &srcdir)?;
            (include(&work.path.join("content.typ")), None, false)
        }
        Kind::Html => {
            write(&work.path.join("math.json"), "[]")?;
            pandoc(&work, &src, "html", &srcdir)?;
            (include(&work.path.join("content.typ")), None, false)
        }
        Kind::Typst => (include(&src), None, false),
        Kind::Pdf => {
            let n = pdf_pages(&src)?;
            let path = typst_str(&src);
            let portrait = format!(
                "#for i in range(1, {}) {{\n  if i > 1 {{ pagebreak() }}\n  \
                 align(center + horizon, image({path}, page: i, width: 100%, height: 100%, fit: \"contain\"))\n}}",
                n + 1
            );
            (portrait, Some(pdf_land_body(n, &path)), true)
        }
        Kind::Image => (
            format!(
                "#align(center + horizon, image({}, width: 100%, height: 100%, fit: \"contain\"))",
                typst_str(&src)
            ),
            None,
            true,
        ),
    };
    // 正文是英文还是中文，决定字体顺序和标点（见 share/kindle.typ）。PDF 和图片用不到
    let lang = match kind {
        Kind::Markdown | Kind::Html | Kind::Typst => detect_lang(&String::from_utf8_lossy(
            &fs::read(&src).unwrap_or_default(),
        )),
        Kind::Pdf | Kind::Image => "zh",
    };
    if std::env::var_os("TYPST_FONT_PATHS").is_none() {
        return Err(
            "缺少 TYPST_FONT_PATHS（字体目录）。用 flake 装的 kindle（nix profile add / nix run）会自动设置"
                .into(),
        );
    }
    let job = Compile {
        work: &work,
        kind: &kind,
        src: &src,
        bare,
        lang,
    };
    let portrait_h = match layout {
        Layout::Document => kindle_api::PAGE_H,
        Layout::Wallpaper => kindle_api::SCREEN_H,
    };
    let portrait = job.run("main", &body, kindle_api::SCREEN_W, portrait_h)?;
    let land = match layout {
        Layout::Wallpaper => None,
        Layout::Document => Some(job.run(
            "land",
            land_body.as_deref().unwrap_or(&body),
            kindle_api::LAND_W,
            kindle_api::LAND_PAGE_H,
        )?),
    };
    Ok(Rendered {
        title,
        source: source_desc,
        pages: portrait.files,
        outline: portrait.outline,
        land,
        _work: work,
    })
}

/// 横屏的 PDF：每页按屏幕宽度放大，高出一屏就切成几屏，相邻两屏有重叠（最后一屏贴着页底）。
/// 每页的第一屏记下它是 PDF 的第几页（`<kindle-pdf-page>`），用来换算书签的页码
fn pdf_land_body(n: usize, path: &str) -> String {
    format!(
        r#"#for i in range(1, {end}) {{
  context {{
    let img = image({path}, page: i, width: page-width)
    let h = measure(img).height
    // 只高出 2% 以内的不再切一屏（多出来的通常是页边空白）
    let n = calc.max(1, calc.ceil(h / page-height - 0.02))
    let step = if n > 1 {{ (h - page-height) / (n - 1) }} else {{ 0pt }}
    for k in range(n) {{
      if not (i == 1 and k == 0) {{ pagebreak() }}
      if k == 0 {{ [#metadata(i - 1) <kindle-pdf-page>] }}
      block(width: page-width, height: page-height, clip: true, place(top, dy: -step * k, img))
    }}
  }}
}}"#,
        end = n + 1
    )
}

/// 一份正文按某种页面尺寸排版
struct Compile<'a> {
    work: &'a WorkDir,
    kind: &'a Kind,
    src: &'a Path,
    bare: bool,
    lang: &'a str,
}

impl Compile<'_> {
    /// 写 `<name>.typ`，渲染到 `<name>/`，转 4 位灰度，读出目录
    fn run(&self, name: &str, body: &str, width: u32, height: u32) -> Result<Pages, String> {
        let main = self.work.path.join(format!("{name}.typ"));
        write(
            &main,
            &format!(
                "#import {}: kindle, page-width, page-height\n#show: kindle.with(bare: {})\n{body}\n",
                typst_str(&self.work.path.join("kindle.typ")),
                self.bare
            ),
        )?;
        let pages_dir = self.work.path.join(name);
        fs::create_dir_all(&pages_dir).map_err(|e| e.to_string())?;
        // compile 和读目录的 eval 必须用同样的输入，否则分页不同、页码对不上
        let inputs = [
            format!("lang={}", self.lang),
            format!("page-width={width}"),
            format!("page-height={height}"),
        ];
        let typst = |sub: &str| {
            let mut cmd = Command::new("typst");
            cmd.args([sub, "--root", "/", "--ignore-system-fonts"]);
            for i in &inputs {
                cmd.arg("--input").arg(i);
            }
            cmd
        };
        let eval = |expr: &str| -> Result<Vec<u8>, String> {
            let out = typst("eval")
                .arg(expr)
                .arg("--in")
                .arg(&main)
                .output()
                .map_err(|e| not_found("typst", e))?;
            if out.status.success() {
                Ok(out.stdout)
            } else {
                Err(String::from_utf8_lossy(&out.stderr).trim().to_owned())
            }
        };
        run(typst("compile")
            .args(["--ppi", "300"])
            .arg(&main)
            .arg(pages_dir.join("p{0p}.png")))?;
        // 目录读不出来不影响推送，只是没有目录
        let outline = match self.kind {
            Kind::Image => Ok(Vec::new()),
            Kind::Pdf => pdf_outline(self.src).and_then(|o| {
                if name != "land" {
                    return Ok(o);
                }
                // 横屏一页 PDF 切成几屏：书签的页码换成那一页的第一屏
                let firsts: Vec<usize> = serde_json::from_slice(&eval(
                    "query(<kindle-pdf-page>).map(m => m.location().page() - 1)",
                )?)
                .map_err(|e| e.to_string())?;
                Ok(o.into_iter()
                    .map(|h| kindle_api::Heading {
                        page: firsts.get(h.page).copied().unwrap_or(h.page),
                        ..h
                    })
                    .collect())
            }),
            _ => eval("query(<kindle-outline>).first().value")
                .and_then(|json| parse_typst_outline(&json)),
        }
        .unwrap_or_else(|e| {
            eprintln!("警告：读不出目录，没有目录：{e}");
            Vec::new()
        });
        let mut files: Vec<PathBuf> = fs::read_dir(&pages_dir)
            .map_err(|e| e.to_string())?
            .flatten()
            .map(|e| e.path())
            .collect();
        files.sort();
        // 墨水屏只有 16 级灰，typst 输出的是 RGBA。转成 4 位灰度后体积约小一个数量级
        // （实测一篇 188 页的论文原本超过 kdisplay 64 MB 的上传上限）
        run(Command::new("magick")
            .args([
                "mogrify",
                "-colorspace",
                "Gray",
                "-depth",
                "4",
                "-define",
                "png:color-type=0",
                "-define",
                "png:bit-depth=4",
            ])
            .args(&files))?;
        Ok(Pages { files, outline })
    }
}

fn pandoc(work: &WorkDir, input: &Path, from: &str, srcdir: &Path) -> Result<(), String> {
    let meta = |k: &str, v: &Path| format!("{k}={}", v.display());
    run(Command::new("pandoc")
        .args(["-f", from, "-t", "typst", "--template"])
        .arg(work.path.join("pandoc.typ"))
        .arg("--lua-filter")
        .arg(work.path.join("filters.lua"))
        .args(["-M", &meta("srcdir", srcdir)])
        .args(["-M", &meta("workdir", &work.path)])
        .args(["-M", &meta("mathfile", &work.path.join("math.json"))])
        .arg("-o")
        .arg(work.path.join("content.typ"))
        .arg(input))
}

fn pdf_pages(pdf: &Path) -> Result<usize, String> {
    let out = Command::new("qpdf")
        .arg("--show-npages")
        .arg(pdf)
        .output()
        .map_err(|e| not_found("qpdf", e))?;
    let s = String::from_utf8_lossy(&out.stdout);
    s.trim().parse().map_err(|_| {
        format!(
            "读不出 {} 的页数：{}",
            pdf.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        )
    })
}

fn parse_typst_outline(json: &[u8]) -> Result<Vec<kindle_api::Heading>, String> {
    let raw: Vec<kindle_api::Heading> = serde_json::from_slice(json).map_err(|e| e.to_string())?;
    Ok(raw
        .into_iter()
        .filter_map(|h| {
            // 公式在纯文本里被丢掉，会留下多余空格
            let title = h.title.split_whitespace().collect::<Vec<_>>().join(" ");
            (!title.is_empty()).then_some(kindle_api::Heading { title, ..h })
        })
        .collect())
}

/// PDF 的书签（大纲）。指向命名目标、qpdf 算不出页码的书签跳过
fn pdf_outline(pdf: &Path) -> Result<Vec<kindle_api::Heading>, String> {
    let out = Command::new("qpdf")
        .args(["--json=2", "--json-key=outlines"])
        .arg(pdf)
        .output()
        .map_err(|e| not_found("qpdf", e))?;
    parse_pdf_outline(&out.stdout)
}

fn parse_pdf_outline(json: &[u8]) -> Result<Vec<kindle_api::Heading>, String> {
    use serde_json::Value;
    fn walk(items: &[Value], level: u8, out: &mut Vec<kindle_api::Heading>) {
        for it in items {
            let title = it["title"].as_str().unwrap_or_default();
            let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
            if let (Some(p), false) = (it["destpageposfrom1"].as_u64(), title.is_empty()) {
                out.push(kindle_api::Heading {
                    level,
                    title,
                    page: (p as usize).saturating_sub(1),
                });
            }
            if let Some(kids) = it["kids"].as_array() {
                walk(kids, level.saturating_add(1), out);
            }
        }
    }
    let doc: Value = serde_json::from_slice(json).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    if let Some(items) = doc["outlines"].as_array() {
        walk(items, 1, &mut out);
    }
    Ok(out)
}

fn run(cmd: &mut Command) -> Result<(), String> {
    let name = cmd.get_program().to_string_lossy().into_owned();
    let st = cmd.status().map_err(|e| not_found(&name, e))?;
    if st.success() {
        Ok(())
    } else {
        Err(format!("{name} 失败（{st}），原因见上面的输出"))
    }
}

fn not_found(name: &str, e: std::io::Error) -> String {
    format!("运行 {name} 失败：{e}。用 flake 装的 kindle（nix profile add / nix run）会自动带上")
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

fn include(path: &Path) -> String {
    format!("#include {}", typst_str(path))
}

/// Typst 字符串字面量
fn typst_str(path: &Path) -> String {
    let s = path.to_string_lossy();
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// 正文主要是中文还是英文：汉字数不到拉丁字母数的 1/20 就算英文。
/// 一个汉字的信息量约等于一个英文单词（约 5 个字母），这个阈值让夹着大量英文术语、
/// 代码的中文文档仍算中文，而只引用了几个中文词的英文文档算英文。
fn detect_lang(text: &str) -> &'static str {
    let (mut cjk, mut latin) = (0usize, 0usize);
    for c in text.chars() {
        if c.is_ascii_alphabetic() {
            latin += 1;
        } else if matches!(c, '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}')
        {
            cjk += 1;
        }
    }
    if cjk * 20 < latin {
        "en"
    } else {
        "zh"
    }
}

fn first_heading(md: &str) -> Option<String> {
    md.lines()
        .find_map(|l| l.strip_prefix("# "))
        .map(|t| t.trim().to_owned())
        .filter(|t| !t.is_empty())
}

/// 把 GitHub 写法的行内公式 $`…`$ 换成占位符，公式原文另存，由 filters.lua 换回 Math。
///
/// 原因：pandoc 不认结尾 `` `$ `` 紧跟数字的写法（如 `$`\sim`$95k`），会把后面一大段正文
/// 一直到下一个 `$` 当成一个公式（实测：论文里有这样的写法，GitHub 上显示正常）。
/// 代码块里的不动。
fn protect_inline_math(md: &str) -> (String, Vec<String>) {
    let mut out = String::with_capacity(md.len());
    let mut maths = Vec::new();
    let mut fence: Option<&str> = None;
    for line in md.split_inclusive('\n') {
        let t = line.trim_start();
        let marker = ["```", "~~~"].into_iter().find(|m| t.starts_with(m));
        match (fence, marker) {
            (None, Some(m)) => fence = Some(m),
            (Some(f), Some(m)) if f == m => fence = None,
            _ => {}
        }
        if fence.is_some() || marker.is_some() {
            out.push_str(line);
            continue;
        }
        let mut rest = line;
        while let Some(start) = rest.find("$`") {
            let Some(len) = rest[start + 2..].find("`$") else {
                break;
            };
            let tex = &rest[start + 2..start + 2 + len];
            out.push_str(&rest[..start]);
            if tex.is_empty() {
                out.push_str("$``$");
            } else {
                out.push(MATH_OPEN);
                out.push_str(&maths.len().to_string());
                out.push(MATH_CLOSE);
                maths.push(tex.to_owned());
            }
            rest = &rest[start + 2 + len + 2..];
        }
        out.push_str(rest);
    }
    (out, maths)
}

/// 临时目录，用完删掉
struct WorkDir {
    path: PathBuf,
}

impl WorkDir {
    fn new() -> Result<Self, String> {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        let path = std::env::temp_dir().join(format!("kindle-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(Self { path })
    }
}

impl Drop for WorkDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protects_inline_math_followed_by_digits() {
        let (out, maths) = protect_inline_math("for $`\\sim`$95k steps, lr 5$`e`$-4.\n");
        assert_eq!(maths, ["\\sim", "e"]);
        assert_eq!(
            out,
            "for \u{E000}0\u{E001}95k steps, lr 5\u{E000}1\u{E001}-4.\n"
        );
    }

    #[test]
    fn leaves_code_blocks_and_display_math_alone() {
        let md = "```python\nx = \"$`a`$\"\n```\n```math\n\\sum_i x_i\n```\n$`b`$\n";
        let (out, maths) = protect_inline_math(md);
        assert_eq!(maths, ["b"]);
        assert!(out.contains("x = \"$`a`$\""));
        assert!(out.contains("\\sum_i x_i"));
    }

    #[test]
    fn unclosed_math_is_left_as_is() {
        let (out, maths) = protect_inline_math("price $`5 and more\n");
        assert!(maths.is_empty());
        assert_eq!(out, "price $`5 and more\n");
    }

    #[test]
    fn title_from_first_h1() {
        assert_eq!(
            first_heading("intro\n# 标题\n# 第二个"),
            Some("标题".into())
        );
        assert_eq!(first_heading("## 二级\n"), None);
    }

    #[test]
    fn language_by_share_of_han_characters() {
        assert_eq!(detect_lang("I don't know how to build GPT-4."), "en");
        assert_eq!(
            detect_lang("这是一篇中文文档，用 Rust 和 Typst 写的。"),
            "zh"
        );
        // 英文论文里引用了一个中文词，仍是英文
        assert_eq!(
            detect_lang(&("The quick brown fox jumps over the lazy dog. ".repeat(20) + "中文")),
            "en"
        );
        // 中文文档里夹着大段代码，仍是中文
        assert_eq!(
            detect_lang(
                &("说明这段代码的用途。".repeat(10) + &"fn main() { println!(); }".repeat(20))
            ),
            "zh"
        );
        // 没有文字（如空文档）按中文，和原来一样
        assert_eq!(detect_lang(""), "zh");
    }

    #[test]
    fn outlines_from_typst_and_pdf() {
        let typ = br#"[{"level":1,"title":"Title  with bold","page":0},{"level":2,"title":"2. Method ","page":1},{"level":2,"title":" ","page":2}]"#;
        let got = parse_typst_outline(typ).unwrap();
        assert_eq!(got.len(), 2, "空标题跳过");
        assert_eq!(
            (got[0].title.as_str(), got[1].title.as_str(), got[1].page),
            ("Title with bold", "2. Method", 1)
        );

        // qpdf --json=2 --json-key=outlines 的实际输出（节选）
        let pdf = br#"{"version":2,"outlines":[{"destpageposfrom1":1,"title":"Title","kids":[
            {"destpageposfrom1":2,"title":"2. Method","kids":[{"destpageposfrom1":3,"title":"2.1 Sub","kids":[]}]},
            {"destpageposfrom1":null,"title":"Named dest","kids":[]}]}]}"#;
        let got = parse_pdf_outline(pdf).unwrap();
        let flat: Vec<(u8, &str, usize)> = got
            .iter()
            .map(|h| (h.level, h.title.as_str(), h.page))
            .collect();
        assert_eq!(
            flat,
            [(1, "Title", 0), (2, "2. Method", 1), (3, "2.1 Sub", 2)]
        );
        assert!(parse_pdf_outline(br#"{"version":2}"#).unwrap().is_empty());
    }

    #[test]
    fn typst_string_escapes() {
        assert_eq!(typst_str(Path::new("/a/\"b\"\\c")), r#""/a/\"b\"\\c""#);
    }
}
