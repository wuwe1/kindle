#!/bin/sh
# 安装到 /mnt/us/emergency.sh（scripts/install-autostart.sh）。
# 越狱装的 /etc/upstart/kmc.conf 在每次 framework_ready 时于 pre-start 里同步执行本文件，
# 所以这里只把真正的工作放到后台（setsid 脱离 upstart 的进程组），立刻返回，不拖慢开机。
# 不想自启了：删掉 /mnt/us/emergency.sh（SSH，或 USB 连 Mac 在 Kindle 盘根目录删）。
D=/mnt/us/kindle-dev
[ -x "$D/autostart.sh" ] && setsid "$D/autostart.sh" </dev/null >>"$D/kdisplay.log" 2>&1 &
exit 0
