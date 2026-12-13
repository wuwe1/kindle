#!/usr/bin/env bash
# 把 Kindle 的 USB 存储填到只剩 TARGET_MB 可用空间，阻止 OTA 固件升级包下载。
# 依据：https://kindlemodding.org/jailbreaking/prevent-auto-update/（建议剩 50–90 MB）
#
# 用法：scripts/fill-disk.sh [挂载点=/Volumes/Kindle] [剩余MB=70]
# 撤销：rm -r <挂载点>/fill_disk
set -euo pipefail

MNT="${1:-/Volumes/Kindle}"
TARGET_MB="${2:-70}"
CHUNK_MB=2048 # FAT32 单文件上限 4GiB-1，取 2GiB 留余量

die() { echo "错误：$*" >&2; exit 1; }

[[ -f "$MNT/system/version.txt" ]] || die "$MNT 下没有 system/version.txt，不像 Kindle 的存储，拒绝写入。"
diskutil info "$MNT" | grep -q 'MS-DOS FAT32' || die "$MNT 不是 FAT32，本脚本只适用于 USB 大容量存储模式的 Kindle（第 10 代及更早）。11 代以后用 MTP，见上面的链接。"
if compgen -G "$MNT/update*.bin" >/dev/null || compgen -G "$MNT/*.partial" >/dev/null; then
  die "根目录已有升级文件（update*.bin / *.partial），先删掉它并打开飞行模式再运行。"
fi

DIR="$MNT/fill_disk"
mkdir -p "$DIR"
target_kb=$((TARGET_MB * 1024))
avail_kb() { df -k "$MNT" | awk 'NR==2 {print $4}'; }

i=$(find "$DIR" -name 'fill_*.fill' | wc -l | tr -d ' ')
while :; do
  avail=$(avail_kb)
  need_mb=$(((avail - target_kb) / 1024))
  ((need_mb > 0)) || break
  chunk=$((need_mb > CHUNK_MB ? CHUNK_MB : need_mb))
  f="$DIR/fill_$(printf '%03d' "$i").fill"
  echo "$(date +%T) 写入 ${f}（${chunk}MB），当前可用 $((avail / 1024))MB"
  dd if=/dev/zero of="$f" bs=1m count="$chunk" 2>/dev/null
  i=$((i + 1))
done
sync
echo "完成：可用空间 $(($(avail_kb) / 1024))MB（目标 ${TARGET_MB}MB）"
