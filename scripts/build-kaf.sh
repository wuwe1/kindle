#!/usr/bin/env bash
# 交叉编译 tools/kaf/kaf.c（设备是 glibc 2.20、Cortex-A7 硬浮点）。在 devShell 里用。
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="$ROOT/target/kaf"
mkdir -p "$(dirname "$OUT")"
# -fno-sanitize=all：不带 UBSan 运行时（它带一个 256KB 的 TLS 段）。
zig cc -target arm-linux-gnueabihf.2.20 -mcpu=cortex_a7 -Os -fno-sanitize=all \
  -Wall -Wextra -Werror -o "$OUT" "$ROOT/tools/kaf/kaf.c"

# 实测：zig 编出的程序只要引用 glibc 的数据对象（如 stderr，R_ARM_GLOB_DAT），在设备的 glibc 2.20 上
# 进 main 之前就段错误；只调用函数则正常。根因未查明，先按这个规律拦住。
objs=$(llvm-readelf --dyn-syms "$OUT" | awk '$4 == "OBJECT" && $7 == "UND" {print $8}')
if [[ -n "$objs" ]]; then
  echo "错误：$OUT 引用了 glibc 数据对象：$objs" >&2
  echo "  这在设备上会启动即段错误。改用函数，例如 stderr 输出用 dprintf(2, …)。" >&2
  rm -f "$OUT"
  exit 1
fi
echo "构建完成：$OUT"
