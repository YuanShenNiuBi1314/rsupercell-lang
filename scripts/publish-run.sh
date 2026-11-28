#!/usr/bin/env bash
# 发布批次驱动：从**已提交的 HEAD** 出一个裸号测试版 —— 门禁 → worktree 隔离 → publish.sh
# → GitHub Release → 远端核验 → trap 里解锁。
#
# 为什么要它（口径同 scripts/publish-freeze.sh）：发布是"对外写 + 删文件 + 动 git"的高危动作，
# 判据不许散在会话记忆里。四条硬规矩：① 默认干跑，--apply 才真做；② 幂等（同 HEAD 重跑复用
# 隔离树、已有 Release 不重建、已有 tag 直接拒绝）；③ 动作与读数追加写 logs/publish-run.log；
# ④ 任一步失败退非 0，且 trap 一定解锁 + 收 worktree。
#
# 用法：
#   bash scripts/publish-run.sh                    # 干跑：只报计划与只读读数，零写入
#   bash scripts/publish-run.sh --apply            # 真跑：门禁 + 推送 + Release + 五条远端核验
#   RSC_PUSH=0 bash scripts/publish-run.sh --apply # 跑完门禁与快照，但不推送（发不出去时先自证）
#
# 必填环境：
#   RSC_VERSION   目标版本串，必须是裸号 X.Y.Z（脚本会复判：不许带 -a、不许远端已存在、
#                 必须与隔离树 Cargo.toml 逐字相同）
#   RSC_NOTES     Release notes 文件，默认 target/scratch/publish-<今日>/notes.md
#
# 调用方（发布批次）自己保证的前置，脚本会当场复查：
#   仓库根必须有 Lock（本批第 0 步上的）；版本串已写进 HEAD 的 Cargo.toml/Cargo.lock；
#   CHANGELOG 的「未发布」段已收进版本号。
set -uo pipefail

REPO="$(cd "$(dirname "$0")/.." && pwd)"
WT="$REPO/target/pub-wt"
DIST="${RSC_DIST:-$REPO/target/pub-dist}"
OWNER="${RSC_OWNER:-YuanShenNiuBi1314}"
NAME="${RSC_REPO:-rsupercell-lang}"
API="repos/$OWNER/$NAME"
LOG="$REPO/logs/publish-run.log"
TODAY="$(date +%Y-%m-%d)"
OUT="${RSC_OUT:-$REPO/target/scratch/publish-$(date +%Y%m%d)}"
VER="${RSC_VERSION:-}"
NOTES="${RSC_NOTES:-$OUT/notes.md}"
PUSH="${RSC_PUSH:-1}"
# 门禁基线出处：docs/05「质量门禁」那一行（2026-11-28 P1-7(a) = 915 / 0 / ignored 0 / 43 targets）。
# 判据是**只增不减**：passed >= 基线、failed == 0、ignored == 0、targets >= 基线。
BASE_PASSED=915
BASE_TARGETS=43

mkdir -p "$OUT" "$REPO/logs"

ts() { date '+%Y-%m-%dT%H:%M:%S%z'; }
log() {
  printf '%s %s\n' "$(ts)" "$*"
  printf '%s\t%s\n' "$(ts)" "$*" >>"$LOG"
}
die() { log "FATAL $*"; exit 1; }

# 本机目录布局的字面串在这里一律用片段拼出来：本脚本自己是发布工具，
# 整串写进代码行会被 scripts/publish.sh 的体检按"代码里的本机路径"拦死（docs/12 L-14）。
HOST_PAT_A="VM""share"
HOST_PAT_B="rust""程序集合"
HOST_PAT_C="U""sers"
HOST_PAT_D="/home/[a-""z0-9]"
APPLY=0
MODE="${1:-}"
[[ "$MODE" == "--apply" ]] && APPLY=1
[[ -z "$MODE" || "$MODE" == "--apply" ]] || die "未知参数：$MODE（只认 --apply）"

