# kindle

把一台闲置的 Kindle Oasis 3 越狱，变成可以完全由自己软件控制的电子墨水终端。

## 目标与路线

只接管用户空间，内核和驱动保留 Amazon 原版：

- 停掉 Amazon 的 GUI（`lab126_gui` / `framework`），由自己的程序独占屏幕
- 画屏用 [FBInk](https://github.com/NiLuJe/FBInk)，输入从 evdev（`/dev/input/event*`）读
- Kindle 端只跑一个小守护进程，渲染、数据、AI 这类重活放在 Mac 或服务器上，两边用 HTTP 或 WebSocket 通信

不换内核（mainline Linux / postmarketOS）。原因是墨水屏控制器（EPDC）的驱动和波形文件基本是闭源的，换内核得不偿失。如果以后要做，单独立项。

## 文档

- [docs/device.md](docs/device.md)：设备型号、固件、硬件信息
- [docs/jailbreak.md](docs/jailbreak.md)：越狱方法的选择依据和操作记录
- [docs/ssh.md](docs/ssh.md)：SSH 通道（Jobman）和排障
- [docs/kdisplay.md](docs/kdisplay.md)：**kindle / kdisplay：把内容通过 Wi‑Fi 推到 Kindle 上看**（用法：`nix run .#kindle -- --help`）
- [docs/power.md](docs/power.md)：电源键休眠/唤醒，以及日志里有什么
- [docs/autostart.md](docs/autostart.md)：开机自启和逃生口（按住屏幕 5 秒回原生界面）
- [docs/research.md](docs/research.md)：别人的方案、变砖怎么恢复、为什么不换内核

**风险**：越狱可能违反 Amazon 的使用条款，操作不当可能让设备变砖（救砖方法见 docs/research.md）。后果自负。

## 开发

```sh
nix develop                    # Rust stable + armv7-unknown-linux-musleabihf（rust-lld 链接，见 .cargo/config.toml）
scripts/deploy.sh hello        # 交叉编译 → 通过 ssh 推到 /mnt/us/kindle-dev → 用 run.sh 运行
scripts/shot.sh                # 截取 Kindle 当前屏幕到 shots/<时间>.png（不影响运行中的程序）
```

前提：Wi‑Fi SSH 在跑，`~/.ssh/config` 里有 `Host kindle-wifi`（`KINDLE_SSH` 可改，见 docs/ssh.md）。

### 代码结构

| 路径 | 内容 |
|---|---|
| `crates/eink` | 设备抽象：`fb`（mmap `/dev/fb0`）、`mxcfb`（EPDC 刷新 ioctl，Zelda 平台）、`input`（evdev，按设备名查找并独占）、`text`（ab_glyph 画字，按需解析字形） |
| `apps/hello` | Hello world：显示文字，翻页键计数（局部刷新），点屏幕退出 |
| `apps/evdump` | 打印全部输入设备的原始事件（不独占），用来确认按键和传感器 |
| `apps/fbshot` | 把屏幕可见区导出为灰度 PNG 写到 stdout，只读 |
| `apps/kdisplay` | Kindle 上常驻的显示服务：首页、执行 Mac 发来的请求、翻页、休眠（见 docs/kdisplay.md、docs/power.md） |
| `apps/kinput` | 往真实输入设备注入触摸/按键（`tap`/`hold`/`swipe`/`key`），用于自动化操作和自测 |
| `apps/kindle` | Mac 端命令 `kindle`：排版并推送、管理推送记录、前光、状态；`nix run .#kindle -- --help` |
| `crates/kindle-api` | `kindle` 和 kdisplay 之间的约定，命令只在这里定义一次 |
| `scripts/deploy.sh` | 构建、推送、运行 |
| `tools/kaf` | 冒充原生界面发布 `com.lab126.kaf frameworkStarted=1`，powerd 才处理电源键（docs/power.md）；`scripts/build-kaf.sh` 用 zig 编 |
| `scripts/kindle/stop-native-ui.sh` | 停掉原生界面（`stop lab126_gui`），幂等 |
| `scripts/kindle/run.sh` | 运行独占屏幕的程序（kdisplay 在跑时拒绝）：停原生界面、阻止屏保，退出时恢复 |
| `scripts/kindle/sshd.sh`、`allow-port.sh` | Wi‑Fi SSH（2222，仅公钥）；在固件防火墙上放行端口 |
| `scripts/kindle/autostart.sh`、`scripts/autostart/emergency.sh`、`scripts/install-autostart.sh` | 开机自启：越狱的 kmc.conf 执行 `/mnt/us/emergency.sh` → 后台跑 autostart.sh（见 docs/autostart.md） |
| `scripts/kindle/kdisplay.sh` | kdisplay 的看护脚本：停原生界面、起 kaf、阻止自动休眠、放行端口，退出时还原；同时只能运行一份 |
| `scripts/kindle/restart-kdisplay.sh` | 重启 kdisplay（`scripts/deploy.sh kdisplay` 调用） |
| `scripts/shot.sh` | 构建并推送 fbshot，截屏到本机 |
| `scripts/fill-disk.sh` | 越狱前把存储填满，阻止 OTA |

### 几个关键决定

- **静态 musl**：设备上是 glibc 2.20，太老了；用静态 musl 二进制，不依赖它。
- **EPDC 结构体照抄 FBInk**（`eink/mxcfb-kindle.h`），并在编译期断言大小和 ioctl 编号。KOA3 属于 "Zelda" 平台，结构体是 88 字节。
- **evdev 事件手工按 16 字节解析**：内核是 32 位 `timeval`，但 musl 的 `time_t` 是 64 位，`libc::input_event` 的布局对不上。
- **字体运行时从设备加载**（`/usr/java/lib/fonts/STHeitiMedium.ttf`），这是 Amazon 的字体，不放进仓库。
- **字体库用 ab_glyph，不用 fontdue**：fontdue 加载时会解析全部字形，中文字体会占 250MB 以上，在设备上直接触发 OOM（实测）。
- **内存很紧**：总共 482MB，framework 在跑时约 180MB 可用。应用启动后要打印 RSS 和峰值，见 `apps/hello`。

## 许可证

[MIT](LICENSE)。`assets/fonts/` 里的 IBM Plex 字体是 SIL Open Font License，见 [OFL.txt](assets/fonts/OFL.txt)。
