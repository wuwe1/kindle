#!/bin/sh
# 停掉 Amazon 原生界面（upstart 任务 lab126_gui：framework/cvm、pillow、状态栏、webreader 等）。幂等。
# 正常 stop 不会触发 lab126_gui_monitor（它只在 RESULT!=ok 时重启界面），实测 13 秒停完，Wi‑Fi 不受影响。
# 恢复：start lab126_gui（或重启）。
set -u
if initctl status lab126_gui | grep -q running; then
	echo "stop-native-ui: 停止 lab126_gui…" >&2
	stop lab126_gui >/dev/null || exit 1
fi
