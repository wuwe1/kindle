#!/usr/bin/env bash
# 安装或移除开机自启（/mnt/us/emergency.sh），见 docs/autostart.md。
# 用法：scripts/install-autostart.sh [--remove]
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
KINDLE_SSH="${KINDLE_SSH:-kindle-wifi}"

case "${1:-}" in
--remove)
	ssh "$KINDLE_SSH" 'rm -f /mnt/us/emergency.sh && echo "已移除开机自启"'
	;;
"")
	ssh "$KINDLE_SSH" 'test -x /mnt/us/kindle-dev/autostart.sh' ||
		{ echo "设备上没有 autostart.sh，先运行 scripts/deploy.sh kdisplay --no-run" >&2; exit 1; }
	ssh "$KINDLE_SSH" 'if [ -f /mnt/us/emergency.sh ] && ! grep -q kindle-dev /mnt/us/emergency.sh; then
		echo "/mnt/us/emergency.sh 已存在且不是本项目的，不覆盖" >&2; exit 1; fi
		cat > /mnt/us/emergency.sh.new && mv /mnt/us/emergency.sh.new /mnt/us/emergency.sh && echo "已安装开机自启"' \
		<"$ROOT/scripts/autostart/emergency.sh"
	;;
*) echo "用法：$0 [--remove]" >&2; exit 2 ;;
esac
