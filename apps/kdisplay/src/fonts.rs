//! kdisplay 用到的字体。汉字用系统自带的华文黑体；数字和字母用编进二进制的 IBM Plex
//! （assets/fonts/，SIL OFL），汉字回退到黑体。风格选择见 docs/kdisplay.md 的设计决定。

use std::io;

use eink::text::Font;

const HEITI: &str = "/usr/java/lib/fonts/STHeitiMedium.ttf";

pub struct Fonts {
    /// 正文、列表、提示：华文黑体
    pub text: Font,
    /// 首页大时钟：Plex Sans ExtraLight（极细的大号数字，参照 Teenage Engineering）
    pub clock: Font,
    /// 读数：Plex Sans Light
    pub value: Font,
    /// 小号英文大写标签、编号、单位：Plex Mono
    pub label: Font,
}

impl Fonts {
    pub fn load() -> io::Result<Self> {
        let text = Font::load(HEITI)?;
        let plex = |name, bytes| Font::from_static(name, bytes).map(|f| f.fallback(&text));
        Ok(Self {
            clock: plex(
                "IBMPlexSans-ExtraLight",
                include_bytes!("../../../assets/fonts/IBMPlexSans-ExtraLight.otf"),
            )?,
            value: plex(
                "IBMPlexSans-Light",
                include_bytes!("../../../assets/fonts/IBMPlexSans-Light.otf"),
            )?,
            label: plex(
                "IBMPlexMono-Regular",
                include_bytes!("../../../assets/fonts/IBMPlexMono-Regular.otf"),
            )?,
            text,
        })
    }
}
