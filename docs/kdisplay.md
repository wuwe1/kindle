# kindle / kdisplay：把内容推到 Kindle 上看

**安装**：`nix profile add git+https://github.com/wuwe1/kindle#kindle`，更新用 `nix profile upgrade kindle`。**用法**：`kindle --help`，`kindle help <子命令>` 看单个命令。子命令、参数和说明都从代码生成，这里不重复。

想让 AI agent（如 Claude Code）会用它，在项目的 CLAUDE.md 或 AGENTS.md 里加一行：

```
要给人看的文档、论文、PDF、图片，用 `kindle push 文件` 推到 Kindle，用法见 `kindle --help`。
```

代码里的说明（只在那里写一份）：

| 内容 | 位置 |
|---|---|
| Mac 和 Kindle 之间的约定、转发给 Kindle 的命令 | `crates/kindle-api/src/lib.rs` |
| 排版：Markdown、HTML、Typst、PDF、图片 → 页面；论文的特殊处理 | `apps/kindle/src/render.rs`、`apps/kindle/share/` |
| Kindle 端：交互、自动休眠 / 存储 / 前光、电量等 | `apps/kdisplay/src/main.rs` / `store.rs` / `device.rs` |
| 首页 / 前光调节面板 | `apps/kdisplay/src/home.rs` / `light_panel.rs` |
| 设备上有哪些底层能力 | `kindle caps`（现查，`lipc-probe -a` 的原始输出） |

## 设计决定

- **排版在 Mac 上做，Kindle 只收页面**（每页一张 4 位灰度 PNG）。新的内容种类只改 Mac 端；推送者也可以自己把内容转成 Markdown 或 Typst，用管道交给 `kindle push -`。Typst 能做表格、图表和版面，够做仪表盘。
- **命令只定义一次**（2026-12-13）：`kindle-api` 里的 `Remote` enum 同时是 CLI 的子命令（clap）、线上格式（serde）和 `--help`。加一个能力：加一个变体，kdisplay 的 `match` 里加一个分支（漏写编译不过）。
- **一个 `POST /rpc`，不做 REST 资源路径**：只有我们自己一个客户端，“只有一处定义”比资源化的路径重要。
- **版本号**：两端分开部署，版本不同时 kdisplay 返回 409，并说明该更新哪一边。
- **从底层能力里筛选后开放**（2026-12-13 用 `lipc-probe -a` 盘点）。不开放的：`preventScreenSaver` 等由 kdisplay 管理的设置（外部改了会和休眠逻辑打架）、Wi‑Fi 和蓝牙配置、`executeDebugCommand`、系统时间（等于把整台设备交给网络上的调用者）。
- **推送记录只存在 Kindle 上**，Mac 不另外记：两份迟早对不上。
- **界面风格参照博朗和 Teenage Engineering 的仪器设计**（2026-12-13）：小号英文大写标签加大号数字、严格栅格、实心黑块只表示“当前状态”。TE 官网用的是 Univers 定制版，只用 Thin 和 Light 两档（从其 CSS 的 `@font-face` 看到），商业字体不能放进仓库，所以数字和字母用 IBM Plex（`assets/fonts/`，SIL OFL），汉字回退到系统华文黑体（`eink::text::Font::fallback`）。候选字体里 Inter 的数字默认不等宽（要 OpenType `tnum`，我们的渲染器不做 shaping），时钟换数字会跳，所以不用。
- **目录**（2026-12-13，src/toc.rs）：排版时生成，随推送存进 `DocMeta::outline`。Markdown、HTML、Typst 由模板在每个标题处记下所在页（`share/kindle.typ` 的 `<kindle-outline>`），排完用 `typst eval` 读出；compile 和 eval 必须用同样的 `--input`，否则分页不同、页码对不上。PDF 读自带的书签（`qpdf --json=2 --json-key=outlines`）。图片和旧文档没有目录。`kindle preview` 会打印目录，方便检查。
- **导航屏**（src/nav.rs）：阅读时点 header 中间打开，顶栏两个标签 `CONTENTS`（目录）和 `PAGES`（页面网格），记住上次用的那个；没有目录的文档只有网格。目录一屏 20 行（横屏 14 行），子级缩进，正在读的那一节左边有黑条，点一行跳到那一页；网格里一节开始的那页，页码后跟节名。
- **页面网格**（2026-12-13，src/grid.rs）：一屏 4×4 张缩略图（横屏 5×4），当前页加粗黑框；左右滑动或按翻页键翻屏，点缩略图跳页，点底部分段条（一段一屏）直接到那一屏，‹ BACK 回到正在读的页。不用侧边栏：屏幕只有 1264 像素宽，竖排一列缩略图窄到看不出内容。缩略图在推送后、打开文档时由后台线程生成（nice 10），缓存在文档目录的 `thumbs/`；现场生成一屏要 3.5 秒，后台用双核约 0.13 秒一张。
- **横屏阅读**（2026-12-13）：阅读页 header 右端的 `ROTATE` 切换横竖屏，设定存在 `settings.json` 的 `landscape`，之后打开的文档都用它；首页、休眠画面始终竖屏（首页是仪表盘，横过来要另做一套版面）。横屏是设备顺时针转 90 度、翻页键在下边，右边那个键是下一页（不跟竖屏的翻页键设定走）。
  - **两套排版**：推送时 `kindle` 按竖屏（1264×1616）和横屏（1680×1200）各排一套，横屏的放在 tar 包和文档目录的 `land/` 下，目录也各有一份（`DocMeta::outline_land`）。不在 Kindle 上旋转竖屏页面：缩放后字更小。Markdown 等重新排版；PDF 每页按屏幕宽度放大，高出一屏就切成几屏，相邻两屏有重叠，最后一屏贴着页底（render.rs 的 `pdf_land_body`），书签页码换成那一页的第一屏。推送时间约多一倍（一篇 70 页的 Markdown 论文：约 25 秒 → 53 秒）。2026-12-13 之前推送的文档只有竖屏，header 上没有 `ROTATE`。
  - **旋转在 framebuffer 里做**（`eink::Rotation`）：画图、刷新、截屏都用当前朝向的逻辑坐标，触摸坐标由 `Framebuffer::to_logical` 换算，上层的版面只看 `fb.width`/`fb.height`。导航屏的版面由 `nav::Frame` 按朝向算出：目录一屏 14 行，网格 5×4、缩略图 280×200，缓存在 `land/thumbs/`。
  - **换朝向时停在同一处**：`page.txt` 记下在哪种朝向读到哪页（横屏时是 `12 land`），用另一种朝向打开时换算（store.rs 的 `map_page`）：两套目录的第 i 个标题是同一处，先找到所在的那一节，再按在节内读到的比例换算；没有目录时按全文比例。首页列表的 `READ` 按竖屏页码显示。
