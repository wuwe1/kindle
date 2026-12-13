# 开机自启与逃生口

## 机制

越狱时安装的 `/etc/upstart/kmc.conf` 会在每次 `framework_ready` 事件时，于 pre-start 里**同步**执行 `/mnt/us/emergency.sh`（已在设备上读过该文件确认）。所以不需要改 rootfs。

```
framework_ready ──▶ kmc.conf ──▶ /mnt/us/emergency.sh（scripts/autostart/emergency.sh）
                                   只做一件事：setsid 后台运行 autostart.sh，立刻返回
                                 ──▶ /mnt/us/kindle-dev/autostart.sh（scripts/kindle/autostart.sh）
                                   1. /var/run/kindle-dev-autostarted 已存在 → 退出（每次开机只跑一次）
                                   2. 起 Wi‑Fi SSH（sshd.sh）
                                   3. 10 秒内检测到翻页键按住 → 退出，保留原生界面
                                   4. exec kdisplay.sh
```

- **为什么要“每次开机只跑一次”**：`framework_ready` 在原生界面每次启动时都会触发，包括从 kdisplay 切回原生界面之后。如果没有这个标记，刚切回去又会被 kdisplay 接管。标记放在 tmpfs（`/var`）上，重启后自动清空。
- **为什么要 setsid**：kmc.conf 是同步执行的，卡住会拖慢开机。另外 kmc 带有 `stop on stopping framework`，kdisplay.sh 一停原生界面，kmc 这个 job 也会跟着停；setsid 让我们的进程脱离它的进程组，不会被一起杀掉。
- **kaf 的 `LipcOpen` 要重试**：刚 `stop lab126_gui` 时，`com.lab126.kaf` 这个名字暂时还被占着。实测第一次失败，几十秒后再试就成功了。

实测（2026-12-04，`reboot`）：执行 reboot 后约 1 分 50 秒 Wi‑Fi SSH 可连；autostart 开始后约 47 秒，kdisplay 显示首页。其中 10 秒是检测翻页键的窗口。

## 逃生口（从易到难）

| 方法 | 效果 | 实测 |
|---|---|---|
| 任何界面**按住屏幕 5 秒再松手** | kdisplay 退出，恢复原生界面（约 1 分钟画出来）；本次开机内不再自启 | ✓ |
| 开机看到原生界面后 10 秒内**按住任一翻页键** | 跳过本次自启 | ✓（注入按键） |
| kdisplay 崩溃或启动中途失败 | kdisplay.sh 自动恢复原生界面 | 启动失败路径 ✓ |
| `scripts/install-autostart.sh --remove`，或 USB 连 Mac 后删掉 Kindle 盘根目录的 `emergency.sh` | 彻底关闭自启 | — |

kdisplay 被 SIGTERM 停掉时（如 `kill $(pidof kdisplay)` 部署新版），**不**恢复原生界面，方便马上重启 kdisplay。

Wi‑Fi SSH 在跳过检测之前就已经启动，所以只要 Wi‑Fi 能连上，总能远程修。

## 安装 / 移除

```sh
scripts/deploy.sh kdisplay --no-run      # 推 autostart.sh 等脚本（kinput 也要在设备上：scripts/deploy.sh kinput --no-run）
scripts/install-autostart.sh             # 装 /mnt/us/emergency.sh；遇到不是本项目的同名文件会拒绝覆盖
scripts/install-autostart.sh --remove
```
