#!/bin/sh
# 在所有网卡（含 Wi‑Fi）的 2222 端口开 SSH，只允许公钥登录。幂等：已经在跑就什么都不做。
# 用 Jobman 自带的 dropbear 和同一份公钥（jobman/ssh/etc/dropbear/authorized_keys）、同一把主机密钥。
# 不用 Jobman 的 SSH：它只绑 usb0，而且启动参数带 -Y 万能密码（docs/ssh.md）。
set -u

DROPBEAR=/mnt/us/jobman/bin/dropbearmulti
PIDFILE=/var/run/kindle-dev-sshd.pid
PORT=2222

"$(dirname "$0")/allow-port.sh" "$PORT" || exit 1

if [ -s "$PIDFILE" ] && kill -0 "$(cat "$PIDFILE")" 2>/dev/null; then
	echo "sshd: 已在运行（pid $(cat "$PIDFILE")，端口 $PORT）" >&2
	exit 0
fi
# -s 禁止密码登录；-K 30 发心跳，Wi‑Fi 断开后服务端能及时清理连接
"$DROPBEAR" dropbear -R -s -p "$PORT" -P "$PIDFILE" -K 30 || exit 1
sleep 1
echo "sshd: 已启动（pid $(cat "$PIDFILE")，端口 $PORT，仅公钥）" >&2
