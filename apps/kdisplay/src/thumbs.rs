//! 页面网格的缩略图，全部由一个后台线程生成，存进 [`Store`] 的缓存；界面线程只读缓存。
//!
//! 只用一个线程、一次只读一页：连推 27 篇论文时，每篇一个线程、各自把整篇读进内存，
//! 会占掉几百 MB（Kindle 可用约 330 MB）。打开网格时，那一屏缺的页插到队列最前面，
//! 界面每轮检查缓存，生成一张填一张（[`crate::Ui`] 的 `fill_grid`）。
//! 现场生成一张约 220 ms；后台线程跑在另一个核上，约 130 ms 一张（2026-12-13 实测）。

use std::collections::VecDeque;
use std::io;
use std::ops::Range;
use std::sync::mpsc;
use std::thread;
use std::time::Instant;

use eink::image::{decode_png_gray, encode_png_gray, fit_down};
use eink::Rotation;

use crate::grid;
use crate::store::Store;

enum Job {
    /// 排到队尾：这篇这个朝向缺的全部生成
    Doc(String, Rotation),
    /// 插到最前：网格正显示这几页
    First(String, Rotation, Range<usize>),
}

pub struct Thumbs {
    tx: mpsc::Sender<Job>,
}

impl Thumbs {
    pub fn start(store: Store) -> Self {
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || worker(&store, &rx));
        Self { tx }
    }

    pub fn queue(&self, id: &str, rot: Rotation) {
        let _ = self.tx.send(Job::Doc(id.to_owned(), rot));
    }

    pub fn first(&self, id: &str, rot: Rotation, pages: Range<usize>) {
        let _ = self.tx.send(Job::First(id.to_owned(), rot, pages));
    }
}

struct Task {
    id: String,
    rot: Rotation,
    pages: VecDeque<usize>,
    made: usize,
    started: Instant,
    /// 整篇的任务做完记一行日志；插队的不记
    whole: bool,
}

fn worker(store: &Store, rx: &mpsc::Receiver<Job>) {
    // Linux 上 setpriority(PRIO_PROCESS, 0) 只作用于调用它的线程：不拖慢翻页
    // SAFETY: 只改本线程的 nice 值
    unsafe { libc::setpriority(libc::PRIO_PROCESS as _, 0, 10) };
    let mut queue: VecDeque<Task> = VecDeque::new();
    loop {
        // 每做一页就收一次新任务，插队的能马上排到前面；没活时阻塞等
        let waited = if queue.is_empty() {
            match rx.recv() {
                Ok(job) => Some(job),
                Err(_) => return,
            }
        } else {
            None
        };
        for job in waited.into_iter().chain(rx.try_iter()) {
            let task = |id: String, rot, pages: VecDeque<usize>, whole| Task {
                id,
                rot,
                pages,
                made: 0,
                started: Instant::now(),
                whole,
            };
            match job {
                Job::Doc(id, rot) => match store.page_count(&id, rot) {
                    Ok(n) => queue.push_back(task(id, rot, (0..n).collect(), true)),
                    Err(e) => log!("缩略图：{id} {e}"),
                },
                Job::First(id, rot, pages) => {
                    queue.push_front(task(id, rot, pages.collect(), false))
                }
            }
        }
        let Some(task) = queue.front_mut() else {
            continue;
        };
        let Some(p) = task.pages.pop_front() else {
            if task.whole && task.made > 0 {
                log!(
                    "后台生成 {} 的 {} 张{:?}缩略图，用时 {:?}",
                    task.id,
                    task.made,
                    task.rot,
                    task.started.elapsed()
                );
            }
            queue.pop_front();
            continue;
        };
        if store.thumb(&task.id, task.rot, p).is_some() {
            continue;
        }
        match make(store, &task.id, task.rot, p) {
            Ok(()) => task.made += 1,
            Err(e) => {
                // 多半是文档在生成途中被删或被同 key 替换了：放弃这篇剩下的页
                log!("缩略图：{} 第 {} 页 {e}，跳过这篇", task.id, p + 1);
                let id = task.id.clone();
                queue.retain(|t| t.id != id);
            }
        }
    }
}

fn make(store: &Store, id: &str, rot: Rotation, page: usize) -> io::Result<()> {
    let img = decode_png_gray(&store.page(id, rot, page)?)?;
    let l = grid::layout(rot);
    let thumb = fit_down(&img, l.thumb_w, l.thumb_h);
    store.save_thumb(id, rot, page, &encode_png_gray(&thumb)?)
}
