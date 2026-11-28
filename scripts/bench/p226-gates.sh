#!/usr/bin/env bash
# P2-㉖：以开工 WIP 为基线生成单因素补丁，在 HEAD 隔离树证红、验收并跑四项门禁。
set -euo pipefail
REPO="$(cd "$(dirname "$0")/../.." && pwd)"
WT="$REPO/target/wt-p226-gates"
ROOT="$REPO/target/scratch/batch-p226"
LOG="$REPO/logs/p226_gates.log"
APPLY=0
RED_ONLY=0
while [[ $# -gt 0 ]]; do
  case "$1" in
    --apply) APPLY=1; shift ;;
    --red-only) RED_ONLY=1; shift ;;
    *) echo "未知参数：$1" >&2; exit 64 ;;
  esac
done
if [[ "$APPLY" != 1 ]]; then
  echo "干跑（零写入）：从 WIP 快照提取 P2-㉖ 增量，在 HEAD 隔离树跑 3 红 / 4 绿探针、双二进制 cmp 与四项门禁。"
  echo "工作树由本脚本创建，并只在 EXIT trap 移除；不加 --apply 不建目录、不写日志、不编译。"
  exit 0
fi
[[ ! -f "$REPO/Lock" ]] || { echo "检测到 Lock，本班次放弃，等下一次调度"; exit 10; }
RUNNING=$(powershell -NoProfile -Command '$p=@(Get-Process cargo,rustc,rscel -ErrorAction SilentlyContinue); Write-Output $p.Count' | tr -d '\r')
[[ "$RUNNING" == 0 ]] || { echo "cargo/rustc/rscel 仍在运行（$RUNNING），本班次等它们结束后再跑" >&2; exit 75; }
if git -C "$REPO" show HEAD:crates/rscel-gen/src/codegen.rs | grep -F 'fn keyed_args(' >/dev/null; then
  echo "P2-㉖ 已在 HEAD，幂等零写入跳过"
  exit 0
fi
if git -C "$REPO" worktree list --porcelain | grep -Fq "worktree $(cygpath -m "$WT")"; then
  echo "隔离工作树已存在，拒绝覆盖：$WT" >&2
  exit 66
fi
[[ ! -e "$WT" ]] || { echo "隔离路径已存在，拒绝覆盖：$WT" >&2; exit 66; }
for f in codegen.rs gen_smoke.rs lib.rs docs-02.md README.md; do
  [[ -f "$ROOT/baseline/$f" ]] || { echo "缺少开工快照：$f" >&2; exit 66; }
done
[[ -f "$ROOT/tests.patch" ]] || { echo "缺少证红补丁：$ROOT/tests.patch" >&2; exit 66; }

