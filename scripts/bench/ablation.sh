#!/usr/bin/env bash
# 单因素撤除打靶台：把源码里**一处**判据换成"撤掉"的形状 → 跑指定测试 → 量红/绿 → **逐字还原**。
#
# 为什么必须是脚本而不是手敲：它要**覆盖源码文件**（批次 prompt 第 0 条 A 点名的一类），而本仓库
# 常常带着一整批未提交的半成品 ⇒ 用 `git checkout -- <file>` 还原会把半成品一起毁掉。所以这里
# 只认自己那份 `cp` 备份：还原 = 从备份拷回 + sha1 双向核验，异常退出走 trap 兜底还原。
# 本脚本**从不**调用任何改 git 状态的命令。
#
# 用法：
#   干跑（默认，只打印将要做什么）：
#     bash scripts/bench/ablation.sh --spec target/scratch/batch-X/ablation \
#          --file crates/rscel-gen/src/ty.rs --id A1 --test-cmd "cargo test -p rscel-gen --lib"
#   真做：同上再加 --apply
#   只还原（收尾/异常后自查）：
#     bash scripts/bench/ablation.sh --restore --file crates/rscel-gen/src/ty.rs --apply
#
# 约定：`<spec>/<id>.find` 与 `<spec>/<id>.repl` 是两个文本文件。`.find` 必须在目标文件里
# **恰好出现一次** —— 0 次或多次一律失败退出（`ANCHOR-COUNT=n`），绝不"挑一个像的"。
# `.repl` 里要带 `ABLATION-<id>` 标记，收尾 `grep -rn ABLATION crates/` 必须 0 命中。
# 换行按目标文件的现状归一（本仓库工作树是 LF），归一只动 \r\n，不改一个字。
#
# 幂等：备份只建一次，且建之前先核"当前文件与已有备份同 sha1"——不同就拒绝，防止把**已撤除**
# 的形状当成原状备份进去（那会让还原永久还原到错的那份）。重复 --restore 对已还原的文件是空操作。
set -uo pipefail

# 仓库根由脚本自身位置推导：写死本机路径既会被发布体检拦下，也会在换机器或换目录时静默失效
REPO="$(cd "$(dirname "$0")/../.." && pwd)"
LOG=$REPO/logs/ablation.log
APPLY=0
ACTION=ablate
SPEC=""
FILE=""
ID=""
TEST_CMD=""

while [ $# -gt 0 ]; do
  case "$1" in
    --apply) APPLY=1; shift ;;
    --restore) ACTION=restore; shift ;;
    --spec) SPEC=$2; shift 2 ;;
    --file) FILE=$2; shift 2 ;;
    --id) ID=$2; shift 2 ;;
    --test-cmd) TEST_CMD=$2; shift 2 ;;
    *) echo "未知参数：$1" >&2; exit 64 ;;
  esac
done

[ -n "$FILE" ] || { echo "缺 --file" >&2; exit 64; }
cd "$REPO" || exit 1
mkdir -p "$REPO/logs"

