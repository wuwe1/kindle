# 调研：别人的方案、救砖、换系统（2026-12-04）

标注：〔源码〕读过代码；〔文档〕README/wiki；〔论坛〕社区说法未核实；〔实测〕本机验证过。

## 别人怎么把 Kindle 当专用显示器

| 项目 | 停原生界面 | 画屏 | 备注 |
|---|---|---|---|
| [KOReader](https://github.com/koreader/koreader/blob/master/platform/kindle/koreader.sh) | `stop lab126_gui`，前后 `trap "" TERM`（framework 停止时会给发起者发 SIGTERM）；另停 `stored webreader kfxreader…` 省内存；用 `com.lab126.kaf frameworkStarted=1` 冒充 framework，让 powerd 正常工作 | 自己的 mxcfb | 〔源码〕 |
| [cyancity/kindle-gadget](https://github.com/cyancity/kindle-gadget) | — | FBInk | **同为 KOA3 + SpiderCat**：PC 把 HTML 渲染成 PNG，SSH 推到设备，守护进程刷屏。和我们几乎一样，设计文档值得对照 〔文档〕 |
| [TRMNL Kindle](https://github.com/usetrmnl/trmnl-kindle) | `stop framework` / `stop lab126_gui` | eips | 拉取模式，RTC 定时唤醒 〔源码〕 |
| [kindle-dash](https://github.com/pascalw/kindle-dash) | `/etc/init.d/framework stop`（老机型） | eips | 拉取模式；K4NT 一次充电约 30 天 〔源码/issue〕 |
| [FBInk](https://github.com/NiLuJe/FBInk) | — | 全系 Kindle mxcfb | 成熟的刷屏库；设备上 `/mnt/us/libkh/bin/fbink` 就是它 |

几乎所有人都用**拉取模式**（设备定时醒来去取内容），因为设备挂起后收不到推送。没找到“设备开 HTTP 端口等电脑推”的现成项目。

## 信息屏 / 推送屏都做哪些功能（2026-12-04）

〔文档〕为主，链接是出处。✓ 官方支持，○ 间接或要自己拼。

| 功能 | TRMNL | kindle-dash 类 | HA + Kindle | Visionect/Joan | reMarkable/Boox | KOReader 插件 | AI/开发者屏 |
|---|---|---|---|---|---|---|---|
| 日历 / 天气 / 待办 | ✓ | 天气 ✓ | ✓ | 日历 ✓ | – | – | ✓ |
| RSS / 稍后读 | ✓ | – | – | – | ✓ | ✓ | – |
| 仪表盘拼版 | ✓ | ✓ | ✓ | ✓ | – | – | ✓ |
| 即时通知 | ○ | – | ○ | ✓ | ○ | – | ✓ |
| 触摸回传 / 交互 | ○ 按键 | – | ✓ | ✓ | ✓ | ✓ | ○ |
| 多页阅读 | ○ | – | – | – | ✓ | ✓ | ○ |
| 设备状态回报 | ✓ | – | ✓ | ✓ | – | – | – |
| 屏幕截图回传 | – | – | – | – | – | ✓ | – |
| 接入 AI（MCP/LLM） | ✓ | – | – | – | – | ✓ | ✓ |

- **TRMNL**：设备定时拉服务器渲染好的 PNG，每次请求都带电压、充电状态、RSSI，由服务器决定下次刷新间隔；插件生态大（日历、待办、RSS、GitHub、HA）；私有插件可以用 webhook 推数据；有官方 MCP 服务器（改模板、推图、看设备日志）；按键切到下一屏。[how-it-works](https://docs.trmnl.com/go/how-it-works)、[webhooks](https://docs.trmnl.com/go/private-plugins/webhooks)、[MCP](https://help.trmnl.com/en/articles/17432548-mcp-server)、[KOReader 插件](https://github.com/usetrmnl/trmnl-koreader)
- **lovelace-kindle-screensaver**（HA）：Chromium 截图转灰度 PNG；用 ETag/304，画面没变就不重刷；电量通过 webhook 回报。[README](https://github.com/sibbl/hass-lovelace-kindle-screensaver)
- **Visionect**：服务器为每台设备跑一个 WebKit 会话，页面变化时推图；局部刷新；断线时显示自定义图片。[docs](https://docs.visionect.com/TechnicalDocumentation/AppDevelopment/basics.html)
- **KOReader**：Wallabag、News downloader（RSS）、Calibre 无线连接、SSH；HTTP inspector 能截屏、注入手势，但**没有鉴权**；qrclipboard 把文本生成二维码；assistant.koplugin 选中文字后向 LLM 提问。[plugins](https://github.com/koreader/koreader/tree/master/plugins)
- **Kindle Side Card**：越狱 Kindle 上的状态卡片（待办、日历、PR 队列、AI 用量），AI 通过 `POST /widget` 更新数据，Kindle 端拉取；KUAL 菜单翻页。和我们最接近。[repo](https://github.com/perduewu-ops/kindle-side-card)
- **Claude-code-E-ink-Display**：Claude Code skill，通过蓝牙把任务完成通知推到 4.2 寸屏。[repo](https://github.com/XIAOEEN/Claude-code-E-ink-Display)；**Dot MCP**：`send_text`（标题、正文、链接）加上 `refreshNow`，决定是否立刻打断显示。[glama](https://glama.ai/mcp/servers/@Lakphy/mindreset-dot-mcp/tree/fd3a03ced7faeca9e240b3289e2dfb6110184189)
- 已停或收费：Pocket 2025-07-08 停服；Instapaper 推送到 Kindle 2026-02 起要会员。

## 电源管理

- **交给 powerd 挂起**（KOReader，〔源码〕[powerd.lua](https://github.com/koreader/koreader/blob/master/frontend/device/kindle/powerd.lua)）：`lipc-set-prop -i com.lab126.powerd powerButton 1` 发起；`lipc-wait-event` 监听 `readyToSuspend` 等事件；只有在 `readyToSuspend` 时能写 `rtcWakeup <秒>`。
- **绕过 powerd**：写 `/sys/class/rtc/rtcN/wakealarm` 再 `echo mem > /sys/power/state`。PW3 5.16 上有人连续 12 轮成功（需先停 lab126_gui）〔issue〕；**KOA3 上 kindle-gadget 没停 framework 时失败，闹钟和电源键都唤不醒，只能强制重启**〔文档〕。
- KOA3 的 RTC：rtc0/rtc1 = max77796，rtc2 = SNVS 〔实测〕。
- 唤醒后重连 Wi‑Fi：`lipc-set-prop com.lab126.cmd ensureConnection wifi:<essid>`，轮询 `com.lab126.wifid cmState` 到 `CONNECTED` 〔源码〕。

## 开机自启

- **越狱自带钩子** 〔实测〕：`/etc/upstart/kmc.conf`（SpiderCat/jb.sh 安装）在 `framework_ready` 时于 pre-start **同步**执行 `/mnt/us/emergency.sh`。不改 rootfs，删文件即撤销。注意：必须立刻把工作 `setsid … &` 放到后台并返回，否则卡住开机；它 `stop on stopping framework`。
- 在 `/etc/upstart/` 自加 job：社区常用；参考 [Jobman recovery](https://github.com/KindleTweaks/Jobman/blob/main/companion/dist/jobman/jobman_recovery.conf)（`set +e`、计数器、开关文件）。
- Scriptlets（`/mnt/us/documents/*.sh`）要手动点，不会开机运行 〔文档〕。

## 变砖与恢复

- **软砖**（rootfs/upstart 配置坏，内核和 initramfs 好）：把对应型号的官方固件 `.bin` 放到 USB 存储根目录重启，整个重写 rootfs；**会去掉越狱** 〔文档〕[kindlemodding](https://kindlemodding.org/jailbreaking/faq/recovering-from-a-reset.html)。
- lab126_gui 连续异常重启会进入“Repair Needed”客服页（计数器 `/var/local/upstart/lab126_gui.restarts`）〔论坛〕。只用 `stop` 停界面不算异常（upstart 文档：stop(8) 以外的停止才算异常）。
- **硬砖**（bootloader/内核分区坏）：KOA3 **没有公开可用的救法**——串口焊盘位置未公开、未知的 SDP 进入方法，i.MX7 Kindle 开了 HAB 安全启动，只接受签名镜像 〔论坛〕。
- 结论：**绝不碰块设备**（不 `dd` mmcblk、不碰 U-Boot/内核分区）；不要 `stop lab126`（会带走 usbnetd/volumd/otaupd）；不要 `kill -9` 界面进程。

## 换系统（NixOS / 主线 Linux）

- 引导链被 HAB + U-Boot `locked command: boot` 锁死（PW4 有证据，KOA3 推断相同）〔论坛〕。
- 主线没有 i.MX7 的 EPDC 驱动（只有 2022 年 i.MX6SL 的 RFC，未合并）；postmarketOS 只支持 Kindle 4（i.MX50，无安全启动）〔文档〕。
- 结论：完整 NixOS / 主线内核**不可行**（多人年级别的研究项目）。可行且我们已在做的是：**原厂内核 + Nix 交叉编译的 musl 静态程序**放在 /mnt/us。
