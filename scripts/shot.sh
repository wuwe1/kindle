#!/usr/bin/env bash
# 截取 Kindle 当前屏幕到本机 PNG。在 devShell 里用（会先构建并推送 fbshot）。
# 用法：scripts/shot.sh [输出文件=shots/<时间>.png]
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="${1:-$ROOT/shots/$(date +%Y%m%d-%H%M%S).png}"
mkdir -p "$(dirname "$OUT")"

"$ROOT/scripts/deploy.sh" fbshot --no-run >/dev/null
ssh "${KINDLE_SSH:-kindle-wifi}" /mnt/us/kindle-dev/bin/fbshot >"$OUT.part"
mv "$OUT.part" "$OUT"
echo "$OUT"
