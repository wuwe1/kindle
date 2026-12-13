//! 用户设定，存在 kdisplay 目录下的 settings.json。缺项用默认值，所以加新设定不用迁移旧文件。

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use kindle_api::PageKey;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Default, Debug, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// 哪个实体翻页键是下一页（竖屏时；横屏见 main.rs 的 page_action）
    pub next_key: PageKey,
    /// 阅读时用横屏（阅读页 header 上的 ROTATE 切换；首页始终竖屏）
    pub landscape: bool,
}

fn path(dir: &Path) -> PathBuf {
    dir.join("settings.json")
}

impl Settings {
    /// 没有文件或读坏了都用默认值（读坏时记日志）：设定不该让 kdisplay 起不来
    pub fn load(dir: &Path) -> Self {
        match fs::read(path(dir)) {
            Ok(b) => serde_json::from_slice(&b).unwrap_or_else(|e| {
                log!("settings.json 解析失败，用默认设定：{e}");
                Self::default()
            }),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Self::default(),
            Err(e) => {
                log!("读取 settings.json 失败，用默认设定：{e}");
                Self::default()
            }
        }
    }

    /// 先写临时文件再改名：写到一半断电也不会留下半个文件
    pub fn save(&self, dir: &Path) -> io::Result<()> {
        let tmp = dir.join("settings.json.tmp");
        fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        fs::rename(tmp, path(dir))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_fields_use_defaults_and_roundtrip() {
        let dir = std::env::temp_dir().join(format!("kdisplay-settings-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(Settings::load(&dir), Settings::default());
        fs::write(path(&dir), "{}").unwrap();
        assert_eq!(Settings::load(&dir).next_key, PageKey::Top);
        let s = Settings {
            next_key: PageKey::Bottom,
            landscape: true,
        };
        s.save(&dir).unwrap();
        assert_eq!(Settings::load(&dir), s);
        fs::remove_dir_all(&dir).unwrap();
    }
}
