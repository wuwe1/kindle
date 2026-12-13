#!/bin/sh
# kdisplay 的看护脚本：停掉原生界面，保持唤醒（否则休眠后 Wi‑Fi 断开，收不到推送），放行端口，运行 kdisplay。
#
# 启动：nohup setsid /mnt/us/kindle-dev/kdisplay.sh </dev/null >>/mnt/us/kindle-dev/kdisplay.log 2>&1 &
# 停止：kill $(pidof kdisplay)        （杀看护脚本本身不会停掉 kdisplay）
# kdisplay 被 SIGTERM 停掉（如部署新版）时只还原设置；其他方式退出（用户长按 5 秒、崩溃）
# 还会 start lab126_gui 恢复原生界面，免得屏幕停在一个没人响应的画面上。见 docs/autostart.md。
set -u

DIR=$(cd "$(dirname "$0")" && pwd)
# 和 kdisplay 自己的日志同一格式（本地时间，见 apps/kdisplay/src/clock.rs）
log() { echo "$(TZ="UTC-$((${KINDLE_UTC_OFFSET_MIN:-480} / 60))" date '+%Y-%m-%d %H:%M:%S') kdisplay.sh: $*" >&2; }

cleanup() {
	trap - EXIT INT TERM HUP
	# 还原成原生界面能接手的状态（start lab126_gui 时真 framework 要用 com.lab126.kaf 这个名字）
	[ -n "${KAF_PID:-}" ] && kill "$KAF_PID" 2>/dev/null
	lipc-set-prop com.lab126.blanket load screensaver 2>/dev/null
	# 恢复成进入前的值，而不是写死 0：run.sh 和 kdisplay.sh 可能同时在跑（实测踩过）
	lipc-set-prop com.lab126.powerd preventScreenSaver "$PREV_SCREENSAVER"
	if [ "$RESTORE_NATIVE_UI" = 1 ]; then
		log "恢复原生界面"
		start lab126_gui
	fi
	log "退出"
}
# 同一时间只允许一份看护脚本。2026-12-13 实测：两份同时启动，先退出的那份在清理时
# start lab126_gui，原生界面和 kdisplay 抢同一块屏幕。必须在 trap 之前：拿不到锁就退出，不做清理。
# 锁的 fd 会被 kdisplay 继承，看护脚本被杀后，只要 kdisplay 还在跑，锁就还在。
exec 9>/var/run/kdisplay.lock
flock -n 9 || { log "已有 kdisplay.sh 在运行，不重复启动"; exit 1; }
PREV_SCREENSAVER=$(lipc-get-prop com.lab126.powerd preventScreenSaver)
# 默认退出时恢复原生界面（启动中途失败也一样），只有 kdisplay 被 SIGTERM 停掉时不恢复
RESTORE_NATIVE_UI=1
trap cleanup EXIT
trap 'exit 130' INT TERM HUP

"$DIR/stop-native-ui.sh" || exit 1
# 让 powerd 的电源键休眠在没有原生界面时也能用（docs/power.md）：
# 1. 冒充 framework：powerd 按整数读 com.lab126.kaf frameworkStarted，读不到就忽略电源键
mkdir -p /tmp/kindle-dev-bin && cp "$DIR/bin/kaf" /tmp/kindle-dev-bin/kaf || exit 1
/tmp/kindle-dev-bin/kaf &
KAF_PID=$!
i=0
until [ "$(lipc-get-prop -i com.lab126.kaf frameworkStarted 2>/dev/null)" = 1 ]; do
	i=$((i + 1))
	[ $i -gt 70 ] && { log "kaf 没有起来"; exit 1; }
	sleep 1
done
# 2. 告诉 powerd 启动画面已结束（原本由 framework_setup.conf 在开机时发）
lipc-send-event -r 5 com.lab126.hal bootSplashCleanup
# 3. 屏保由 kdisplay 自己画，不让 blanket 画（否则醒来时它会把屏幕清空）
lipc-set-prop com.lab126.blanket unload screensaver
# 不自动休眠（要随时能收推送）；电源键由 kdisplay 接管，见 apps/kdisplay/src/power.rs
lipc-set-prop com.lab126.powerd preventScreenSaver 1
"$DIR/allow-port.sh" 8266 || exit 1   # 端口要和 apps/kdisplay 的 PORT 一致
# 首页显示的本地时间（相对 UTC 的分钟数）。Amazon 的系统时区（/var/local/system/tz）是美东，不去改它
export KINDLE_UTC_OFFSET_MIN="${KINDLE_UTC_OFFSET_MIN:-480}"
log "启动"
# 从 /tmp 的副本运行：/mnt/us 是 FUSE（fsp），文件被替换后旧内容立刻读不到，
# 正在运行的程序缺页时会 SIGBUS（实测：部署新版后 kdisplay Bus error）。见 docs/device.md。
mkdir -p /tmp/kindle-dev-bin && cp "$DIR/bin/kdisplay" /tmp/kindle-dev-bin/kdisplay || exit 1
/tmp/kindle-dev-bin/kdisplay "$DIR"
rc=$?
# 128+N 表示被信号 N 杀死（如 139 = SIGSEGV，135 = SIGBUS，143 = SIGTERM）
log "kdisplay 退出，状态码 $rc"
[ "$rc" = 143 ] && RESTORE_NATIVE_UI=0
