//! 推送过的文档存在 `<目录>/docs/<id>/`：`meta.json`（[`DocMeta`]）、各页 `pNNN.png`、
//! 读到第几页 `page.txt`（从 0 起）、页面网格的缩略图缓存 `thumbs/tNNN.png`。2026-12-13 之前的文档没有 meta.json，只有 `title.txt`。
//! id 是推送时刻的 Unix 秒（补零到 10 位），按名字排序就是按时间排序。
//! 不限份数；剩余空间少于 [`MIN_FREE`] 时从最旧的开始删（/mnt/us 共 27GB，一篇 200 页的论文约 20MB）。

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use kindle_api::DocMeta;

const MIN_FREE: u64 = 2 << 30;

pub struct Doc {
    pub id: String,
    pub meta: DocMeta,
    pub pages: usize,
    /// 推送时刻（Unix 秒）
    pub time: i64,
    /// 上次读到的页（从 0 起）
    pub read: usize,
}

#[derive(Clone)]
pub struct Store {
    root: PathBuf,
}

impl Store {
    pub fn open(dir: &Path) -> io::Result<Self> {
        let root = dir.join("docs");
        fs::create_dir_all(&root)?;
        // 上次没删完的（见 delete_dir）
        for e in fs::read_dir(&root)?.flatten() {
            if e.file_name().to_string_lossy().ends_with(".del") {
                let _ = fs::remove_dir_all(e.path());
            }
        }
        Ok(Self { root })
    }

    /// 存一份新文档，返回它的 id，以及被替换掉的同 key 旧文档；空间不够时删掉最旧的。
    /// 替换时按比例接上旧版的阅读进度（重新排版后页数会变）。
    pub fn save(&self, meta: &DocMeta, pages: &[Vec<u8>]) -> io::Result<(String, Vec<String>)> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let mut id = format!("{now:010}");
        // 同一秒推两次时加后缀，不覆盖
        let mut n = 1;
        while self.root.join(&id).exists() {
            id = format!("{now:010}-{n}");
            n += 1;
        }
        let tmp = self.root.join(format!(".{id}.tmp"));
        fs::create_dir_all(&tmp)?;
        fs::write(tmp.join("meta.json"), serde_json::to_vec(meta)?)?;
        for (i, p) in pages.iter().enumerate() {
            fs::write(tmp.join(format!("p{:03}.png", i + 1)), p)?;
        }
        // 写完再改名，kdisplay 中途被杀也不会留下半份文档
        fs::rename(&tmp, self.root.join(&id))?;

