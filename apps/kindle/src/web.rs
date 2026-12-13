//! 网址：下载，按内容类型交给排版。网页先用 trafilatura 提取正文（去掉导航、评论等），转成 Markdown；
//! PDF 和图片原样交给对应的流程。
//!
//! 下载用 curl 而不是 trafilatura 自带的下载：本机网络走代理的 fake-IP（域名解析到 198.18.x.x），
//! trafilatura 会把它当内网地址拒绝（2026-12-13 实测）。

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::render::Kind;

/// 不带个人信息的浏览器式 UA：有些网站拒绝不像浏览器的请求
const USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Safari/605.1.15";

pub fn is_url(s: &str) -> bool {
    s.starts_with("http://") || s.starts_with("https://")
}

/// 下载好、可以交给排版的内容
pub struct Fetched {
    pub path: PathBuf,
    pub kind: Kind,
    /// 网页的标题（PDF、图片没有，用文件名）
    pub title: Option<String>,
}

/// 下载 `url` 到 `dir`，网页转成 Markdown。
pub fn fetch(url: &str, dir: &Path) -> Result<Fetched, String> {
    let url = arxiv_pdf(url).unwrap_or_else(|| url.to_owned());
    let raw = dir.join("download");
    let out = Command::new("curl")
        .args(["-fsSL", "--max-time", "180", "-A", USER_AGENT, "-o"])
        .arg(&raw)
        .args(["-w", "%{content_type}\n%{url_effective}"])
        .arg(&url)
        .output()
        .map_err(|e| format!("运行 curl：{e}"))?;
    if !out.status.success() {
        return Err(format!(
            "下载 {url} 失败：{}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let info = String::from_utf8_lossy(&out.stdout);
    let mut lines = info.lines();
    let content_type = lines.next().unwrap_or("").to_owned();
    let final_url = lines.next().unwrap_or(&url).to_owned();
    let (kind, ext) = kind_of(&content_type, &final_url)?;
    match kind {
        Kind::Html => {
            let html = std::fs::read(&raw).map_err(|e| e.to_string())?;
            let (title, md) = article(&extract(&html)?, &final_url);
            let path = dir.join("article.md");
            std::fs::write(&path, md).map_err(|e| format!("{}: {e}", path.display()))?;
            Ok(Fetched {
                path,
                kind: Kind::Markdown,
                title,
            })
        }
        kind => {
            let name = final_url
                .rsplit('/')
                .find(|s| !s.is_empty())
                .unwrap_or("download")
                .split(['?', '#'])
                .next()
                .unwrap_or("download");
            let stem = name.rsplit_once('.').map_or(name, |(s, _)| s);
            let path = dir.join(format!("{stem}.{ext}"));
            std::fs::rename(&raw, &path).map_err(|e| e.to_string())?;
            Ok(Fetched {
                path,
                kind,
                title: None,
            })
        }
    }
}

/// arXiv 的摘要页只有摘要，换成论文 PDF：`arxiv.org/abs/2510.16290v2` → `arxiv.org/pdf/2510.16290v2`
fn arxiv_pdf(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let rest = rest.strip_prefix("www.").unwrap_or(rest);
    let id = rest.strip_prefix("arxiv.org/abs/")?;
    let id = id.split(['?', '#']).next()?.trim_end_matches('/');
    (!id.is_empty()).then(|| format!("https://arxiv.org/pdf/{id}"))
}

/// 按 Content-Type 判断内容；服务器只说 octet-stream 之类时看网址的扩展名
fn kind_of(content_type: &str, url: &str) -> Result<(Kind, &'static str), String> {
    let mime = content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_lowercase();
    let by_mime = match mime.as_str() {
        "text/html" | "application/xhtml+xml" => Some((Kind::Html, "html")),
        "application/pdf" => Some((Kind::Pdf, "pdf")),
        "image/png" => Some((Kind::Image, "png")),
        "image/jpeg" => Some((Kind::Image, "jpg")),
        "image/gif" => Some((Kind::Image, "gif")),
        "image/webp" => Some((Kind::Image, "webp")),
        "image/svg+xml" => Some((Kind::Image, "svg")),
        _ => None,
    };
    if let Some(k) = by_mime {
        return Ok(k);
    }
    let path = url.split(['?', '#']).next().unwrap_or(url).to_lowercase();
    let ext = path.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    match ext {
        "pdf" => Ok((Kind::Pdf, "pdf")),
        "png" => Ok((Kind::Image, "png")),
        "jpg" | "jpeg" => Ok((Kind::Image, "jpg")),
        "gif" => Ok((Kind::Image, "gif")),
        "webp" => Ok((Kind::Image, "webp")),
        "svg" => Ok((Kind::Image, "svg")),
        "html" | "htm" => Ok((Kind::Html, "html")),
        _ => Err(format!(
            "不支持这种内容（Content-Type: {content_type:?}）。支持网页、PDF 和图片"
        )),
    }
}

/// trafilatura：HTML 从 stdin 进，带元数据头的 Markdown 出
fn extract(html: &[u8]) -> Result<String, String> {
    use std::io::Write;
    let mut child = Command::new("trafilatura")
        .args([
            "--markdown",
            "--formatting",
            "--images",
            "--links",
            "--with-metadata",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("运行 trafilatura：{e}"))?;
    let mut stdin = child.stdin.take().expect("stdin 是 piped");
    let html = html.to_vec();
    // 另起线程写 stdin，否则网页大、输出也大时两边互相等着对方读写
    let writer = std::thread::spawn(move || stdin.write_all(&html));
    let out = child
        .wait_with_output()
        .map_err(|e| format!("trafilatura：{e}"))?;
    let _ = writer.join();
    let md = String::from_utf8_lossy(&out.stdout).into_owned();
    if !out.status.success() || md.trim().is_empty() {
        return Err(format!(
            "没能从网页里提取出正文（可能要登录，或是靠 JavaScript 渲染的页面；可以在浏览器里存成 PDF 再推）{}",
            String::from_utf8_lossy(&out.stderr)
                .lines()
                .last()
                .map(|l| format!("：{l}"))
                .unwrap_or_default()
        ));
    }
    Ok(md)
}

/// 把 trafilatura 的输出整理成要排版的 Markdown，返回 (标题, Markdown)：
/// 页首是标题和“作者 · 日期 · 网站”；正文开头重复的标题去掉；图片的 alt 去掉
/// （有的网站 alt 是一大段描述，会变成图注）；相对链接补成绝对链接（图片要下载）。
fn article(extracted: &str, base: &str) -> (Option<String>, String) {
    let (meta, body) = front_matter(extracted);
    let get = |k: &str| {
        meta.iter()
            .find(|(key, _)| key == k)
            .map(|(_, v)| v.clone())
            .filter(|v| !v.is_empty() && v != "None")
    };
    let title = get("title");
    let byline: Vec<String> = [
        get("author"),
        get("date"),
        get("sitename").or(get("hostname")),
    ]
    .into_iter()
    .flatten()
    .collect();

    let mut body = body.trim_start();
    if let Some(t) = &title {
        // 正文常以同一个标题开头（# 或 ##），去掉免得重复
        if let Some(first) = body.lines().next() {
            if first.trim_start_matches('#').trim() == t.trim() && first.starts_with('#') {
                body = body[first.len()..].trim_start();
            }
        }
    }
    let mut md = String::new();
    if let Some(t) = &title {
        md += &format!("# {t}\n\n");
    }
    if !byline.is_empty() {
        md += &format!("*{}*\n\n", byline.join(" · "));
    }
    md += &absolutize(&strip_image_alt(body), base);
    (title, md)
}

/// `---` 包着的 `key: value` 头，值的引号去掉
fn front_matter(s: &str) -> (Vec<(String, String)>, &str) {
    let Some(rest) = s.strip_prefix("---\n") else {
        return (Vec::new(), s);
    };
    let Some(end) = rest.find("\n---\n") else {
        return (Vec::new(), s);
    };
    let meta = rest[..end]
        .lines()
        .filter_map(|l| l.split_once(": "))
        .map(|(k, v)| (k.trim().to_owned(), v.trim().trim_matches('"').to_owned()))
        .collect();
    (meta, &rest[end + 5..])
}

/// `![很长的描述](url)` → `![](url)`。alt 里可能有转义的 `\]`
fn strip_image_alt(md: &str) -> String {
    let mut out = String::with_capacity(md.len());
    let mut rest = md;
    while let Some(i) = rest.find("![") {
        out += &rest[..i + 2];
        let after = &rest[i + 2..];
        let mut j = 0;
        let bytes = after.as_bytes();
        let mut close = None;
        while j < bytes.len() {
            match bytes[j] {
                b'\\' => j += 2,
                b']' => {
                    close = Some(j);
                    break;
                }
                _ => j += 1,
            }
        }
        match close {
            Some(c) if after[c..].starts_with("](") => rest = &after[c..],
            _ => rest = after,
        }
    }
    out + rest
}

/// 链接和图片里的相对地址补成绝对地址：`](/a.png)` → `](https://site/a.png)`
fn absolutize(md: &str, base: &str) -> String {
    let Some(scheme_end) = base.find("://") else {
        return md.to_owned();
    };
    let origin_end = base[scheme_end + 3..]
        .find('/')
        .map_or(base.len(), |i| scheme_end + 3 + i);
    let origin = &base[..origin_end];
    let dir = &base[..base
        .rfind('/')
        .filter(|&i| i >= origin_end)
        .map_or(base.len(), |i| i + 1)];
    let mut out = String::with_capacity(md.len());
    let mut rest = md;
    while let Some(i) = rest.find("](") {
        out += &rest[..i + 2];
        rest = &rest[i + 2..];
        let target = if rest.starts_with("//") {
            format!("{}:", &base[..scheme_end])
        } else if rest.starts_with('/') {
            origin.to_owned()
        } else if rest.starts_with("http://")
            || rest.starts_with("https://")
            || rest.starts_with('#')
            || rest.starts_with("data:")
            || rest.starts_with("mailto:")
        {
            String::new()
        } else if dir.ends_with('/') {
            dir.to_owned()
        } else {
            format!("{dir}/")
        };
        out += &target;
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arxiv_abstract_pages_become_pdfs() {
        assert_eq!(
            arxiv_pdf("https://arxiv.org/abs/2510.16290v2").as_deref(),
            Some("https://arxiv.org/pdf/2510.16290v2")
        );
        assert_eq!(
            arxiv_pdf("http://www.arxiv.org/abs/2510.16290?context=cs").as_deref(),
            Some("https://arxiv.org/pdf/2510.16290")
        );
        assert_eq!(arxiv_pdf("https://arxiv.org/pdf/2510.16290"), None);
        assert_eq!(arxiv_pdf("https://example.com/abs/1"), None);
    }

    #[test]
    fn kind_from_content_type_then_extension() {
        assert!(matches!(
            kind_of("text/html; charset=utf-8", "https://a/b"),
            Ok((Kind::Html, _))
        ));
        assert!(matches!(
            kind_of("application/pdf", "https://a/b"),
            Ok((Kind::Pdf, "pdf"))
        ));
        assert!(matches!(
            kind_of("image/jpeg", "https://a/b"),
            Ok((Kind::Image, "jpg"))
        ));
        assert!(matches!(
            kind_of("application/octet-stream", "https://a/paper.PDF?dl=1"),
            Ok((Kind::Pdf, "pdf"))
        ));
        assert!(kind_of("application/zip", "https://a/b.zip").is_err());
    }

    #[test]
    fn article_header_dedupes_title_and_strips_alt() {
        let extracted = "---\ntitle: Things we learned\nauthor: Simon Willison\ndate: \"2024-12-31\"\nsitename: Simon’s Weblog\n---\n## Things we learned\n\nText.\n\n![MLC Chat: \\[System\\] Ready](https://x/a.jpg)\n";
        let (title, md) = article(extracted, "https://x/2024/post/");
        assert_eq!(title.as_deref(), Some("Things we learned"));
        assert_eq!(
            md,
            "# Things we learned\n\n*Simon Willison · 2024-12-31 · Simon’s Weblog*\n\nText.\n\n![](https://x/a.jpg)\n"
        );
    }

    #[test]
    fn relative_links_become_absolute() {
        let base = "https://site.com/blog/post.html";
        assert_eq!(
            absolutize("![](/img/a.png)", base),
            "![](https://site.com/img/a.png)"
        );
        assert_eq!(
            absolutize("![](a.png)", base),
            "![](https://site.com/blog/a.png)"
        );
        assert_eq!(
            absolutize("[x](//cdn.com/a)", base),
            "[x](https://cdn.com/a)"
        );
        assert_eq!(
            absolutize("[x](https://o.com/a)", base),
            "[x](https://o.com/a)"
        );
        assert_eq!(absolutize("[x](#sec)", base), "[x](#sec)");
        assert_eq!(
            absolutize("![](a.png)", "https://site.com"),
            "![](https://site.com/a.png)"
        );
    }
}