- **首页列表按最近读的排序**（2026-12-13）：最近打开、翻页或推送的在前，正在读的几篇总在第一页；不按来源分组。读的时刻记在 `page.txt`（store.rs），空间不够时也从最久没读的开始删。
- **在 Kindle 上删除**：首页长按一行，这一行换成 `CANCEL` 和带框的 `DELETE`，点 `DELETE` 才删，点别处取消。长按别处仍是整屏全刷。Mac 上用 `kindle rm`。
- **翻到哪页读哪页**：打开文档只列出各页文件，不把整篇读进内存。整篇读入时打开要 0.6–1.2 秒且随页数增长，SAM 2（竖屏 165 页、横屏 191 页）的文档目录共 47 MB，Kindle 可用内存约 330 MB。改成按页读后，打开任何文档都约 0.72 秒（SAM 2 从 1.12 秒降下来，剩下的是解码一页和全刷）。
- **滑动**：手指移动超过 120 像素（约 10 mm）算滑动，不论按了多久。往左滑是下一页，往右滑是上一页，阅读页、首页列表、网格都一样；竖着滑不做任何事。
- **推网址**（2026-12-13，apps/kindle/src/web.rs）：curl 下载，按 Content-Type 分流。网页由 trafilatura 提取正文转 Markdown，PDF、图片走原流程；arXiv 摘要页换成论文 PDF。默认 key 是网址，再推同一个网址会替换。trafilatura 自带的下载不用：它的 SSRF 保护拒绝内网地址，而 fake-IP 模式的代理会把所有域名解析到 198.18.0.0/15。要登录、付费墙、靠 JavaScript 渲染的页面不支持，先在浏览器里存成 PDF。
- **英文文档用 Source Sans 3 打头**（2026-12-13，share/kindle.typ）：Noto Sans CJK 的英文引号、撇号是全角，英文里会排成 `didn ’t`。按汉字和拉丁字母的比例判断文档语言（render.rs 的 `detect_lang`），英文文档字体换成 Source Sans 3 打头，字样不变（Noto Sans CJK 的英文字形就来自 Source Sans）。
- **同 key 替换时按比例接上阅读进度**：重新排版后页数会变，新版从读过的比例处继续；正在读的那份被替换时，直接换成新版。
- **说明文字贴着控件，不写成句子**（2026-12-13）：首页右边缘正对两个实体翻页键印 `NEXT`/`PREV`（像机身丝印），点它对调上下键。阅读页顶部常驻 header：`‹ HOME`、标题、页码、时间和阅读进度条，取代原来看不见的“长按屏幕回首页”（看不见的手势容易被理解成长按翻页键）。页面按 `kindle_api::PAGE_H`（屏幕减 header）排版，页码不再印在页面上。翻页键设定存在 `settings.json`，也可以用 `kindle keys --next top|bottom` 设。
- **前光调节平时收起**：首页状态行末尾的“前光”点开面板，亮度和色温各 13 格（0、2、…、24），点哪格就设到哪档，不用 + − 连点。
- **空闲 15 分钟自动休眠**：醒着约 100 mA，挂起几乎不耗电（实测见 docs/power.md）。代价是休眠时推不上，按电源键唤醒后再推。定时醒来取推送暂不做（2026-12-13 决定）。

