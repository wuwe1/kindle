//! 推送过的文档存在 `<目录>/docs/<id>/`：`meta.json`（[`DocMeta`]）、竖屏各页 `pNNN.png`、
//! 横屏各页 `land/pNNN.png`（2026-12-13 之后推送的才有）、读到哪页 `page.txt`、
//! 页面网格的缩略图缓存 `thumbs/tNNN.png`（横屏的在 `land/thumbs/`）。
//! 2026-12-13 之前的文档没有 meta.json，只有 `title.txt`。
//!
//! `page.txt` 是 `页码 朝向 时刻`，如 `12 land 1797172416`：在哪种朝向下读到哪页（从 0 起），
//! 用另一种朝向打开时由 [`map_page`] 换算；时刻是上次打开或翻页的 Unix 秒，列表按它排序。
//! 旧文件只有页码，或页码加 ` land`，照样能读。
//! id 是推送时刻的 Unix 秒（补零到 10 位）。
//! 不限份数；剩余空间少于 [`MIN_FREE`] 时从最久没读的开始删（/mnt/us 共 27GB，一篇 200 页的论文约 20MB）。

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use eink::Rotation;
use kindle_api::{DocMeta, Heading, LAND_DIR};

const MIN_FREE: u64 = 2 << 30;

pub struct Doc {
    pub id: String,
    pub meta: DocMeta,
    pub pages: usize,
    /// 推送时刻（Unix 秒）
    pub time: i64,
    /// 上次读到的页（从 0 起，换算成竖屏的页码）
    pub read: usize,
    /// 最近一次打开、翻页或推送的时刻（Unix 秒），列表按它排序
    pub last: i64,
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
    pub fn save(
        &self,
        meta: &DocMeta,
        pages: &[Vec<u8>],
        land: &[Vec<u8>],
    ) -> io::Result<(String, Vec<String>)> {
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
        if !land.is_empty() {
            fs::create_dir(tmp.join(LAND_DIR))?;
            for (i, p) in land.iter().enumerate() {
                fs::write(tmp.join(LAND_DIR).join(format!("p{:03}.png", i + 1)), p)?;
            }
        }
        // 写完再改名，kdisplay 中途被杀也不会留下半份文档
        fs::rename(&tmp, self.root.join(&id))?;

        let mut replaced = Vec::new();
        if let Some(key) = &meta.key {
            let mut carried = None;
            let mut olds = self.list()?;
            // 同 key 有多份时接最新推送的那份
            olds.sort_by(|a, b| b.id.cmp(&a.id));
            for old in olds {
                if old.id != id && old.meta.key.as_ref() == Some(key) {
                    carried.get_or_insert(carry_read(old.read, old.pages, pages.len()));
                    self.delete_dir(&old.id)?;
                    replaced.push(old.id);
                }
            }
            if let Some(read) = carried.filter(|&r| r > 0) {
                self.set_read(&id, Rotation::Portrait, read)?;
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

    /// 最近读过或推送的在前。
    pub fn list(&self) -> io::Result<Vec<Doc>> {
        let mut docs: Vec<Doc> = fs::read_dir(&self.root)?
            .flatten()
            .filter_map(|e| {
                let id = e.file_name().to_string_lossy().into_owned();
                if id.starts_with('.') {
                    return None;
                }
                let dir = e.path();
                let meta = read_meta(&dir);
                let pages = page_files(&dir).ok()?.len();
                let time = id.split('-').next()?.parse().ok()?;
                let mark = read_mark(&dir);
                Some(Doc {
                    read: to_set(&dir, &meta, mark, Rotation::Portrait),
                    last: mark.time.max(time),
                    meta,
                    pages,
                    time,
                    id,
                })
            })
            .collect();
        docs.sort_by(|a, b| b.last.cmp(&a.last).then_with(|| b.id.cmp(&a.id)));
        Ok(docs)
    }

    /// 元数据、`rot` 朝向的各页文件、上次读到的页（换算成这个朝向的页码）。
    /// 只给文件路径，翻到哪页再读哪页：整篇读进内存时打开要 0.6–1.2 秒，且随页数增长
    /// （SAM 2 竖屏 165 页、横屏 191 页，文档目录共 47 MB）。
    /// 文档没有横屏页面时 `rot` 为横屏会出错，先用 [`Store::has_land`] 判断
    pub fn load(&self, id: &str, rot: Rotation) -> io::Result<(DocMeta, Vec<PathBuf>, usize)> {
        let dir = self.dir(id)?;
        let pages = page_files(&set_dir(&dir, rot))?;
        if pages.is_empty() {
            return Err(io::Error::other(format!("文档 {id} 没有{}页面", name(rot))));
        }
        let meta = read_meta(&dir);
        let read = to_set(&dir, &meta, read_mark(&dir), rot).min(pages.len() - 1);
        Ok((meta, pages, read))
    }

    pub fn has_land(&self, id: &str) -> bool {
        self.page_count(id, Rotation::Clockwise)
            .is_ok_and(|n| n > 0)
    }

    /// 一页的 PNG（后台生成缩略图时一页一页读，不把整篇读进内存）
    pub fn page(&self, id: &str, rot: Rotation, page: usize) -> io::Result<Vec<u8>> {
        let files = page_files(&set_dir(&self.dir(id)?, rot))?;
        let path = files.get(page).ok_or_else(|| {
            io::Error::other(format!("文档 {id} 没有{}第 {} 页", name(rot), page + 1))
        })?;
        fs::read(path)
    }

    pub fn page_count(&self, id: &str, rot: Rotation) -> io::Result<usize> {
        Ok(page_files(&set_dir(&self.dir(id)?, rot))?.len())
    }

    /// 记下此刻在 `rot` 朝向下读到第 `page` 页（翻页、跳页时）
    pub fn set_read(&self, id: &str, rot: Rotation, page: usize) -> io::Result<()> {
        write_mark(
            &self.dir(id)?,
            Mark {
                page,
                rot,
                time: now(),
            },
        )
    }

    /// 只把读的时刻改成现在（打开文档时，列表按它排序）。页码和朝向不动：
    /// 换算成另一种朝向再存回去会漂（竖屏第 26 页打开成横屏，存回来变成第 24 页，2026-12-13 实际出过）
    pub fn touch(&self, id: &str) -> io::Result<()> {
        let dir = self.dir(id)?;
        let mark = Mark {
            time: now(),
            ..read_mark(&dir)
        };
        write_mark(&dir, mark)
    }

    /// 读到的页，换算成 `rot` 朝向的页码
    pub fn read(&self, id: &str, rot: Rotation) -> io::Result<usize> {
        let dir = self.dir(id)?;
        Ok(to_set(&dir, &read_meta(&dir), read_mark(&dir), rot))
    }

    /// 页面网格用的缩略图缓存（第一次打开网格时生成），没有就是 None。
    pub fn thumb(&self, id: &str, rot: Rotation, page: usize) -> Option<Vec<u8>> {
        fs::read(set_dir(&self.dir(id).ok()?, rot).join(thumb_name(page))).ok()
    }

    pub fn save_thumb(&self, id: &str, rot: Rotation, page: usize, png: &[u8]) -> io::Result<()> {
        let path = set_dir(&self.dir(id)?, rot).join(thumb_name(page));
        // 只建 thumbs/ 这一层：文档刚被删掉时这里会失败，而不是把文档目录又建出来，
        // 在首页上多出一份 0 页的文档（没有横屏页面时也不会凭空建出 land/）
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

/// `page.txt` 的内容：在哪种朝向下读到哪页，什么时候
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Mark {
    page: usize,
    rot: Rotation,
    /// Unix 秒；旧格式没有，记为 0
    time: i64,
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn read_mark(dir: &Path) -> Mark {
    parse_mark(&fs::read_to_string(dir.join("page.txt")).unwrap_or_default())
}

fn parse_mark(text: &str) -> Mark {
    let mut words = text.split_whitespace();
    let page = words.next().and_then(|w| w.parse().ok()).unwrap_or(0);
    let rot = match words.next() {
        Some("land") => Rotation::Clockwise,
        _ => Rotation::Portrait,
    };
    let time = words.next().and_then(|w| w.parse().ok()).unwrap_or(0);
    Mark { page, rot, time }
}

fn write_mark(dir: &Path, m: Mark) -> io::Result<()> {
    let set = match m.rot {
        Rotation::Portrait => "portrait",
        Rotation::Clockwise => "land",
    };
    fs::write(dir.join("page.txt"), format!("{} {set} {}", m.page, m.time))
}

/// 读到的页换算成 `rot` 朝向的页码
fn to_set(dir: &Path, meta: &DocMeta, mark: Mark, rot: Rotation) -> usize {
    let (page, from) = (mark.page, mark.rot);
    if from == rot {
        return page;
    }
    let count = |r| page_files(&set_dir(dir, r)).map_or(0, |f| f.len());
    let outline = |r| match r {
        Rotation::Portrait => meta.outline.as_slice(),
        Rotation::Clockwise => meta.outline_land.as_slice(),
    };
    map_page(
        page,
        (outline(from), count(from)),
        (outline(rot), count(rot)),
    )
}

/// 同一份文档的两套排版之间换算页码：`from` 那套的第 `page` 页，对应 `to` 那套的第几页。
/// 两套各给出目录和总页数。两套目录是同一份正文排出来的，第 i 个标题在两边是同一处，
/// 拿它们当锚点：先找到 `page` 所在的那一节，再按在节内读到的比例换算；没有目录时按全文比例
pub fn map_page(page: usize, from: (&[Heading], usize), to: (&[Heading], usize)) -> usize {
    let (from_toc, from_n) = from;
    let (to_toc, to_n) = to;
    if to_n == 0 {
        return 0;
    }
    // 锚点：开头、每个标题、结尾。两边目录对不上（标题数不同）就只用开头和结尾
    let mut anchors = vec![(0, 0)];
    if from_toc.len() == to_toc.len() {
        anchors.extend(from_toc.iter().zip(to_toc).map(|(a, b)| (a.page, b.page)));
    }
    anchors.push((from_n, to_n));
    let page = page.min(from_n.saturating_sub(1));
    // page 所在的区间：起点是不晚于 page 的最后一页锚点（同一页有几个标题时取第一个，
    // 那一页的开头就是它），终点是之后第一个更靠后的锚点
    let f0 = anchors
        .iter()
        .map(|a| a.0)
        .filter(|&f| f <= page)
        .max()
        .unwrap_or(0);
    let i = anchors.iter().position(|a| a.0 == f0).unwrap_or(0);
    let t0 = anchors[i].1;
    let (f1, t1) = anchors[i..]
        .iter()
        .copied()
        .find(|a| a.0 > f0)
        .unwrap_or((from_n, to_n));
    let t1 = t1.max(t0 + 1);
    let mapped = t0 + (page - f0) * (t1 - t0) / (f1 - f0).max(1);
    mapped.min(t1 - 1).min(to_n - 1)
}

fn set_dir(dir: &Path, rot: Rotation) -> PathBuf {
    match rot {
        Rotation::Portrait => dir.to_path_buf(),
        Rotation::Clockwise => dir.join(LAND_DIR),
    }
}

fn name(rot: Rotation) -> &'static str {
    match rot {
        Rotation::Portrait => "竖屏",
        Rotation::Clockwise => "横屏",
    }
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

/// 缩略图和横屏页面都放在子目录里，[`page_files`] 只看一层，不会把它们当成竖屏的页面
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

    const P: Rotation = Rotation::Portrait;
    const L: Rotation = Rotation::Clockwise;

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
                &[],
            )
            .unwrap();
        let (b, _) = store
            .save(&meta("第二份", None), &[b"x".to_vec()], &[])
            .unwrap();
        let docs = store.list().unwrap();
        assert_eq!(
            docs.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(),
            [b.as_str(), a.as_str()],
            "没读过的，新推送的在前"
        );
        assert_eq!((docs[1].pages, docs[1].read), (3, 0));

        store.set_read(&a, P, 2).unwrap();
        let (m, pages, read) = store.load(&a, P).unwrap();
        assert_eq!((m.title.as_str(), pages.len(), read), ("第一份", 3, 2));
        assert_eq!(fs::read(&pages[2]).unwrap(), b"3");
        // 刚读过的排到最前（同一秒推送和读时按 id）
        let doc = store
            .list()
            .unwrap()
            .into_iter()
            .find(|d| d.id == a)
            .unwrap();
        assert_eq!(doc.read, 2);

        // 记录的页超出范围（文档被替换过）时夹到最后一页
        store.set_read(&a, P, 99).unwrap();
        assert_eq!(store.load(&a, P).unwrap().2, 2);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn same_key_replaces_older() {
        let (dir, store) = temp_store("key");
        let (old, _) = store
            .save(&meta("昨天的天气", Some("weather")), &[b"1".to_vec()], &[])
            .unwrap();
        let (other, _) = store
            .save(&meta("别的", None), &[b"1".to_vec()], &[])
            .unwrap();
        let (new, replaced) = store
            .save(&meta("今天的天气", Some("weather")), &[b"1".to_vec()], &[])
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
        let (old, _) = store.save(&meta("a", Some("k")), &pages(10), &[]).unwrap();
        store.set_read(&old, P, 9).unwrap();
        let (new, _) = store.save(&meta("a", Some("k")), &pages(4), &[]).unwrap();
        assert_eq!(store.load(&new, P).unwrap().2, 3);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn thumbs_are_cached_without_becoming_pages() {
        let (dir, store) = temp_store("thumbs");
        let (id, _) = store
            .save(&meta("a", None), &[b"1".to_vec(), b"2".to_vec()], &[])
            .unwrap();
        assert_eq!(store.thumb(&id, P, 1), None);
        store.save_thumb(&id, P, 1, b"t").unwrap();
        assert_eq!(store.thumb(&id, P, 1).as_deref(), Some(&b"t"[..]));
        assert_eq!(store.load(&id, P).unwrap().1.len(), 2, "缩略图不算页面");
        assert_eq!(store.thumb("../x", P, 0), None);
        assert_eq!(store.page(&id, P, 1).unwrap(), b"2");
        assert_eq!(store.page_count(&id, P).unwrap(), 2);
        // 没有横屏页面：不会凭空建出 land/
        assert!(!store.has_land(&id));
        assert!(store.save_thumb(&id, L, 0, b"t").is_err());
        assert!(store.load(&id, L).is_err());
        // 文档删掉以后再写缩略图：失败，且不会把文档目录建回来
        store.remove(&id).unwrap();
        assert!(store.save_thumb(&id, P, 0, b"t").is_err());
        assert!(store.list().unwrap().is_empty());
        assert!(
            fs::read_dir(dir.join("docs")).unwrap().next().is_none(),
            "没有留下 .del"
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn landscape_pages_and_reading_position() {
        let (dir, store) = temp_store("land");
        let pages = |n: usize| vec![b"p".to_vec(); n];
        let (id, _) = store
            .save(&meta("a", None), &pages(10), &pages(20))
            .unwrap();
        assert!(store.has_land(&id));
        assert_eq!(store.page_count(&id, P).unwrap(), 10);
        assert_eq!(store.page_count(&id, L).unwrap(), 20);
        assert_eq!(store.list().unwrap()[0].pages, 10, "列表显示竖屏页数");
        // 横屏读到第 9 页（从 0 起）：竖屏打开是第 4 页，列表也按竖屏算
        store.set_read(&id, L, 9).unwrap();
        assert_eq!(store.load(&id, L).unwrap().2, 9);
        assert_eq!(store.load(&id, P).unwrap().2, 4);
        assert_eq!(store.list().unwrap()[0].read, 4);
        store.set_read(&id, P, 4).unwrap();
        assert_eq!(store.load(&id, L).unwrap().2, 8);
        // 打开（touch）不改页码和朝向，来回换算不会漂
        store.set_read(&id, P, 5).unwrap();
        store.touch(&id).unwrap();
        assert_eq!(read_mark(&dir.join("docs").join(&id)).page, 5);
        assert_eq!(store.read(&id, L).unwrap(), 10);
        assert_eq!(store.read(&id, P).unwrap(), 5);
        store.save_thumb(&id, L, 0, b"t").unwrap();
        assert_eq!(store.thumb(&id, L, 0).as_deref(), Some(&b"t"[..]));
        assert_eq!(store.thumb(&id, P, 0), None);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn list_puts_recently_read_first() {
        let (dir, store) = temp_store("recent");
        let (a, _) = store.save(&meta("a", None), &[b"1".to_vec()], &[]).unwrap();
        let (b, _) = store.save(&meta("b", None), &[b"1".to_vec()], &[]).unwrap();
        let ids = || -> Vec<String> { store.list().unwrap().into_iter().map(|d| d.id).collect() };
        assert_eq!(
            ids(),
            [b.clone(), a.clone()],
            "没读过的按推送时刻，新的在前"
        );
        let later = store.list().unwrap()[0].time + 60;
        let mark = |page, time| Mark { page, rot: P, time };
        write_mark(&dir.join("docs").join(&a), mark(0, later)).unwrap();
        assert_eq!(ids(), [a.clone(), b.clone()], "刚读过的排到最前");
        assert_eq!(store.list().unwrap()[0].last, later);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn page_txt_reads_old_and_new_formats() {
        assert_eq!(
            parse_mark("7"),
            Mark {
                page: 7,
                rot: P,
                time: 0
            }
        );
        assert_eq!(
            parse_mark("7 land\n"),
            Mark {
                page: 7,
                rot: L,
                time: 0
            }
        );
        assert_eq!(
            parse_mark("7 portrait 1797172416"),
            Mark {
                page: 7,
                rot: P,
                time: 1797172416
            }
        );
        assert_eq!(
            parse_mark(""),
            Mark {
                page: 0,
                rot: P,
                time: 0
            }
        );
    }

    #[test]
    fn map_page_anchors_on_sections() {
        let h = |page| Heading {
            level: 1,
            title: String::new(),
            page,
        };
        // 竖屏 10 页，第 2 节从第 6 页开始；横屏 30 页，第 2 节从第 12 页开始
        let p = [h(0), h(6)];
        let l = [h(0), h(12)];
        assert_eq!(map_page(6, (&p, 10), (&l, 30)), 12, "节的开头对节的开头");
        assert_eq!(map_page(5, (&p, 10), (&l, 30)), 10, "第 1 节读了 5/6");
        assert_eq!(map_page(8, (&p, 10), (&l, 30)), 21, "第 2 节读了一半");
        assert_eq!(map_page(9, (&p, 10), (&l, 30)), 25);
        assert_eq!(map_page(12, (&l, 30), (&p, 10)), 6);
        assert_eq!(map_page(29, (&l, 30), (&p, 10)), 9);
        // 没有目录或对不上：按全文比例
        assert_eq!(map_page(5, (&[], 10), (&[], 30)), 15);
        assert_eq!(map_page(5, (&p, 10), (&[], 30)), 15);
        // 同一页开始好几个标题、越界、空文档
        let p2 = [h(0), h(3), h(3)];
        let l2 = [h(0), h(4), h(5)];
        assert_eq!(map_page(3, (&p2, 6), (&l2, 9)), 4);
        assert_eq!(map_page(99, (&p, 10), (&l, 30)), 25, "按最后一页的开头算");
        assert_eq!(map_page(0, (&p, 10), (&l, 0)), 0);
        for page in 0..10 {
            let m = map_page(page, (&p, 10), (&l, 30));
            assert!(m < 30);
            assert!(map_page(page + 1, (&p, 10), (&l, 30)) >= m, "单调");
        }
    }

    #[test]
    fn remove_rejects_paths_outside_store() {
        let (dir, store) = temp_store("rm");
        let (a, _) = store.save(&meta("a", None), &[b"1".to_vec()], &[]).unwrap();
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