mkdir -p "$REPO/logs" "$ROOT"
log() { printf '%s %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$*" >> "$LOG"; }
CREATED=0
cleanup() {
  local rc=$?
  trap - EXIT
  if [[ "$CREATED" == 1 ]]; then
    if git -C "$REPO" worktree remove --force "$WT" >>"$LOG" 2>&1; then
      log "cleanup worktree remove rc=0"
    else
      local cleanup_rc=$?
      log "cleanup worktree remove rc=$cleanup_rc"
      rc=1
    fi
    git -C "$REPO" worktree prune >>"$LOG" 2>&1
    if [[ -d "$WT" ]]; then
      log "cleanup FAIL residual=$WT"
      rc=1
    else
      log "cleanup residual=0"
    fi
  fi
  exit "$rc"
}
trap cleanup EXIT
log "apply begin head=$(git -C "$REPO" rev-parse HEAD) running=$RUNNING"

python - "$REPO" "$ROOT" <<'PY'
from pathlib import Path
import difflib
import sys
repo, root = map(Path, sys.argv[1:])
pairs = [
    ('codegen.rs', 'crates/rscel-gen/src/codegen.rs'),
    ('gen_smoke.rs', 'crates/rscel-gen/tests/gen_smoke.rs'),
    ('lib.rs', 'crates/rscel-gen/src/lib.rs'),
    ('docs-02.md', 'docs/02-Rscel语言规范.md'),
    ('README.md', 'README.md'),
]
chunks = []
for base, rel in pairs:
    before = (root / 'baseline' / base).read_bytes().decode('utf-8')
    after = (repo / rel).read_bytes().decode('utf-8')
    assert '\r\n' not in before and '\r\n' not in after, f'CRLF 污染：{rel}'
    if before != after:
        chunks.append(''.join(difflib.unified_diff(
            before.splitlines(True), after.splitlines(True),
            fromfile=f'a/{rel}', tofile=f'b/{rel}',
        )))
patch = ''.join(chunks)
assert patch, '没有 P2-㉖ 增量'
for wip in ('expansion_tail_ok', 'expansion_part_is_inert', 'expansion_stmt_count',
            'block_tail_hot_cell_is_expanded', 'nested_block_tail_hot_cell_is_expanded'):
    assert wip not in patch, f'补丁混入 P1-38③ WIP：{wip}'
assert 'library_exit_contract_' in patch
(root / 'p226.patch').write_text(patch, encoding='utf-8', newline='\n')
print(f'p226.patch lines={len(patch.splitlines())} bytes={len(patch.encode("utf-8"))}')
PY

git -C "$REPO" worktree add --detach "$WT" HEAD >>"$LOG" 2>&1
CREATED=1
(
  cd "$WT"
  cargo build --bin rscel
) >"$ROOT/build-before.log" 2>&1
cp "$WT/target/debug/rscel.exe" "$ROOT/rscel-before.exe"
log "before binary sha1=$(sha1sum "$ROOT/rscel-before.exe" | cut -d' ' -f1)"

mkdir -p "$ROOT/library-probe/src"
cat >"$ROOT/library-probe/Cargo.toml" <<'TOML'
[package]
name = "p226-library-probe"
version = "0.0.0"
edition = "2021"

[workspace]

[dependencies]
rscel-parser = { path = "../../../wt-p226-gates/crates/rscel-parser" }
rscel-gen = { path = "../../../wt-p226-gates/crates/rscel-gen" }
TOML
cat >"$ROOT/library-probe/src/main.rs" <<'RS'
use rscel_parser::parse_program;

fn main() {
    let src = "entry main;\n\ncell main;\nreceive(n: i64);\nexit go with(n - 1);\n";
    let parsed = parse_program(src, 0);
    assert!(!parsed.has_errors(), "{:#?}", parsed.diagnostics);
    let generated = rscel_gen::generate(&parsed.program).rust_source;
    let out = std::env::args().nth(1).expect("输出路径");
    std::fs::write(out, generated).expect("写生成物");
}
RS
(
  CARGO_TARGET_DIR="$ROOT/probe-target" cargo run -q --manifest-path "$ROOT/library-probe/Cargo.toml" -- "$ROOT/library-before.rs"
) >"$ROOT/library-before.log" 2>&1
set +e
rustc --edition=2021 --emit=metadata "$ROOT/library-before.rs" -o "$ROOT/library-before.rmeta" >"$ROOT/library-before-rustc.log" 2>&1
BEFORE_RUSTC_RC=$?
set -e
[[ "$BEFORE_RUSTC_RC" != 0 ]]
grep -Fq '_0: v_a - 1' "$ROOT/library-before.rs"
grep -Fq 'E0560' "$ROOT/library-before-rustc.log"
log "library before rustc_rc=$BEFORE_RUSTC_RC shape=E0560/_0"

git -C "$WT" apply "$ROOT/tests.patch" >>"$LOG" 2>&1
set +e
(
  cd "$WT"
  cargo test -p rscel-gen --test gen_smoke library_exit_contract_ -- --nocapture
) >"$ROOT/probe-red.log" 2>&1
RED_RC=$?
set -e
python - "$ROOT/probe-red.log" "$RED_RC" <<'PY'
import re
import sys
text = open(sys.argv[1], encoding='utf-8', errors='replace').read()
rows = [tuple(map(int, m)) for m in re.findall(r'test result: (?:ok|FAILED)\. (\d+) passed; (\d+) failed;', text)]
print('library exit contract before fix:', rows, 'cargo_rc=' + sys.argv[2])
assert int(sys.argv[2]) != 0
assert sum(r[0] for r in rows) == 1 and sum(r[1] for r in rows) == 3, rows
for name in (
    'library_exit_contract_rejects_expression_without_key',
    'library_exit_contract_rejects_nested_expression_without_key',
    'library_exit_contract_rejects_mixed_keyed_and_unkeyed_outputs',
):
    assert name in text, name
PY
log "probe red rc=$RED_RC green=1 red=3"
if [[ "$RED_ONLY" == 1 ]]; then
  echo '证红完成：绿 1 / 红 3；隔离树将由 trap 移除。'
  exit 0
fi

git -C "$WT" show HEAD:crates/rscel-gen/tests/gen_smoke.rs >"$WT/crates/rscel-gen/tests/gen_smoke.rs"
git -C "$WT" apply "$ROOT/p226.patch" >>"$LOG" 2>&1
(
  cd "$WT"
  cargo test -p rscel-gen --test gen_smoke library_exit_contract_ -- --nocapture
) >"$ROOT/probe-green.log" 2>&1
python - "$ROOT/probe-green.log" <<'PY'
import re
import sys
text = open(sys.argv[1], encoding='utf-8', errors='replace').read()
rows = [tuple(map(int, m)) for m in re.findall(r'test result: ok\. (\d+) passed; (\d+) failed;', text)]
print('library exit contract after fix:', rows)
assert sum(r[0] for r in rows) == 4 and sum(r[1] for r in rows) == 0, rows
PY
log "probe green rc=0 green=4 red=0"

(
  cd "$WT"
  cargo build --bin rscel
) >"$ROOT/build-after.log" 2>&1
cp "$WT/target/debug/rscel.exe" "$ROOT/rscel-after.exe"
log "after binary sha1=$(sha1sum "$ROOT/rscel-after.exe" | cut -d' ' -f1)"
(
  CARGO_TARGET_DIR="$ROOT/probe-target" cargo run -q --manifest-path "$ROOT/library-probe/Cargo.toml" -- "$ROOT/library-after.rs"
) >"$ROOT/library-after.log" 2>&1
set +e
rustc --edition=2021 --emit=metadata "$ROOT/library-after.rs" -o "$ROOT/library-after.rmeta" >"$ROOT/library-after-rustc.log" 2>&1
AFTER_RUSTC_RC=$?
set -e
[[ "$AFTER_RUSTC_RC" != 0 ]]
grep -Fq 'compile_error!' "$ROOT/library-after.rs"
grep -Fq '缺少键名' "$ROOT/library-after.rs"
grep -Fq 'n - 1 -> <键名>' "$ROOT/library-after.rs"
! grep -Fq '_0:' "$ROOT/library-after.rs"
! grep -Fq 'E0560' "$ROOT/library-after-rustc.log"
log "library after rustc_rc=$AFTER_RUSTC_RC shape=compile_error/缺少键名"

bash "$REPO/scripts/bench/cmp6.sh" --apply --tag batch-p226 \
  --before "$ROOT/rscel-before.exe" --after "$ROOT/rscel-after.exe" >"$ROOT/cmp6.log" 2>&1
grep -Fq 'rows=60 diffs=0' "$ROOT/cmp6.log"
log 'cmp6 rows=60 diffs=0'

set +e
(
  cd "$WT"
  cargo test --workspace --no-fail-fast
) >"$ROOT/gate-test-isolated.log" 2>&1
TEST_RC=$?
set -e
log "test rc=$TEST_RC"
[[ "$TEST_RC" == 0 ]] || { tail -80 "$ROOT/gate-test-isolated.log"; exit "$TEST_RC"; }
python - "$ROOT/gate-test-isolated.log" <<'PY'
import re
import sys
text = open(sys.argv[1], encoding='utf-8', errors='replace').read()
rows = [tuple(map(int, m)) for m in re.findall(r'test result: ok\. (\d+) passed; (\d+) failed; (\d+) ignored', text)]
print('tests passed=%d failed=%d ignored=%d targets=%d' % (sum(r[0] for r in rows), sum(r[1] for r in rows), sum(r[2] for r in rows), len(rows)))
assert len(rows) == 43, len(rows)
assert sum(r[0] for r in rows) == 901, rows
assert sum(r[1] for r in rows) == sum(r[2] for r in rows) == 0, rows
PY

set +e
(
  cd "$WT"
  cargo clippy --workspace --all-targets -- -D warnings
) >"$ROOT/gate-clippy-isolated.log" 2>&1
CLIPPY_RC=$?
set -e
WARNINGS=$(grep -c '^warning:' "$ROOT/gate-clippy-isolated.log" || true)
log "clippy rc=$CLIPPY_RC warnings=$WARNINGS"
[[ "$CLIPPY_RC" == 0 && "$WARNINGS" == 0 ]] || { tail -80 "$ROOT/gate-clippy-isolated.log"; exit 1; }
if grep -rnE "todo!|unimplemented!|#\[ignore\]|故意为空" "$WT/crates/" --include='*.rs' >"$ROOT/placeholders.txt"; then
  log 'placeholder scan FAILED'
  cat "$ROOT/placeholders.txt"
  exit 1
fi
log 'placeholder scan hits=0'

mkdir -p "$ROOT/e2e"
set +e
(
  set -e
  cd "$WT"
  cargo build --bin rscel
  BIN="$WT/target/debug/rscel.exe"
  "$BIN" build "$WT/crates/rscel-gen/examples/factorial_loop.rscel" -o "$ROOT/e2e/factorial.exe" --no-cache
  "$ROOT/e2e/factorial.exe"
  "$BIN" build "$WT/crates/rscel-gen/examples/jump_and_worker.rscel" -o "$ROOT/e2e/jump.exe" --no-cache
  "$ROOT/e2e/jump.exe"
) >"$ROOT/e2e/build-and-run.log" 2>&1
E2E_RC=$?
set -e
[[ "$E2E_RC" == 0 ]] || { tail -80 "$ROOT/e2e/build-and-run.log"; exit "$E2E_RC"; }
tr -d '\r' <"$ROOT/e2e/build-and-run.log" | grep -qx '120'
tr -d '\r' <"$ROOT/e2e/build-and-run.log" | sed 's/ *$//' | grep -qx 'total= 12'
log 'e2e factorial_loop=120 jump_and_worker=total= 12 build/run rc=0'
printf 'probe red=3 green=1\nprobe green=4 red=0\nlibrary before=E0560/_0 after=compile_error\ncmp6 rows=60 diffs=0\ntests passed=901 failed=0 ignored=0 targets=43\nclippy rc=0 warnings=0\nplaceholders=0\nfactorial_loop=120\njump_and_worker=total= 12\n' | tee "$ROOT/summary.txt"