## 部署（Kindle）

```sh
nix develop -c scripts/deploy.sh kdisplay     # 交叉编译、推送、重启（scripts/kindle/restart-kdisplay.sh）
# 第一次要放 token：
printf '%s\n' "$KINDLE_TOKEN" | ssh kindle-wifi 'umask 077; cat > /mnt/us/kindle-dev/kdisplay.token'
```

Mac 上的配置 `~/.config/kindle/env`（权限 600，不进仓库）：`KINDLE_HOST`、`KINDLE_TOKEN`，可选 `KINDLE_PORT`。

不要手动拼“停掉再启动”的命令：kdisplay.sh 同时只能运行一份（锁），停和启之间要等锁释放。手动拼时出过两次错，所以只用 `restart-kdisplay.sh`。

## 已知限制

- HTTP 是明文，只靠 token 鉴权，只适合在自己的局域网用。token 存在 `/mnt/us`（FAT），设备上任何进程都能读。
- 休眠期间推送和 SSH 都连不上（docs/power.md）。
- Kindle 的 Wi‑Fi IP 由 DHCP 分配，可能变化；变了要改 `KINDLE_HOST`（建议在路由器上做 DHCP 保留）。
- 开启 USB 网络时 Wi‑Fi 不会连接（实测 `cmState=PENDING`），两种模式只能二选一。
- 固件防火墙默认丢弃 Wi‑Fi 上的入站连接；`kdisplay.sh` 启动时用 `allow-port.sh` 放行 8266（只在内存里，每次启动重新放行）。
- PDF 按页整页缩放，A4 页面在 7 寸屏上字偏小（还没做裁白边）。

## 实测记录

- **kinput 注入的触摸绕过触摸控制器**：控制器被锁住（休眠时）也照样能注入，所以注入测试通过不代表人能点。注入前先确认 `lipc-get-prop com.lab126.powerd state` 是 `active`（2026-12-13：注入全部通过，人却点不动）。
- 2026-12-04：翻页、点击、长按回首页（用 `kinput` 注入，不需要人），包括在同一个 x 上连续点击（曾经的 bug，见 docs/device.md）。
- 2026-12-13：页面网格，用 `kinput` 注入：点 header 打开、左右滑动翻屏、点分段条换屏、点缩略图跳页、‹ BACK 回到读的页；后台生成一篇 165 页论文的 128 张缩略图用 17 秒，之后打开网格不再现场生成。休眠/唤醒的自测见 docs/power.md。
- 2026-12-13：`kindle` 的 status、ls、push（Markdown、stdin、PDF）、`--key` 替换、`--quiet`、rm、light、screen、home、caps 全部在设备上跑通；27 篇 Markdown 格式的论文重新渲染，26 篇无警告，剩下 1 处是源文件本身的错误；行内公式里 `$` 的问题已修（`render.rs` 的 `protect_inline_math`）。