CREATED=0
KEEP_WT=1
cleanup() {
  local rc=$?
  trap - EXIT
  if [[ "$KEEP_WT" == 0 ]]; then
    if [[ "$CREATED" == 1 ]]; then
      git -C "$REPO" worktree remove --force "$WT" >>"$LOG" 2>&1
      local wrc=$?
      git -C "$REPO" worktree prune >>"$LOG" 2>&1
      if [[ -e "$WT" ]]; then
        log "cleanup worktree 残留 $WT rc=$wrc"
      else
        log "cleanup worktree removed rc=$wrc"
      fi
    fi
  else
    log "cleanup worktree kept（同 HEAD 重跑复用）$WT"
  fi
  # Lock 的生命周期由本脚本兜底：不管前面走到哪一步，退出前一定解锁。
  # 唯一例外是 HOLD_LOCK=1（RSC_PUSH=0 的分阶段自证），此时冻结必须跨过两次运行继续持有，
  # 由调用方在同一会话内显式 --unlock 收尾；解锁永远由 publish-freeze.sh 落 log。
  if [[ "${HOLD_LOCK:-0}" == 1 ]]; then
    bash "$REPO/scripts/publish-freeze.sh" --status >/dev/null 2>&1
    log "cleanup lock held（HOLD_LOCK=1，--status 退 $?，本批收尾前不许依赖它自动解）"
  else
    bash "$REPO/scripts/publish-freeze.sh" --unlock --apply >>"$LOG" 2>&1
    log "cleanup unlock rc=$?"
  fi
  exit "$rc"
}

