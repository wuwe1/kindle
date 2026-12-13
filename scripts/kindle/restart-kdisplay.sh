#!/bin/sh
# 重启 kdisplay（部署新版后用；没在跑时就是启动）。由 scripts/deploy.sh kdisplay 调用。
# 先停旧的、等它的看护脚本清理完并释放锁，再起新的。手动拼这几步时出过两次错（2026-12-13：
# 两份 kdisplay.sh 同时运行；等待写成了空转循环），所以只用这个脚本。
set -u
DIR=$(cd "$(dirname "$0")" && pwd)

if pid=$(pidof kdisplay); then
	# 先杀它的子进程（lipc-wait-event）：它们继承了下面这把锁，旧版 kdisplay 退出后还会残留
	pkill -P "$pid"
	kill "$pid"
fi
# 锁见 kdisplay.sh：持有它的是正在运行的看护脚本（和它的子进程）
# 设备上的 busybox flock 没有 -w（超时），每秒试一次
exec 9>/var/run/kdisplay.lock
i=0
until flock -n 9; do
	i=$((i + 1))
	if [ $i -ge 30 ]; then
		echo "restart-kdisplay: 旧的 kdisplay.sh 30 秒内没有退出，见 $DIR/kdisplay.log" >&2
		exit 1
	fi
	sleep 1
done
flock -u 9
exec 9>&-

setsid "$DIR/kdisplay.sh" </dev/null >>"$DIR/kdisplay.log" 2>&1 &
# 启动要先停原生界面、等 kaf，最多约 90 秒。等到端口在监听才算好：进程起来后还要约 1 秒
# 才开始监听，只看进程在不在的话，紧接着的请求会被拒绝（实测）
i=0
while [ $i -lt 90 ]; do
	if netstat -ltn | grep -q ":8266 "; then
		echo "kdisplay 已启动（${i} 秒）"
		exit 0
	fi
	sleep 1
	i=$((i + 1))
done
echo "restart-kdisplay: 90 秒内 kdisplay 没有起来，见 $DIR/kdisplay.log" >&2
exit 1