        let mut replaced = Vec::new();
        if let Some(key) = &meta.key {
            // list 是新的在前：同 key 有多份时接最新那份的进度
            let mut carried = None;
            for old in self.list()? {
                if old.id != id && old.meta.key.as_ref() == Some(key) {
                    carried.get_or_insert(carry_read(old.read, old.pages, pages.len()));
                    self.delete_dir(&old.id)?;
                    replaced.push(old.id);
                }
            }
            if let Some(read) = carried.filter(|&r| r > 0) {
                self.set_read(&id, read)?;
            }
        }
        let mut docs = self.list()?;
        while docs.len() > 1 && free_bytes(&self.root)? < MIN_FREE {
            let old = docs.pop().expect("len > 1");
            self.delete_dir(&old.id)?;
            crate::log::write(&format!(
                "空间不足，删除最旧的文档 {} {:?}",
                old.id, old.meta.title
            ));
        }
        Ok((id, replaced))
    }

    /// 最新的在前。
    pub fn list(&self) -> io::Result<Vec<Doc>> {
        let mut docs: Vec<Doc> = fs::read_dir(&self.root)?
            .flatten()
            .filter_map(|e| {
                let id = e.file_name().to_string_lossy().into_owned();
                if id.starts_with('.') {
                    return None;
                }
                let dir = e.path();
                Some(Doc {
                    meta: read_meta(&dir),
                    pages: page_files(&dir).ok()?.len(),
                    time: id.split('-').next()?.parse().ok()?,
                    read: read_page(&dir),
                    id,
                })
            })
            .collect();
        docs.sort_by(|a, b| b.id.cmp(&a.id));
        Ok(docs)
    }

    /// 元数据、各页 PNG、上次读到的页
    pub fn load(&self, id: &str) -> io::Result<(DocMeta, Vec<Vec<u8>>, usize)> {
        let dir = self.dir(id)?;
        let pages: Vec<Vec<u8>> = page_files(&dir)?
            .iter()
            .map(fs::read)
            .collect::<io::Result<_>>()?;
        let read = read_page(&dir).min(pages.len().saturating_sub(1));
        Ok((read_meta(&dir), pages, read))
    }

    /// 一页的 PNG（后台生成缩略图时一页一页读，不把整篇读进内存）
    pub fn page(&self, id: &str, page: usize) -> io::Result<Vec<u8>> {
        let files = page_files(&self.dir(id)?)?;
        let path = files
            .get(page)
            .ok_or_else(|| io::Error::other(format!("文档 {id} 没有第 {} 页", page + 1)))?;
        fs::read(path)
    }

    pub fn page_count(&self, id: &str) -> io::Result<usize> {
        Ok(page_files(&self.dir(id)?)?.len())
    }

    pub fn set_read(&self, id: &str, page: usize) -> io::Result<()> {
        fs::write(self.dir(id)?.join("page.txt"), page.to_string())
    }

    /// 页面网格用的缩略图缓存（`thumbs/t001.png`，第一次打开网格时生成），没有就是 None。
    pub fn thumb(&self, id: &str, page: usize) -> Option<Vec<u8>> {
        fs::read(self.dir(id).ok()?.join(thumb_name(page))).ok()
    }

    pub fn save_thumb(&self, id: &str, page: usize, png: &[u8]) -> io::Result<()> {
        let path = self.dir(id)?.join(thumb_name(page));
        // 只建 thumbs/ 这一层：文档刚被删掉时这里会失败，而不是把文档目录又建出来，
        // 在首页上多出一份 0 页的文档
        match fs::create_dir(path.parent().expect("thumbs/")) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
            _ => {}
        }
        // 先写临时文件再改名：中途被杀不会留下半张图。后台线程和界面线程可能同时生成同一张，
        // 临时文件名带上线程，免得两边写进同一个文件
        let tmp = path.with_extension(format!("{:?}.tmp", std::thread::current().id()));
        fs::write(&tmp, png)?;
        fs::rename(tmp, path)
    }

    pub fn remove(&self, id: &str) -> io::Result<()> {
        self.dir(id)?;
        self.delete_dir(id)
    }

    /// 先改名成 `.<id>.del` 再删：改名是原子的，之后后台线程按原路径写缩略图只会失败，
    /// 不会在 remove_dir_all 遍历途中往里加文件（那样会 ENOTEMPTY，删除失败）。
    /// list 跳过点开头的名字，没删完的下次启动时清掉
    fn delete_dir(&self, id: &str) -> io::Result<()> {
        let trash = self.root.join(format!(".{id}.del"));
        fs::rename(self.root.join(id), &trash)?;
        fs::remove_dir_all(trash)
    }

    /// id 来自网络，只接受 list 里会出现的名字，防止 `../` 之类越出 docs 目录
    fn dir(&self, id: &str) -> io::Result<PathBuf> {
        let valid = !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit() || b == b'-');
        let dir = self.root.join(id);
        if !valid || !dir.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("没有 id 为 {id:?} 的推送（见 kindle ls）"),
            ));
        }
        Ok(dir)
    }
}

fn read_meta(dir: &Path) -> DocMeta {
    if let Ok(meta) = fs::read(dir.join("meta.json")) {
        if let Ok(meta) = serde_json::from_slice(&meta) {
            return meta;
        }
    }
    DocMeta {
        title: fs::read_to_string(dir.join("title.txt")).unwrap_or_default(),
        ..Default::default()
    }
}

fn read_page(dir: &Path) -> usize {
    fs::read_to_string(dir.join("page.txt"))
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0)
}

fn free_bytes(path: &Path) -> io::Result<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).map_err(io::Error::other)?;
    // SAFETY: c 是以 NUL 结尾的路径，st 由 statvfs 填满
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(st.f_bavail as u64 * st.f_frsize as u64)
}

/// 缩略图放在子目录里，[`page_files`] 只看文档目录这一层，不会把它们当成页面
fn thumb_name(page: usize) -> String {
    format!("thumbs/t{:03}.png", page + 1)
}

fn page_files(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "png"))
        .collect();
    files.sort();
    Ok(files)
}