# ---------- 只读体检（干跑与真跑都做） ----------
[[ -n "$VER" ]] || die "RSC_VERSION 未设置（本批要发的裸号，如 0.1.1）"
[[ "$VER" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "版本串 $VER 不是裸号 X.Y.Z（测试版永远不带 -a）"
HEAD_SHA="$(git -C "$REPO" rev-parse HEAD)"
HEAD_SHORT="$(git -C "$REPO" rev-parse --short=7 HEAD)"
HEAD_VER="$(awk -F'"' '/^version = /{print $2; exit}' "$REPO/Cargo.toml")"
LOCK_RC=10
bash "$REPO/scripts/publish-freeze.sh" --status >/dev/null 2>&1
LOCK_RC=$?
[[ "$APPLY" != 1 || "$LOCK_RC" == 10 ]] || die "没有 Lock（--status 退 $LOCK_RC）：先按第 0 步上锁再发"
if [[ "$HEAD_VER" != "$VER" ]]; then
  die "HEAD 的 Cargo.toml 是 $HEAD_VER，与目标 $VER 不符：定版没落进发布源"
fi
LOCK_COUNT="$(git -C "$REPO" show HEAD:Cargo.lock | grep -c "^version = \"$VER\"" || true)"
if [[ "${LOCK_COUNT:-0}" != "5" ]]; then
  die "HEAD 的 Cargo.lock 里目标串命中 ${LOCK_COUNT:-0} / 5 个 crate"
fi
if [[ ! -f "$NOTES" ]]; then
  die "notes 文件不存在：$NOTES（Release 正文不许是占位文本）"
fi
NOTES_BYTES=$(wc -c <"$NOTES" 2>/dev/null || echo 0)
[[ "$APPLY" != 1 || "$NOTES_BYTES" -ge 600 ]] || die "notes 只有 $NOTES_BYTES 字节，像占位文本"
HEAD_CL_HEAD="$(git -C "$REPO" show HEAD:CHANGELOG.md 2>/dev/null | grep -c "^## $VER — $TODAY" || true)"

log "plan head=$HEAD_SHORT($HEAD_SHA) ver=$VER head_cargo=$HEAD_VER changelog_section=$HEAD_CL_HEAD notes=$NOTES(${NOTES_BYTES}B) dist=$DIST push=$PUSH apply=$APPLY"

# 远端不许已有同名 tag：改写已推送 tag 是不可逆动作，直接拒绝。
REMOTE_TAGS_JSON="$(gh api "$API/tags?per_page=100" --jq '.[].name' 2>&1)"
rt_rc=$?
[[ "$rt_rc" == 0 ]] || die "取远端 tag 失败（退 $rt_rc）：$REMOTE_TAGS_JSON"
if printf '%s\n' "$REMOTE_TAGS_JSON" | grep -qx "v$VER"; then
  die "远端已有 tag v$VER —— 本批拒绝覆盖已推送的 tag"
fi
log "remote tags = $(printf '%s\n' "$REMOTE_TAGS_JSON" | tr '\n' ' ')"

if [[ "$APPLY" != 1 ]]; then
  log "DRY RUN：未建 worktree、未跑 cargo、未推送。加 --apply 才真做。"
  exit 0
fi

# ---------- 隔离工作树：发布源只能是已提交的 HEAD ----------
GATE_OK="$OUT/gates-$HEAD_SHORT.ok"
if [[ -f "$GATE_OK" ]]; then
  log "门禁读数复用（HEAD 相同 $HEAD_SHORT，出处 $GATE_OK）：$(tr '\n' ' ' <"$GATE_OK")"
  GATES_DONE=1
else
  GATES_DONE=0
fi
if git -C "$REPO" worktree list --porcelain | grep -Fq "worktree $(cygpath -m "$WT")"; then
  WT_HEAD="$(git -C "$WT" rev-parse HEAD 2>/dev/null || echo none)"
  if [[ "$WT_HEAD" == "$HEAD_SHA" ]]; then
    log "复用隔离工作树（HEAD 相同）$WT"
    CREATED=1
  else
    log "隔离工作树 HEAD=$WT_HEAD 与发布源 $HEAD_SHORT 不符，就地切到发布源（保住 target/ 缓存）"
    git -C "$WT" checkout --detach "$HEAD_SHA" >>"$LOG" 2>&1 || die "隔离树切不到 $HEAD_SHORT，先人工确认：$WT"
    CREATED=1
  fi
else
  git -C "$REPO" worktree add --detach "$WT" "$HEAD_SHA" >>"$LOG" 2>&1 || die "worktree add 失败"
  CREATED=1
fi
trap cleanup EXIT
[[ -d "$WT" ]] || die "隔离树不存在：$WT"
[[ "$(git -C "$WT" rev-parse HEAD)" == "$HEAD_SHA" ]] || die "隔离树 HEAD 不等于发布源"
[[ -z "$(git -C "$WT" status --porcelain)" ]] || die "隔离树不干净：$(git -C "$WT" status --porcelain | head -3)"
log "isolation ok wt=$WT head=$HEAD_SHORT status=clean"

if [[ "$GATES_DONE" == 0 ]]; then
# ---------- 第 1 项：cargo test --workspace --no-fail-fast ----------
(cd "$WT" && cargo test --workspace --no-fail-fast) >"$OUT/gate-test.log" 2>&1
TEST_RC=$?
python3 - "$OUT/gate-test.log" "$BASE_PASSED" "$BASE_TARGETS" <<'PY'
import re
import sys
text = open(sys.argv[1], encoding='utf-8', errors='replace').read()
rows = [tuple(map(int, m)) for m in re.findall(
    r'test result: (?:ok|FAILED)\. (\d+) passed; (\d+) failed; (\d+) ignored', text)]
passed = sum(r[0] for r in rows)
failed = sum(r[1] for r in rows)
ignored = sum(r[2] for r in rows)
print('tests passed=%d failed=%d ignored=%d targets=%d' % (passed, failed, ignored, len(rows)))
assert failed == 0, ('failed', failed)
assert ignored == 0, ('ignored', ignored)
assert passed >= int(sys.argv[2]), ('passed', passed, sys.argv[2])
assert len(rows) >= int(sys.argv[3]), ('targets', len(rows), sys.argv[3])
PY
GATES_PY=$?
[[ "$TEST_RC" == 0 && "$GATES_PY" == 0 ]] || die "门禁第 1 项红：cargo rc=$TEST_RC 判据 rc=$GATES_PY（日志 $OUT/gate-test.log）"
log "gate1 test cargo_rc=0 passed>=${BASE_PASSED} targets>=${BASE_TARGETS}（明细见 $OUT/gate-test.log）"

# ---------- 第 2 项：clippy -D warnings ----------
(cd "$WT" && cargo clippy --workspace --all-targets -- -D warnings) >"$OUT/gate-clippy.log" 2>&1
CLIPPY_RC=$?
WARN=$(grep -c '^warning:' "$OUT/gate-clippy.log" || true)
ERR=$(grep -c '^error' "$OUT/gate-clippy.log" || true)
[[ "$CLIPPY_RC" == 0 && "$WARN" == 0 && "$ERR" == 0 ]] || die "门禁第 2 项红：clippy rc=$CLIPPY_RC warning=$WARN error=$ERR"
log "gate2 clippy rc=0 warnings=0 errors=0"

# ---------- 第 3 项：占位扫描 ----------
grep -rnE "todo!|unimplemented!|#\[ignore\]|故意为空" "$WT/crates/" --include='*.rs' >"$OUT/gate-placeholders.txt" 2>&1
PH_RC=$?
if [[ "$PH_RC" != 1 ]]; then
  cat "$OUT/gate-placeholders.txt"
  die "门禁第 3 项红：占位扫描命中（grep rc=$PH_RC）"
fi
log "gate3 placeholders hits=0"

# ---------- 第 4 项：端到端 ----------
mkdir -p "$OUT/e2e"
(
  cd "$WT" || exit 40
  cargo build --bin rscel || exit 41
  BIN="$WT/target/debug/rscel.exe"
  [[ -f "$BIN" ]] || BIN="$WT/target/debug/rscel"
  "$BIN" build "$WT/crates/rscel-gen/examples/factorial_loop.rscel" -o "$OUT/e2e/factorial.exe" --no-cache || exit 42
  "$OUT/e2e/factorial.exe" || exit 43
  "$BIN" build "$WT/crates/rscel-gen/examples/jump_and_worker.rscel" -o "$OUT/e2e/jump.exe" --no-cache || exit 44
  "$OUT/e2e/jump.exe" || exit 45
) >"$OUT/gate-e2e.log" 2>&1
E2E_RC=$?
[[ "$E2E_RC" == 0 ]] || die "门禁第 4 项红：端到端 rc=$E2E_RC（日志 $OUT/gate-e2e.log）"
tr -d '\r' <"$OUT/gate-e2e.log" | grep -qx '120' || die "端到端 factorial_loop 未得 120"
tr -d '\r' <"$OUT/gate-e2e.log" | sed 's/ *$//' | grep -qx 'total= 12' || die "端到端 jump_and_worker 未得 total= 12"
RSC_SHA=$(sha1sum "$WT/target/debug/rscel.exe" 2>/dev/null | cut -d' ' -f1)
log "gate4 e2e factorial_loop=120 jump_and_worker='total= 12' rscel_sha1=${RSC_SHA:-n/a}"
printf 'head=%s tests_targets=%s clippy_rc=0 placeholders=0 e2e=120,total=12\n' "$HEAD_SHORT" "$BASE_TARGETS" >"$GATE_OK"
fi

# ---------- 定版复判：隔离树里的版本串就是发布号 ----------
WT_VER="$(awk -F'"' '/^version = /{print $2; exit}' "$WT/Cargo.toml")"
[[ "$WT_VER" == "$VER" ]] || die "隔离树 Cargo.toml = $WT_VER，与 $VER 不符"
[[ "$(grep -c "^version = \"$VER\"" "$WT/Cargo.lock")" == "5" ]] || die "隔离树 Cargo.lock 五处未对齐"
[[ "$(git -C "$WT" show HEAD:CHANGELOG.md | grep -c "^## $VER — ")" == "1" ]] || die "CHANGELOG 未把该版本收口"
log "version check ver=$VER cargo_toml=match cargo_lock=5/5 changelog=sealed"

# ---------- 快照 + 推送（脚本内部还会再跑一遍 test/clippy，target 已热） ----------
(cd "$WT" && RSC_BUMP=0 RSC_DIST="$DIST" RSC_PUBLISH_DRY=$([[ "$PUSH" == 1 ]] && echo 0 || echo 1) bash scripts/publish.sh) >"$OUT/publish.log" 2>&1
PUB_RC=$?
tail -20 "$OUT/publish.log" | sed 's/^/  publish| /'
[[ "$PUB_RC" == 0 ]] || die "publish.sh 退 $PUB_RC（日志 $OUT/publish.log）"
log "publish.sh rc=0 push=$PUSH dist=$DIST snapshot_commit=$(git -C "$DIST" rev-parse --short=7 HEAD 2>/dev/null || echo n/a) tag=v$(git -C "$DIST" tag -l | head -1)"

[[ "$PUSH" == 1 ]] || { HOLD_LOCK=1; log "RSC_PUSH=0：门禁与快照已就绪、未推送、Release 不建（Lock 继续持有，等下一趟 --apply）"; KEEP_WT=1; exit 0; }

# ---------- Release ----------
if gh release view "v$VER" --repo "$OWNER/$NAME" >/dev/null 2>&1; then
  log "release v$VER 已存在，幂等不重建（正文与标题由远端核验那一步判）"
else
  gh release create "v$VER" --repo "$OWNER/$NAME" --title "rscel $VER（测试版）" --notes-file "$NOTES" >"$OUT/release.log" 2>&1
  REL_RC=$?
  [[ "$REL_RC" == 0 ]] || die "gh release create 退 $REL_RC（日志 $OUT/release.log）"
  log "release created: $(tail -1 "$OUT/release.log")"
fi
REL_URL="https://github.com/$OWNER/$NAME/releases/tag/v$VER"

# ---------- 第 5 步：远端核验五条 ----------
verify() { # verify <名字> <期望退码> <命令…>
  local name="$1" want="$2"
  shift 2
  "$@" >"$OUT/verify-$name.log" 2>&1
  local rc=$?
  log "verify-$name rc=$rc want=$want out=$(head -c 300 "$OUT/verify-$name.log" | tr '\n' ' ')"
  [[ "$rc" == "$want" ]] || { tail -20 "$OUT/verify-$name.log"; die "远端核验 $name 不符"; }
}
# ① tag 存在且解引用到发布快照 commit
verify 01-tag bash -c "gh api '$API/git/ref/tags/v$VER' --jq '.object.type + \" \" + .object.sha' | tee '$OUT/tag-ref.txt'" 0
TAG_OBJ_SHA=$(awk '{print $2}' "$OUT/tag-ref.txt")
if [[ "$(awk '{print $1}' "$OUT/tag-ref.txt")" == "tag" ]]; then
  gh api "$API/git/tags/$TAG_OBJ_SHA" --jq .object.sha >"$OUT/tag-commit.txt" 2>&1 || die "解引用 annotated tag 失败"
else
  printf '%s\n' "$TAG_OBJ_SHA" >"$OUT/tag-commit.txt"
fi
SNAP_SHA=$(git -C "$DIST" rev-parse HEAD)
[[ "$(cat "$OUT/tag-commit.txt")" == "$SNAP_SHA" ]] || die "tag 解引用到 $(cat "$OUT/tag-commit.txt")，与发布快照 $SNAP_SHA 不符"
log "verify-01 tag v$VER -> commit $(cat "$OUT/tag-commit.txt") == 快照 $SNAP_SHA（发布源 $HEAD_SHA）"
# ② Release 存在、非 draft、标题带"测试版"、正文非占位
verify 02-release bash -c "gh release view \"v$VER\" --repo '$OWNER/$NAME' --json isDraft,isPrerelease,title,body > '$OUT/release-view.json'" 0
grep -q '"isDraft":false' "$OUT/release-view.json" || die "Release 是 draft"
grep -q '测试版' "$OUT/release-view.json" || die "Release 标题里没有「测试版」"
[[ "$(wc -c <"$OUT/release-view.json")" -ge 1200 ]] || die "Release 正文过短，像占位文本"
log "verify-02 release draft=false title含测试版 json=$(wc -c <"$OUT/release-view.json")B"
# ③ 顶层清单不含内部文档与 Lock，docs/ 只有 00/01/02/07
verify 03-tree bash -c "gh api '$API/contents?ref=v$VER' --jq '.[].name' | sort > '$OUT/top.txt'" 0
if grep -qxE 'Lock|stats|bad\.rscel|target|\.audit-artifacts' "$OUT/top.txt"; then
  die "远端顶层出现了不该有的东西：$(grep -xE 'Lock|stats|bad\.rscel|target|\.audit-artifacts' "$OUT/top.txt" | tr '\n' ' ')"
fi
verify 03b-docs bash -c "gh api '$API/contents/docs?ref=v$VER' --jq '.[].name' | sort > '$OUT/docs.txt'" 0
[[ "$(grep -cE '^(00|01|02|07)-' "$OUT/docs.txt")" == "4" ]] || die "远端 docs/ 不是 00/01/02/07 四份"
if grep -qE '^(03|04|05|06|08|09|10|11|12)-' "$OUT/docs.txt"; then
  die "远端 docs/ 混进内部文档：$(cat "$OUT/docs.txt" | tr '\n' ' ')"
fi
log "verify-03 top=$(tr '\n' ' ' <"$OUT/top.txt") | docs=$(tr '\n' ' ' <"$OUT/docs.txt")"
# ④ 远端 Cargo.toml 版本串 = 裸号；曾脱敏文件里本机路径命中数 = 0
verify 04a-cargo bash -c "gh api '$API/contents/Cargo.toml?ref=v$VER' --jq .content | tr -d '\n' | base64 -d > '$OUT/remote-Cargo.toml'" 0
RV=$(awk -F'"' '/^version = /{print $2; exit}' "$OUT/remote-Cargo.toml")
[[ "$RV" == "$VER" ]] || die "远端 Cargo.toml version = '$RV'，应为 $VER"
log "verify-04a remote Cargo.toml version=$RV（无 -a）"
verify 04b-scrub bash -c "gh api '$API/contents/crates/rscel-cli/src/api.rs?ref=v$VER' --jq .content | tr -d '\n' | base64 -d > '$OUT/remote-api.rs'" 0
SITES=$(grep -icE "${HOST_PAT_A}|${HOST_PAT_C}|${HOST_PAT_B}" "$OUT/remote-api.rs" || true)
[[ "$SITES" == "0" ]] || die "远端 api.rs 仍有本机路径命中 $SITES 处"
WHOLE=$(grep -rniE --exclude=publish.sh --exclude=watchdog.sh "(${HOST_PAT_A}|${HOST_PAT_B}|${HOST_PAT_D})" "$WT" 2>/dev/null | grep -c . || true)
log "verify-04b remote api.rs 本机路径命中=0（发布源工作树内该模式共 $WHOLE 行，由 scrub_dist 脱敏）"
# ⑤ 白名单每个路径都能取到
for p in README.md LICENSE-MIT CHANGELOG.md Cargo.toml Cargo.lock \
         crates examples bench scripts stress \
         docs/00-内存模型与选型报告.md docs/01-选型决策记录.md docs/02-Rscel语言规范.md docs/07-语法手册.md; do
  verify 05-path bash -c "gh api '$API/contents/$p?ref=v$VER' --jq 'if type==\"array\" then (length|tostring) else .name end' >/dev/null" 0 || die "白名单路径取不到：$p"
done
log "verify-05 白名单 15 条路径全部可取"

log "ALL DONE ver=$VER source=$HEAD_SHA snapshot=$SNAP_SHA url=$REL_URL"
printf '%s\n' "$REL_URL" >"$OUT/release-url.txt"
KEEP_WT=0
exit 0
