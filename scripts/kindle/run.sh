#!/bin/sh
# 在 Kindle 上运行一个独占屏幕的程序（如 hello）。用法：run.sh <程序> [参数...]
# 屏幕平时归 kdisplay；要先停掉它：kill $(pidof kdisplay)，跑完再启动 kdisplay.sh。
set -u

DIR=$(dirname "$0")

if pidof kdisplay >/dev/null; then
	echo "run.sh: kdisplay 正在占用屏幕和输入。先停掉：kill \$(pidof kdisplay)" >&2
	exit 1
fi
"$DIR/stop-native-ui.sh" || exit 1

cleanup() {
	trap - EXIT INT TERM HUP
	lipc-set-prop com.lab126.powerd preventScreenSaver "$PREV_SCREENSAVER"
}
PREV_SCREENSAVER=$(lipc-get-prop com.lab126.powerd preventScreenSaver)
trap cleanup EXIT
trap 'exit 130' INT TERM HUP
lipc-set-prop com.lab126.powerd preventScreenSaver 1

# 从 /tmp 的副本运行，原因见 kdisplay.sh（/mnt/us 上的文件被替换后，运行中的程序会 SIGBUS）
BIN=/tmp/kindle-dev-bin/$(basename "$1")
mkdir -p /tmp/kindle-dev-bin && cp "$1" "$BIN" || exit 1
shift
"$BIN" "$@"
