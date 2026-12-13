# 设备

需要硬件参数时：先查这里，再查公开规格；都没有才实测。实测用最准的办法只做一次，结果连同方法写回这里。

| 项目 | 值 | 依据 |
|---|---|---|
| 型号 | Kindle Oasis 3（第 10 代，2019），WiFi 32GB，代号 `KOA3` | USB 序列号前缀 `G000WM` → 设备代码 `0WM`（第 4–6 位）→ kindlemodding 的 `kindles.json` 中对应 `KindleOasis3WiFi32GB` |
| USB 厂商 ID | `0x1949`（Lab126） | `ioreg -p IOUSB -l` |
| 固件 | `5.16.21.0.2` | `/Volumes/Kindle/system/version.txt`：`Kindle 5.16.21.0.2 (430418 001)` |
| USB 模式 | 大容量存储（MS-DOS FAT32），不是 MTP | `diskutil info /Volumes/Kindle` |
| 用户存储 | 27 GiB | `df -h` |

## 物理尺寸

| 项目 | 值 | 依据 |
|---|---|---|
| 机身 | 159 × 141 mm，厚 3.4–8.4 mm（握持边最厚） | 官方规格和评测一致；8.3/8.4 mm 来源不一 |
| 屏幕 | 7 英寸，300 ppi，1264 × 1680 像素 → 显示区约 107.0 × 142.2 mm | 规格；mm 由像素和 ppi 算出 |
| 翻页键位置 | 竖握、按键在右侧时，两键中心正对屏幕 y ≈ **668** 和 **1014** 像素，键长约 **156** 像素（≈ 13 mm） | **没有公开数据**（2026-12-13 查过官方规格、评测、MobileRead wiki）。实测：从正面拍首页照片，用列表分隔线（屏幕 y 已知）换算比例，再量按键。用当时标签的位置验算，误差 ≤ 5 个照片像素。在屏幕边缘对着按键点的办法不准（会点到标签上），不要用 |
| 翻页键的内核名称 | GPIO 20 `Page Back`、GPIO 21 `Page Forward` | `/proc/interrupts` |

## 越狱后实测（2026-12-04，SSH）

| 项目 | 值 | 命令 |
|---|---|---|
| SoC | Freescale/NXP **i.MX7 Dual**（Cortex-A7，`CPU part 0xc07`），带 NEON、VFPv4 | `cat /proc/cpuinfo` |
| 内核 | `4.1.15-lab126`，armv7l，SMP PREEMPT | `uname -a` |
| C 库 | glibc 2.20，硬浮点，动态链接器是 `/lib/ld-linux-armhf.so.3` | `/lib/libc.so.6` |
| 内存 | 共 482 MiB，Amazon 系统运行时约 180 MiB 可用；另有 128 MiB swap | `free` |
| 根分区 `/` | 494M，**只剩 32M 可用，不要往这里装东西** | `df -h` |
| `/mnt/us` | 用户存储（就是 USB 磁盘那个分区），27G | `df -h` |
| `/var/local` | 976M，可用 870M | `df -h` |
| framebuffer | `virtual_size` 1280×3584，8bpp。屏幕实际可见是 1264×1680，多出来的部分是对齐和缓冲区，**未核实** | `/sys/class/graphics/fb0/*` |

### 输入设备

| 设备 | 名称 | 用途 |
|---|---|---|
| event0 | `snvs-powerkey` | 电源键 |
| event1 | `max77796-key` | PMIC 按键事件 |
| event2 | `hall_sensor_disp` | 霍尔传感器（保护套开合） |
| event3 | `gpio-keys` | 翻页键：`KEY_PAGEUP`(104) / `KEY_PAGEDOWN`(109)，已用 evdump 实测。哪个物理键对应哪个码会随握持方向变化：**竖握、按键在右侧时上键是 104、下键是 109**（2026-12-13 用 dmesg 的 `gpio_keys_gpio_report_event` 对照实际按的键实测）。2026-12-04 记的“上方的键是 109”是另一个握持方向下的结果，照它写的映射把 NEXT/PREV 标反了。横握（顺时针转 90 度、键在下边）时右边的键是 104、左边的是 109（2026-12-13 实测，kdisplay 的按键日志对照实际按的键），kdisplay 用右边的键作下一页（`LAND_NEXT_KEY`） |
| event4/5 | `max44009_als`、`max44009_als1` | 环境光传感器 ×2 |
| event6/7 | `bma2x2`、`bma_interrupt` | 加速度计（屏幕旋转） |
| event8 | `cyttsp5_mt` | 触摸屏（Cypress，多点触控） |

### 触摸事件序列（cyttsp5_mt，实测）

