//! Mac 上的 `kindle` 命令和 Kindle 上的 kdisplay 之间的约定。命令只在这里定义一次：
//! CLI 用 clap 从这些类型解析命令行（`cli` 特性），两端用 serde 收发，`--help` 来自这里的 doc 注释。
//!
//! 线上格式：`POST /rpc`，带 `Authorization: Bearer <token>`，明文 HTTP，只适合自己的局域网。
//! - 请求体：一行 JSON（[`Header`]）、换行、载荷（可为空）
//! - 响应体：一行 JSON（[`Response`]）、换行、载荷（可为空）
//! - 出错时 HTTP 状态码 ≥ 400，正文是给人看的原因
//!
//! JSON 里的换行一律转义成 `\n`，所以第一个换行一定是头和载荷的分界。

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// 改了线上格式（增删变体或字段、改含义）就加 1。两端版本不同时 kdisplay 拒绝请求，并说明该更新哪一边。
pub const VERSION: u32 = 3;
pub const PORT: u16 = 8266;
pub const PATH: &str = "/rpc";
/// 请求体上限。一篇 184 页的论文转 4 位灰度后约 20 MB
pub const MAX_BODY: u64 = 64 << 20;
/// 屏幕像素（Kindle Oasis 3，竖屏）
pub const SCREEN_W: u32 = 1264;
pub const SCREEN_H: u32 = 1680;
/// 阅读页顶部 header（回首页、标题、页码、时间、进度条）的高度
pub const HEADER_H: u32 = 64;
/// 文档页面的高度：屏幕减去 header。Mac 端按它排版，Kindle 端把页面画在 header 下面
pub const PAGE_H: u32 = SCREEN_H - HEADER_H;
/// 横屏（顺时针转 90 度，翻页键在下边）阅读页的页面尺寸：屏幕横过来，减去顶部的 header。
/// 推送时竖屏、横屏各排一套，横屏的放在 tar 包的 `land/` 下
pub const LAND_W: u32 = SCREEN_H;
pub const LAND_PAGE_H: u32 = SCREEN_W - HEADER_H;
/// tar 包里横屏页面所在的目录
pub const LAND_DIR: &str = "land";
/// 亮度和色温的上限（powerd 的 flMaxIntensity；色温写入大于 24 会被截成 24，实测）
pub const LIGHT_MAX: u8 = 24;

#[derive(Serialize, Deserialize, Debug, PartialEq)]
pub struct Header {
    pub version: u32,
    pub request: Request,
}

#[derive(Serialize, Deserialize, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Request {
    Remote(Remote),
    /// 载荷：tar 包，各页 PNG 按文件名排序
    Push {
        meta: DocMeta,
        show: bool,
    },
    /// 载荷：一张 PNG，休眠时显示；载荷为空表示删除壁纸
    Wallpaper,
    /// 响应载荷：当前屏幕的 PNG
    Screen,
}

/// 原样转发给 Kindle 执行的命令（Mac 上不需要做任何处理）。
#[cfg_attr(feature = "cli", derive(clap::Subcommand))]
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Remote {
    /// 设备状态：当前画面、电量、Wi‑Fi、剩余空间、前光
    Status,
    /// 推送记录，最近读过或推送的在前
    Ls,
    /// 在 Kindle 上打开一份推送，从上次读到的页继续
    Open {
        /// 推送记录的 id（见 `kindle ls`）
        id: String,
    },
    /// 删除一份推送
    Rm {
        /// 推送记录的 id（见 `kindle ls`）
        id: String,
    },
    /// 回首页
    Home,
    /// 前光。不带参数时显示当前设置；设了亮度会关掉自动亮度
    Light {
        /// 亮度 0–24，0 为关
        #[cfg_attr(feature = "cli", arg(value_parser = clap::value_parser!(u8).range(0..=LIGHT_MAX as i64)))]
        level: Option<u8>,
        /// 色温 0–24，越大越暖（越黄）
        #[cfg_attr(feature = "cli", arg(long, value_parser = clap::value_parser!(u8).range(0..=LIGHT_MAX as i64)))]
        warmth: Option<u8>,
        /// 自动亮度，按环境光调节：on 或 off
        #[cfg_attr(feature = "cli", arg(long, value_parser = clap::builder::BoolishValueParser::new()))]
        auto: Option<bool>,
    },
    /// 立即休眠。休眠后连不上，要按电源键唤醒
    Sleep,
    /// 底层能力清单：设备上所有 lipc 服务的属性（`lipc-probe -a` 的原始输出）
    Caps,
    /// 翻页键。不带参数时显示当前设定；也可以在 Kindle 首页点右边缘的 NEXT/PREV 标签对调
    Keys {
        /// 哪个键是下一页：top（上键）或 bottom（下键）
        #[cfg_attr(feature = "cli", arg(long))]
        next: Option<PageKey>,
    },
}

/// 实体翻页键（竖握、按键在右侧时的上下）
#[cfg_attr(feature = "cli", derive(clap::ValueEnum))]
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum PageKey {
    #[default]
    Top,
    Bottom,
}

