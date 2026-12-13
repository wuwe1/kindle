//! 读配置，把请求发给 Kindle 上的 kdisplay（格式见 crates/kindle-api）。

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use kindle_api::{self as api, Header, Request, Response};

struct Config {
    host: String,
    port: u16,
    token: String,
}

/// 发一个请求，返回响应和响应载荷（截屏时是 PNG）。
pub fn call(request: Request, payload: &[u8]) -> Result<(Response, Vec<u8>), String> {
    let cfg = config()?;
    let body = api::encode(
        &Header {
            version: api::VERSION,
            request,
        },
        payload,
    );
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(5)))
        // 推一篇 200 页的论文：上传约 20 MB，Kindle 写入 FAT 也要时间
        .timeout_global(Some(Duration::from_secs(300)))
        .build()
        .into();
    let url = format!("http://{}:{}{}", cfg.host, cfg.port, api::PATH);
    let unreachable = |e: ureq::Error| {
        format!(
            "连不上 {}（{e}）。Kindle 睡着了（按电源键唤醒）、kdisplay 没在跑，或者 IP 变了？",
            cfg.host
        )
    };
    let mut resp = agent
        .post(&url)
        .header("Authorization", &format!("Bearer {}", cfg.token))
        .header("Content-Type", "application/octet-stream")
        .send(&body[..])
        .map_err(unreachable)?;
    let status = resp.status().as_u16();
    let bytes = resp
        .body_mut()
        .with_config()
        .limit(api::MAX_BODY)
        .read_to_vec()
        .map_err(unreachable)?;
    if status >= 400 {
        return Err(format!(
            "Kindle 拒绝了请求（HTTP {status}）：{}",
            String::from_utf8_lossy(&bytes).trim()
        ));
    }
    let (resp, rest) = api::decode::<Response>(&bytes)?;
    Ok((resp, rest.to_vec()))
}

fn config() -> Result<Config, String> {
    let path = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .ok_or("没有 HOME")?
        .join("kindle/env");
    let file = std::fs::read_to_string(&path)
        .map(|s| parse_env(&s))
        .unwrap_or_default();
    // 环境变量优先，例如临时改用 USB 地址：KINDLE_HOST=192.168.15.244 kindle status
    let get = |key: &str| std::env::var(key).ok().or_else(|| file.get(key).cloned());
    let missing = |key: &str| format!("缺少 {key}：写在 {} 里，或设成环境变量", path.display());
    Ok(Config {
        host: get("KINDLE_HOST").ok_or_else(|| missing("KINDLE_HOST"))?,
        port: match get("KINDLE_PORT") {
            Some(p) => p
                .parse()
                .map_err(|_| format!("KINDLE_PORT 不是端口号：{p}"))?,
            None => api::PORT,
        },
        token: get("KINDLE_TOKEN").ok_or_else(|| missing("KINDLE_TOKEN"))?,
    })
}

/// `KEY=VALUE` 每行一个，允许 `export ` 前缀、引号和 `#` 注释（和 shell 的写法兼容）
fn parse_env(text: &str) -> HashMap<String, String> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            let line = line.strip_prefix("export ").unwrap_or(line);
            if line.starts_with('#') {
                return None;
            }
            let (k, v) = line.split_once('=')?;
            let v = v.trim();
            let v = v
                .strip_prefix('"')
                .and_then(|v| v.strip_suffix('"'))
                .or_else(|| v.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
                .unwrap_or(v);
            Some((k.trim().to_owned(), v.to_owned()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_shell_style_env() {
        let env = parse_env(
            "# Kindle\nKINDLE_HOST=192.168.1.50\nexport KINDLE_TOKEN=\"abc def\"\nKINDLE_PORT='8266'\n\n",
        );
        assert_eq!(env["KINDLE_HOST"], "192.168.1.50");
        assert_eq!(env["KINDLE_TOKEN"], "abc def");
        assert_eq!(env["KINDLE_PORT"], "8266");
        assert_eq!(env.len(), 3);
    }
}