log() { printf '%s %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$*" >> "$LOG"; }
sha() { sha1sum "$1" | cut -d' ' -f1; }

[ -f "$FILE" ] || { echo "目标文件不存在：$FILE" >&2; exit 66; }

BACKUP_DIR=""
BACKUP=""
if [ -n "$SPEC" ]; then
  BACKUP_DIR=$SPEC/.backup
  BACKUP=$BACKUP_DIR/$(printf '%s' "$FILE" | tr '/' '_')
fi

RESTORED=1
IN_ABLATION=0

restore_and_verify() { # 从备份拷回并双向核 sha1；没备份就是空操作
  if [ -z "$BACKUP" ] || [ ! -f "$BACKUP" ]; then
    log "restore: 没有备份（$BACKUP），跳过（幂等）"
    return 0
  fi
  cp "$BACKUP" "$FILE"
  local a b
  a=$(sha "$BACKUP"); b=$(sha "$FILE")
  if [ "$a" = "$b" ]; then
    log "restore: 已还原 $FILE sha1=${b:0:16}（与备份逐字相同）"
    return 0
  fi
  log "restore: **还原核验未通过** 备份=${a:0:16} 当前=${b:0:16}"
  echo "还原核验未通过：备份=${a:0:16} 当前=${b:0:16}" >&2
  return 1
}

on_exit() {
  local rc=$?
  if [ "$IN_ABLATION" = 1 ]; then
    log "trap: 退出（rc=$rc），兜底还原"
    restore_and_verify || echo "兜底还原**未通过**，请手工核对 $FILE" >&2
  fi
  exit $rc
}
trap on_exit EXIT INT TERM

# ---- 只还原 ----
if [ "$ACTION" = restore ]; then
  if [ "$APPLY" -ne 1 ]; then
    echo "[干跑] 将执行：cp $BACKUP $FILE 并核 sha1"
    log "dry-run restore: file=$FILE backup=$BACKUP"
    exit 0
  fi
  restore_and_verify
  exit $?
fi

# ---- 撤除路径 ----
[ -n "$SPEC" ] && [ -n "$ID" ] && [ -n "$TEST_CMD" ] || {
  echo "撤除需要 --spec --id --test-cmd" >&2; exit 64; }
FIND_F=$SPEC/$ID.find
REPL_F=$SPEC/$ID.repl
[ -f "$FIND_F" ] || { echo "缺锚点文件：$FIND_F" >&2; exit 66; }
[ -f "$REPL_F" ] || { echo "缺替换文件：$REPL_F" >&2; exit 66; }

if [ "$APPLY" -ne 1 ]; then
  echo "[干跑] 撤除 $ID：$FILE"
  echo "  锚点（必须在文件里恰好出现一次）："
  sed 's/^/    | /' "$FIND_F"
  echo "  换成："
  sed 's/^/    | /' "$REPL_F"
  echo "  然后跑：$TEST_CMD"
  echo "  跑完从 $BACKUP 逐字还原并核 sha1"
  log "dry-run ablate: id=$ID file=$FILE spec=$SPEC test-cmd=$TEST_CMD"
  exit 0
fi

mkdir -p "$BACKUP_DIR"
if [ -f "$BACKUP" ]; then
  # 备份已在：只有当前文件与它逐字相同才允许继续（否则说明树已漂移或上一次没还原干净）
  if [ "$(sha "$FILE")" != "$(sha "$BACKUP")" ]; then
    log "ablate $ID: **拒绝** —— 当前文件与已有备份不同（sha1 现=$(sha "$FILE" | cut -c1-16) 备=$(sha "$BACKUP" | cut -c1-16)）"
    echo "拒绝：当前文件与备份 $BACKUP 不同，先跑 --restore --apply 或人工核对" >&2
    exit 1
  fi
  log "ablate $ID: 复用已有备份 sha1=$(sha "$BACKUP" | cut -c1-16)（幂等）"
else
  cp "$FILE" "$BACKUP"
  log "ablate $ID: 建备份 $BACKUP sha1=$(sha "$BACKUP" | cut -c1-16)"
fi
ORIG_SHA=$(sha "$BACKUP")

# 落撤除形状：python 做逐字替换，锚点命中数不是 1 就失败退出
IN_ABLATION=1
python3 - "$FILE" "$FIND_F" "$REPL_F" "$ID" <<'PY'
import pathlib, sys
target, findf, replf, aid = sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[4]
p = pathlib.Path(target)
src = p.read_text(encoding="utf-8", newline="")
needle = pathlib.Path(findf).read_text(encoding="utf-8", newline="")
repl = pathlib.Path(replf).read_text(encoding="utf-8", newline="")
nl = "\r\n" if "\r\n" in src else "\n"
def norm(s):
    s = s.replace("\r\n", "\n")
    return s.replace("\n", nl) if nl == "\r\n" else s
needle, repl = norm(needle), norm(repl)
n = src.count(needle)
print(f"ANCHOR-COUNT={n}")
if n != 1:
    sys.exit(3)
if f"ABLATION-{aid}" not in repl:
    print(f"警告：替换文本里没有 ABLATION-{aid} 标记（收尾 grep 扫不回来）")
p.write_text(src.replace(needle, repl), encoding="utf-8", newline="")
print("REPLACED=1")
PY
rc=$?
if [ $rc -ne 0 ]; then
  log "ablate $ID: 锚点替换失败（python rc=$rc），不跑测试，直接还原"
  restore_and_verify
  exit 1
fi
ABL_SHA=$(sha "$FILE")
log "ablate $ID: 已落撤除形状 sha1=${ABL_SHA:0:16}"

RUN_LOG=$SPEC/.run-$ID.log
bash -c "$TEST_CMD" > "$RUN_LOG" 2>&1
TRC=$?
read -r P F <<<"$(awk '/^test result:/{for(i=1;i<=NF;i++){if($i=="passed;")p+=$(i-1); if($i=="failed;")f+=$(i-1)}} END{print p+0, f+0}' "$RUN_LOG")"
NAMES=$(awk '/^failures:/{f=1;next} /^test result:/{f=0} f&&/^    /{print $1}' "$RUN_LOG" | sort -u | tr '\n' ' ')
log "ablate $ID: 测试 rc=$TRC 绿=$P 红=$F 红的名字=[$NAMES] 原始日志=$RUN_LOG"
echo "撤除 $ID：绿=$P 红=$F（cargo rc=$TRC）"
[ -n "$NAMES" ] && echo "  红的是：$NAMES"

restore_and_verify || exit 1
IN_ABLATION=0
if [ "$(sha "$FILE")" != "$ORIG_SHA" ]; then
  log "ablate $ID: **最终核验未通过** 现=$(sha "$FILE" | cut -c1-16) 应=$ORIG_SHA"
  echo "最终核验未通过" >&2
  exit 1
fi
log "ablate $ID: 收尾核验通过，$FILE 回到 sha1=${ORIG_SHA:0:16}"
echo "已还原：$FILE sha1=${ORIG_SHA:0:16}"