impl PageKey {
    pub fn other(self) -> Self {
        match self {
            PageKey::Top => PageKey::Bottom,
            PageKey::Bottom => PageKey::Top,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Response {
    Done,
    Status(Status),
    Docs(Vec<DocInfo>),
    Light(Light),
    /// 哪个翻页键是下一页
    Keys {
        next: PageKey,
    },
    Pushed {
        id: String,
        /// 同 key 被替换掉的旧推送
        replaced: Vec<String>,
    },
    Text(String),
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Status {
    /// kdisplay 的版本
    pub version: String,
    pub view: View,
    /// 电量百分比
    pub battery: u8,
    pub charging: bool,
    /// 电池温度，°C
    pub battery_temp: f32,
    /// Wi‑Fi 连接状态（wifid 的 cmState，如 CONNECTED）
    pub wifi: String,
    /// 信号强度，如 `5/5`
    pub signal: String,
    pub free_bytes: u64,
    pub total_bytes: u64,
    pub light: Light,
    /// 环境光，lux
    pub lux: u32,
    /// 再过多少秒没有操作就自动休眠
    pub idle_sleep_in: u64,
    /// 开机多少秒
    pub uptime: u64,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum View {
    Home,
    Doc {
        id: Option<String>,
        title: String,
        /// 从 1 起（横屏时是横屏的页码）
        page: usize,
        pages: usize,
        #[serde(default)]
        landscape: bool,
    },
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Light {
    /// 0–[`LIGHT_MAX`]
    pub level: u8,
    /// 0–[`LIGHT_MAX`]
    pub warmth: u8,
    pub auto: bool,
}

/// 一份推送的元数据，随推送一起存在 Kindle 上。
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct DocMeta {
    pub title: String,
    /// 来源：文件的绝对路径或 URL
    #[serde(default)]
    pub source: Option<String>,
    /// 谁推的，默认是推送时所在目录的名字（项目名）
    #[serde(default)]
    pub from: Option<String>,
    /// 同 key 的新推送替换旧的（如每天的天气只留一份）
    #[serde(default)]
    pub key: Option<String>,
    /// 目录：排版时记下的标题和所在页。旧文档、图片没有
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outline: Vec<Heading>,
    /// 横屏那套页面的目录（页码不同）
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outline_land: Vec<Heading>,
}

/// 目录里的一项。
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Heading {
    /// 1 是最高一级
    pub level: u8,
    pub title: String,
    /// 从 0 起
    pub page: usize,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct DocInfo {
    pub id: String,
    pub meta: DocMeta,
    pub pages: usize,
    /// 上次读到的页，从 1 起
    pub read: usize,
    /// 推送时刻，Unix 秒
    pub time: i64,
}

/// 一行 JSON、换行、载荷。
pub fn encode<T: Serialize>(head: &T, payload: &[u8]) -> Vec<u8> {
    let mut out = serde_json::to_vec(head).expect("这些类型都能序列化");
    out.push(b'\n');
    out.extend_from_slice(payload);
    out
}

/// [`encode`] 的逆操作，返回头和载荷。
pub fn decode<T: DeserializeOwned>(body: &[u8]) -> Result<(T, &[u8]), String> {
    let nl = body
        .iter()
        .position(|&b| b == b'\n')
        .ok_or("缺少 JSON 头后的换行")?;
    let head = serde_json::from_slice(&body[..nl]).map_err(|e| format!("JSON 头无法解析：{e}"))?;
    Ok((head, &body[nl + 1..]))
}

/// kdisplay 收到请求后调用：先只看版本号，版本不同时给出该更新哪一边，而不是一个看不懂的解析错误。
pub fn decode_request(body: &[u8]) -> Result<(Request, &[u8]), RequestError> {
    #[derive(Deserialize)]
    struct Version {
        version: u32,
    }
    let (v, _): (Version, _) = decode(body).map_err(RequestError::Malformed)?;
    if v.version != VERSION {
        return Err(RequestError::Version { client: v.version });
    }
    let (head, payload): (Header, _) = decode(body).map_err(RequestError::Malformed)?;
    Ok((head.request, payload))
}

#[derive(Debug, PartialEq)]
pub enum RequestError {
    Malformed(String),
    Version { client: u32 },
}

impl std::fmt::Display for RequestError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            RequestError::Malformed(e) => write!(f, "请求格式不对：{e}"),
            RequestError::Version { client } if *client > VERSION => write!(
                f,
                "Kindle 端太旧（API 版本 {VERSION}，kindle 命令是 {client}）：\
                 在仓库里运行 nix develop -c scripts/deploy.sh kdisplay"
            ),
            RequestError::Version { client } => write!(
                f,
                "kindle 命令太旧（API 版本 {client}，Kindle 端是 {VERSION}）：\
                 运行 nix profile upgrade kindle 更新"
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_header_with_payload() {
        let head = Header {
            version: VERSION,
            request: Request::Push {
                meta: DocMeta {
                    title: "两行\n标题".into(),
                    key: Some("weather".into()),
                    ..Default::default()
                },
                show: false,
            },
        };
        let payload = b"line1\nline2\0bin";
        let body = encode(&head, payload);
        let (back, rest): (Header, _) = decode(&body).unwrap();
        assert_eq!(back, head);
        assert_eq!(rest, payload);
    }

    #[test]
    fn version_mismatch_says_which_side_to_update() {
        let body = br#"{"version":999,"request":{"something_new":1}}"#.to_vec();
        let mut body = body;
        body.push(b'\n');
        let err = decode_request(&body).unwrap_err();
        assert_eq!(err, RequestError::Version { client: 999 });
        assert!(err.to_string().starts_with("Kindle 端太旧"));
        let ok = encode(
            &Header {
                version: VERSION,
                request: Request::Remote(Remote::Ls),
            },
            b"",
        );
        assert_eq!(decode_request(&ok).unwrap().0, Request::Remote(Remote::Ls));
    }

    #[test]
    fn empty_payload_and_missing_newline() {
        let body = encode(&Response::Done, b"");
        assert_eq!(
            decode::<Response>(&body).unwrap(),
            (Response::Done, &b""[..])
        );
        assert!(decode::<Response>(br#""done""#).is_err());
    }
}
