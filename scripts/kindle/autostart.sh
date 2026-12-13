#!/bin/sh
# 开机自启：由 /mnt/us/emergency.sh 在后台调用（见 docs/autostart.md）。
#
# 1. 每次开机只执行一次：framework_ready 在原生界面每次启动时都会触发，包括用户长按 5 秒切回原生界面后
# 2. 先起 Wi‑Fi SSH，后面不管出什么问题都能远程修
# 3. 开机后 10 秒内按住任一翻页键 → 跳过，保留原生界面
# 4. 否则启动 kdisplay
set -u

DIR=$(cd "$(dirname "$0")" && pwd)
MARK=/var/run/kindle-dev-autostarted   # /var 是 tmpfs，重启即清空
SKIP_WINDOW=10

log() { echo "$(TZ="UTC-$((${KINDLE_UTC_OFFSET_MIN:-480} / 60))" date '+%Y-%m-%d %H:%M:%S') autostart.sh: $*" >&2; }

[ -e "$MARK" ] && exit 0
: >"$MARK"
log "开机自启"

"$DIR/sshd.sh" || log "Wi‑Fi SSH 启动失败"

mkdir -p /tmp/kindle-dev-bin && cp "$DIR/bin/kinput" /tmp/kindle-dev-bin/kinput || exit 1
i=0
while [ $i -lt $SKIP_WINDOW ]; do
	if /tmp/kindle-dev-bin/kinput held pageup pagedown; then
		log "检测到翻页键按住：跳过，保留原生界面"
		exit 0
	fi
	sleep 1
	i=$((i + 1))
done

exec "$DIR/kdisplay.sh"