按下：`BTN_TOUCH=1`、`ABS_MT_TRACKING_ID=0`、`ABS_MT_POSITION_X/Y`、`ABS_MT_PRESSURE`、`BTN_TOOL_FINGER=1`；
移动：只有 X/Y/PRESSURE；抬起：`ABS_MT_TRACKING_ID=-1`、`BTN_TOUCH=0`、`BTN_TOOL_FINGER=0`。
方向与屏幕一致（x 向右、y 向下增大、不交换），按两者的取值范围线性换算（`eink::input::TouchMap`）。
验证方法：用 `kinput tap` 往 Amazon 首页右下角的 Library 标签注入一次点击，界面切换到了 Library；
Amazon 界面对真实触摸的理解是对的，注入的坐标落在了预期位置，所以换算是对的。

坐标只在变化时才上报（多点触控协议的约定，内核也会过滤与上次相同的值）：在同一个 x 上再按一次，
这次按下根本没有 `ABS_MT_POSITION_X` 事件。接收方必须跨触摸保留坐标（`TouchTracker`，有单元测试）。

内核按触点（slot）分别存坐标、按它过滤。所以程序启动时，初始坐标也要从内核读，不能从 0 开始，否则重启后第一次点在
和上次相同的 x 上会被当成 x = 0（2026-12-13 实测，点到了左上角的 HOME）。读法：`EVIOCGMTSLOTS` 取第 0 个触点的值；
`EVIOCGABS` 对 `ABS_MT_*` 返回的是 0，不能用（`InputDevice::mt_value`）。单指触摸用的是第 0 个触点（实测读出的就是最后一次真实触摸的位置）。

### 注入输入（kinput）

- 内核**没有 uinput**（`/dev/uinput` 不存在，`/proc/misc` 里也没有）。
- 但可以直接往真实设备节点（`/dev/input/eventN`）写 `input_event`，内核把它当作该设备的输入分发。
  **设备被别的进程 `EVIOCGRAB` 独占时，写进去的事件也照样送到独占者**（实测：kdisplay 独占 gpio-keys 时，
  注入 PAGEUP/PAGEDOWN 三次，页码 2→1→2→1）。
- `apps/kinput`：`kinput tap X Y`、`hold X Y 毫秒`、`swipe X1 Y1 X2 Y2 毫秒`、`key pageup|pagedown|<键码>`，坐标是屏幕像素。
  注入时先发 `ABS_MT_SLOT 0`：不指定的话事件写进内核“当前”的触点，坐标存在别处，和真实触摸的行为不一样。
  配合截屏（`fbshot`），脚本或 AI agent 可以自己操作和验证。自动化操作时**不要在 Amazon 界面上点书店、购买、账号、删除、恢复出厂相关的东西。**

## 谁在画屏（实测）

Amazon 的界面通过 X 直接画在 `/dev/fb0` 上，`DISPLAY=:0 xwininfo -root -tree` 可以看到窗口。

| 进程 | X 窗口 | 说明 |
|---|---|---|
| `cvm`（framework，Java） | `L:A_N:application_…KPPMainApp` 等 | 主界面 |
| `/app/bin/JunoStatusBarDriver` | `L:C_N:titleBar…`，1264×101，位于顶部 | 状态栏：时钟、Wi‑Fi、电量。**冻结 cvm 后它照样每分钟画时钟**；pid 会变（会被重启） |
| pillow（`pillowd`） | 弹窗 | `lipc-set-prop com.lab126.pillow disableEnablePillow disable/enable`。关掉它**并不能**阻止时钟被画进来 |

状态栏平时只重画时钟那几个字，显存里有残影它不会清；`DISPLAY=:0 xrefresh` 会让所有窗口整体重画。

## 性能（hello，实测）

| 操作 | 用时 |
|---|---|
| 全屏 GC16 + FULL（1264×1680） | 约 393 ms |
| 局部 GL16 + PARTIAL（1144×约 100 像素的一行） | 约 280 ms |
| 进程 RSS（加载 10.5MB 中文字体后） | 约 10.5 MB |

## 待确认

- 越狱时装的 `/mnt/us/libkh/bin/fbink -e` 会 **Segmentation fault**，要查原因（是参数不对，还是版本和这台机器不兼容）
- 屏幕可见分辨率、旋转方向

## /mnt/us 是 FUSE（fsp），不能从上面直接运行程序

`/mnt/us` 是 Amazon 的 FUSE 文件系统 `fsp`（底下是 `/mnt/base-us` 的 vfat，挂载为 `noexec`）。
实测：打开一个文件后用 `mv` 把它替换掉，旧的文件描述符再读就是 `Input/output error`；同样的操作在 /tmp（tmpfs）上旧内容仍可读。
后果：正在运行的程序，其二进制在 /mnt/us 上被替换（哪怕是先写 `.new` 再 `mv`）后，下一次缺页就 SIGBUS（`Bus error`）。
所以 `run.sh`、`kdisplay.sh` 都先把二进制复制到 `/tmp/kindle-dev-bin/` 再运行。shell 脚本很小，sh 启动时就整个读进来，不受影响。
