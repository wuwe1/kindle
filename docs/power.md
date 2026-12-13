# 电源键休眠（没有原生界面时）

## 结论

按电源键、15 分钟没有操作、或 `kindle sleep` → 显示休眠画面（壁纸或“休眠中”）→ 挂起（suspend-to-RAM）；再按电源键唤醒，整屏重画。
休眠期间 Wi‑Fi 断开，**推送和 SSH 都连不上**，由人按电源键唤醒（2026-12-04 决定不做定时唤醒，2026-12-13 看过耗电数据后维持）。

## 耗电（2026-12-13 实测）

电流读自电池电量计 `/sys/class/power_supply/max77796-battery/current_now`，每秒一次、取 30 秒平均。电池 1136 mAh。

| 状态 | 电流 | 满电约 |
|---|---|---|
| 醒着，前光 18/24 | 100 mA | 11 小时 |
| 醒着，前光关 | 82 mA | 14 小时 |
| 挂起 | 12-04 挂起 19 小时，电量 73% → 73% | 几乎不耗电 |

- 醒着的 82 mA 里 Wi‑Fi 和其余部分各占多少没有测；Wi‑Fi 省电模式已经开着（`iw dev wlan0 get power_save`）。kdisplay 自己几乎不占 CPU（48 分钟 3.4 秒）。
- 所以省电靠多挂起：kdisplay 空闲 15 分钟自动休眠（`IDLE_SLEEP`），白天可以 `kindle light 0` 关前光。
- powerd 挂起到内存一小时后会转成挂起到磁盘（日志里的 `suspending "disk"`）。

## 为什么要额外做事

挂起由 Amazon 的 `powerd` 负责，它按以下条件决定理不理电源键（都从 `/var/log/messages` 和实验中确认）：

1. `preventScreenSaver=1` 时忽略电源键。kdisplay 平时必须设为 1，否则 10 分钟（`screenSaverTimeout=600`）后自动休眠，收不到推送。
2. 每次处理电源键时，按**整数**读 `com.lab126.kaf` 的 `frameworkStarted`（日志里是 `getframeworkStartedInt`）。读不到或类型不对，就记录 `Splash screen is on. Ignoring power button`。这个属性本来由原生界面（framework）发布，停掉 `lab126_gui` 后就没了。
3. 启动画面标志靠 `com.lab126.hal` 的 `bootSplashCleanup` 事件清除。原本由 `framework_setup.conf` 在开机时发。

键名来自 `kdb`：`system/daemon/powerd/KAF_NAME`、`KAF_FRAMEWORK_STARTED`、`BOOT_SPLASH_CLEANUP_EVENT`。

## 怎么做的

| 环节 | 实现 |
|---|---|
| 发布 `frameworkStarted=1`（整数） | `tools/kaf/kaf.c`：dlopen 设备上的 `liblipc.so.1`，`LipcOpen("com.lab126.kaf")` + `LipcRegisterIntProperty`。KOReader 做的是同一件事 |
| 清除启动画面标志 | `kdisplay.sh`：`lipc-send-event -r 5 com.lab126.hal bootSplashCleanup` |
| 不让 Amazon 画屏保 | `kdisplay.sh`：`lipc-set-prop com.lab126.blanket unload screensaver`（不卸载的话，它画带日期时间的屏保，醒来时还会把屏幕清空，实测） |
| 电源键 → 休眠 | `apps/kdisplay/src/power.rs`：powerd 忽略电源键时 hal 仍发 `powerButtonPressed`；kdisplay 收到后画休眠画面，设 `preventScreenSaver 0`，再写 `powerButton 1`，让 powerd 走正常流程 |
| 唤醒 | powerd 发 `outOfScreenSaver` → `preventScreenSaver 1`，整屏重画 |
| 启动时在休眠 | `power::wake_if_asleep`：插着电时 powerd 停在 `screenSaver` 不挂起，Wi‑Fi 仍连着，部署会在这时重启 kdisplay；触摸屏是锁着的，画出来的页面点不动（2026-12-13）。启动时 state 不是 `active` 就 `lipc-set-prop com.lab126.powerd wakeUp 1` |
| 退出时还原 | `kdisplay.sh` 的 cleanup：杀 kaf（让出名字给真 framework），`blanket load screensaver`，恢复 `preventScreenSaver` |

唤醒用的那一下按键，醒来后也会以 `powerButtonPressed` 发出，和 `outOfScreenSaver` 的先后顺序不定。`power::State` 在醒来 3 秒内忽略按键，否则一醒来就又睡过去。有单元测试覆盖。

休眠期间的触摸和按键都丢弃，进出休眠时丢掉进行中的触摸（原因见 `TouchTracker::cancel` 的注释）。

### kaf 的构建（踩过的坑）

zig 编出的程序只要引用 glibc 的数据对象（如 `stderr`，`R_ARM_GLOB_DAT`），在设备上进 `main` 之前就段错误；只调用函数则正常（实测，根因未查明）。
`scripts/build-kaf.sh` 用 `llvm-readelf --dyn-syms` 检查，引用了数据对象就拒绝，并提示改用 `dprintf(2, …)`。

## 实测时间线（2026-12-04，powerd 事件）

```
01:28:11 goingToScreenSaver      屏保（显示休眠画面）
01:29:11 readyToSuspend 10 … 1   倒计时
01:30:09 suspending "mem"        挂起，Wi‑Fi 断开
01:34:35 wakeupFromSuspend 264   按电源键唤醒，挂起了 264 秒
01:34:35 outOfScreenSaver 1
01:34:41 Wi‑Fi CONNECTED         醒来约 6 秒后重连
```

从按键到真正挂起约 2 分钟（powerd 自己的流程）。这段时间内 SSH 还能连，也能用 `lipc-set-prop -i com.lab126.powerd powerButton 1` 远程叫醒（自测就是这样做的，不需要人按键）。

## 日志

`/mnt/us/kindle-dev/kdisplay.log`（超过 1MB 时轮转为 `.log.1`），每行带本地时间：

- 电源事件及处理方式；powerd 的 `readyToSuspend`、`suspending`、`wakeupFromSuspend N`（N 为挂起秒数）、`battLevelChanged`
- 醒来后，以及每 10 分钟一次的心跳：电量、是否充电、可用内存、kdisplay RSS、Wi‑Fi 状态、开机时长
- 每个 HTTP 请求：方法、路径、状态码、耗时，出错时附带原因
- `kdisplay.sh` 记录 kdisplay 的退出码（128+N 表示被信号 N 杀死）

## 来源

- KOReader `platform/kindle`：停掉 framework 后发布 `frameworkStarted`、卸载 blanket 屏保，见 docs/research.md
- openlipc（MIT，https://github.com/Arkq/openlipc）：liblipc 的函数签名
- cyancity/kindle-gadget：同型号上直接 `echo mem > /sys/power/state` 无法唤醒，所以这里交给 powerd，不自己挂起
