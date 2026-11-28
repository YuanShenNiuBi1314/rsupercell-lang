#!/usr/bin/env bash
set -euo pipefail
REPO="$(cd "$(dirname "$0")/../.." && pwd)"
LOG="$REPO/logs/p138_stage0.log"
ROOT="$REPO/target/scratch/batch-p138-stage0"
if [[ "${1:-}" != "--apply" || $# != 1 ]]; then
  echo '干跑（零写入）：校验 P1-38③ 夹具只动尾形状，并编译运行 ab.sh 的 V00–V09 模板。'
  echo '不采性能、不暂停定时任务、不改 docs/06；确认后使用 --apply。'
  exit 0
fi
[[ ! -f "$REPO/Lock" ]] || { echo '检测到 Lock，本轮零写入退出'; exit 10; }
RUNNING=$(powershell -NoProfile -Command '$p=@(Get-Process cargo,rustc,rscel -ErrorAction SilentlyContinue); Write-Output $p.Count' | tr -d '\r')
[[ "$RUNNING" == 0 ]] || { echo "cargo/rustc/rscel 仍在运行（$RUNNING）" >&2; exit 75; }
mkdir -p "$REPO/logs" "$ROOT"
log() { printf '%s %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$*" >> "$LOG"; }
log "apply begin head=$(git -C "$REPO" rev-parse HEAD) running=$RUNNING"
python - "$REPO" <<'PY' | tee "$ROOT/fixture-check.txt"
from pathlib import Path
import sys
repo = Path(sys.argv[1])

def body(name):
    raw = (repo / 'bench' / name).read_bytes()
    assert b'\r\n' not in raw, f'CRLF 污染：{name}'
    lines = [line for line in raw.decode('utf-8').splitlines() if line.strip() and not line.lstrip().startswith('//')]
    return lines

opaque = body('loop_sum_opaque.rscel')
blocktail = body('loop_sum_blocktail.rscel')
assert opaque.count('exit go with();') == 1
assert blocktail.count('{ exit go with(); }') == 1
normalized = ['exit go with();' if line == '{ exit go with(); }' else line for line in blocktail]
assert normalized == opaque, '尾形状夹具不只差一处'
assert any('std::hint::black_box(1000000000i64)' in line for line in opaque)
assert sum('checksum=' in line for line in opaque) == 1
print('fixture_factor=tail_shape_only corpus=2 checksum_field=1 limit=1000000000')
PY
RSC_AB_DIR="$ROOT/templates" bash "$REPO/scripts/bench/ab.sh" --template-smoke --apply 2>&1 | tee "$ROOT/template-smoke.txt"
grep -Fq 'variants=10 compiled=10 checksum=1249999975000000 elapsed_fields=10' "$ROOT/template-smoke.txt"
printf 'performance=not_measured reason=no_supported_local_task_pause_interface\n' | tee "$ROOT/status.txt"
log 'stage0 fixture tail_shape_only template_variants=10 checksum=1249999975000000 performance=not_measured'
