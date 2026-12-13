#!/usr/bin/env bash
# 交叉编译一个应用、推到 Kindle、通过 run.sh 运行（kdisplay 则是重启它）。在 devShell 里用（nix develop）。
# 用法：scripts/deploy.sh <应用名，如 hello> [--no-run]
# 依赖 ~/.ssh/config 里的 Host kindle-wifi（默认）或 Host kindle（USB：KINDLE_SSH=kindle scripts/deploy.sh …），见 docs/ssh.md。
# SC2029：下面 ssh 命令里的 $REMOTE/$APP 本来就要在本机展开
# shellcheck disable=SC2029
set -euo pipefail

APP="${1:?用法：scripts/deploy.sh <应用名> [--no-run]}"
TARGET=armv7-unknown-linux-musleabihf
REMOTE=/mnt/us/kindle-dev
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
KINDLE_SSH="${KINDLE_SSH:-kindle-wifi}"

cd "$ROOT"
cargo build --release --target "$TARGET" -p "$APP"
BIN="target/$TARGET/release/$APP"
echo "构建完成：$BIN（$(du -h "$BIN" | cut -f1)）"

# 用 cat 管道传文件，不依赖设备上的 scp/sftp
ssh "$KINDLE_SSH" "mkdir -p $REMOTE/bin"
ssh "$KINDLE_SSH" "cat > $REMOTE/bin/$APP.new && chmod +x $REMOTE/bin/$APP.new && mv $REMOTE/bin/$APP.new $REMOTE/bin/$APP" <"$BIN"
# kaf（冒充 framework 的 lipc 服务，kdisplay.sh 要用）：C 程序，单独用 zig 编
"$ROOT/scripts/build-kaf.sh"
ssh "$KINDLE_SSH" "cat > $REMOTE/bin/kaf.new && chmod +x $REMOTE/bin/kaf.new && mv $REMOTE/bin/kaf.new $REMOTE/bin/kaf" <target/kaf
# 先写 .new 再 mv：正在运行的 shell 脚本是边执行边读文件的，原地覆盖会让它读到错位的内容；
# mv 换成新 inode，正在跑的进程继续读旧文件。
for f in scripts/kindle/*.sh; do
  name=$(basename "$f")
  ssh "$KINDLE_SSH" "cat > $REMOTE/$name.new && chmod +x $REMOTE/$name.new && mv $REMOTE/$name.new $REMOTE/$name" <"$f"
done

[[ "${2:-}" == "--no-run" ]] && exit 0
# kdisplay 是常驻服务：重启它，而不是用 run.sh 前台运行
if [[ "$APP" == kdisplay ]]; then
  ssh "$KINDLE_SSH" "$REMOTE/restart-kdisplay.sh"
  exit
fi
# 有终端时用 -t，这样 Ctrl-C 能传到设备上（run.sh 会恢复 framework）
if [[ -t 0 ]]; then
  ssh -t "$KINDLE_SSH" "$REMOTE/run.sh $REMOTE/bin/$APP"
else
  ssh "$KINDLE_SSH" "$REMOTE/run.sh $REMOTE/bin/$APP"
fi