/// 旧版读到第 `read` 页（从 0 起）、共 `old` 页，换成共 `new` 页的新版后该从哪页继续：按读过的比例换算
fn carry_read(read: usize, old: usize, new: usize) -> usize {
    if old <= 1 || new == 0 {
        return 0;
    }
    let r = (read.min(old - 1) * (new - 1) + (old - 1) / 2) / (old - 1);
    r.min(new - 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store(name: &str) -> (PathBuf, Store) {
        let dir =
            std::env::temp_dir().join(format!("kdisplay-store-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let store = Store::open(&dir).unwrap();
        (dir, store)
    }

    fn meta(title: &str, key: Option<&str>) -> DocMeta {
        DocMeta {
            title: title.into(),
            key: key.map(Into::into),
            ..Default::default()
        }
    }

    #[test]
    fn save_list_and_remember_page() {
        let (dir, store) = temp_store("basic");
        let (a, _) = store
            .save(
                &meta("第一份", None),
                &[b"1".to_vec(), b"2".to_vec(), b"3".to_vec()],
            )
            .unwrap();
        let (b, _) = store.save(&meta("第二份", None), &[b"x".to_vec()]).unwrap();
        let docs = store.list().unwrap();
        assert_eq!(
            docs.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(),
            [b.as_str(), a.as_str()],
            "新的在前"
        );
        assert_eq!((docs[1].pages, docs[1].read), (3, 0));

        store.set_read(&a, 2).unwrap();
        let (m, pages, read) = store.load(&a).unwrap();
        assert_eq!((m.title.as_str(), pages.len(), read), ("第一份", 3, 2));
        assert_eq!(store.list().unwrap()[1].read, 2);

        // 记录的页超出范围（文档被替换过）时夹到最后一页
        store.set_read(&a, 99).unwrap();
        assert_eq!(store.load(&a).unwrap().2, 2);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn same_key_replaces_older() {
        let (dir, store) = temp_store("key");
        let (old, _) = store
            .save(&meta("昨天的天气", Some("weather")), &[b"1".to_vec()])
            .unwrap();
        let (other, _) = store.save(&meta("别的", None), &[b"1".to_vec()]).unwrap();
        let (new, replaced) = store
            .save(&meta("今天的天气", Some("weather")), &[b"1".to_vec()])
            .unwrap();
        assert_eq!(replaced, [old]);
        let ids: Vec<String> = store.list().unwrap().into_iter().map(|d| d.id).collect();
        assert_eq!(ids, [new, other]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn replacing_keeps_reading_progress_proportionally() {
        assert_eq!(carry_read(18, 184, 170), 17);
        assert_eq!(carry_read(0, 184, 170), 0);
        assert_eq!(carry_read(183, 184, 170), 169, "读完的还是读完");
        assert_eq!(carry_read(5, 1, 10), 0);
        assert_eq!(carry_read(50, 10, 3), 2, "越界的进度按最后一页算");

        let (dir, store) = temp_store("carry");
        let pages = |n: usize| vec![b"p".to_vec(); n];
        let (old, _) = store.save(&meta("a", Some("k")), &pages(10)).unwrap();
        store.set_read(&old, 9).unwrap();
        let (new, _) = store.save(&meta("a", Some("k")), &pages(4)).unwrap();
        assert_eq!(store.load(&new).unwrap().2, 3);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn thumbs_are_cached_without_becoming_pages() {
        let (dir, store) = temp_store("thumbs");
        let (id, _) = store
            .save(&meta("a", None), &[b"1".to_vec(), b"2".to_vec()])
            .unwrap();
        assert_eq!(store.thumb(&id, 1), None);
        store.save_thumb(&id, 1, b"t").unwrap();
        assert_eq!(store.thumb(&id, 1).as_deref(), Some(&b"t"[..]));
        assert_eq!(store.load(&id).unwrap().1.len(), 2, "缩略图不算页面");
        assert_eq!(store.thumb("../x", 0), None);
        assert_eq!(store.page(&id, 1).unwrap(), b"2");
        assert_eq!(store.page_count(&id).unwrap(), 2);
        // 文档删掉以后再写缩略图：失败，且不会把文档目录建回来
        store.remove(&id).unwrap();
        assert!(store.save_thumb(&id, 0, b"t").is_err());
        assert!(store.list().unwrap().is_empty());
        assert!(
            fs::read_dir(dir.join("docs")).unwrap().next().is_none(),
            "没有留下 .del"
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn remove_rejects_paths_outside_store() {
        let (dir, store) = temp_store("rm");
        let (a, _) = store.save(&meta("a", None), &[b"1".to_vec()]).unwrap();
        for bad in ["..", "../docs", "", "/etc", "9999999999"] {
            assert_eq!(
                store.remove(bad).unwrap_err().kind(),
                io::ErrorKind::NotFound,
                "{bad}"
            );
        }
        store.remove(&a).unwrap();
        assert!(store.list().unwrap().is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn old_docs_without_meta_json_keep_their_title() {
        let (dir, store) = temp_store("legacy");
        let d = dir.join("docs/1764800000");
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("title.txt"), "旧文档").unwrap();
        fs::write(d.join("p001.png"), b"1").unwrap();
        assert_eq!(store.list().unwrap()[0].meta.title, "旧文档");
        fs::remove_dir_all(&dir).unwrap();
    }
}
