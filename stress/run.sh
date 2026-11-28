#!/usr/bin/env bash
# 压力测试总入口。默认**干跑**（只打印每类要测什么，一个被测进程都不起），
# 加 --apply 才真跑 —— 这条规矩来自批次约定：任何有风险的动作都要能先看清单。
#
#   bash stress/run.sh                      # 干跑：列全套计划
#   bash stress/run.sh --apply              # 真跑：六类全跑，报告写 stress/REPORT-<label>.md
#   bash stress/run.sh --apply --only 02,06 # 只跑两类
#   RSC_STRESS_ITEMS=2000000 bash stress/run.sh --apply   # 饱和跑法（放大样本）
#
# 读数的落法：逐条 PASS/FAIL/SKIP 进 stdout，同时追加 logs/stress-<label>.log；
# 汇总（含被测版本号）写 stress/REPORT-<label>.md。没有读数的"测过了"不算做过。
set -uo pipefail
STRESS_DIR="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$STRESS_DIR/.." && pwd)"
cd "$ROOT"

APPLY=0
ONLY=""
LABEL="${RSC_STRESS_LABEL:-$(date +%Y%m%d-%H%M%S)}"
while [[ $# -gt 0 ]]; do
  case "$1" in
    --apply) APPLY=1 ;;
    --only) ONLY="${2:-}"; shift ;;
    --label) LABEL="${2:-}"; shift ;;
    --help|-h) sed -n '1,20p' "$0"; exit 0 ;;
    *) echo "未知参数：$1（看 --help）" >&2; exit 3 ;;
  esac
  shift
done

CATS=(01_scale 02_ratelimit 03_garbage 04_adversarial 05_concurrency 06_repro)
if [[ -n "$ONLY" ]]; then
  picked=()
  IFS=',' read -ra keys <<< "$ONLY"
  for k in "${keys[@]}"; do
    hit=""
    for c in "${CATS[@]}"; do [[ "$c" == "$k"* ]] && hit="$c"; done
    [[ -z "$hit" ]] && { echo "没有这一类：$k（可选：${CATS[*]}）" >&2; exit 3; }
    picked+=("$hit")
  done
  CATS=("${picked[@]}")
fi

MODE=apply; [[ "$APPLY" == "0" ]] && MODE=dry
export RSC_STRESS_MODE="$MODE" RSC_STRESS_LABEL="$LABEL"

REPORT="stress/REPORT-$LABEL.md"
LOGFILE="logs/stress-$LABEL.log"        # 相对仓库根：读数里不许出现本机绝对路径
if [[ "$MODE" == "apply" ]]; then
  mkdir -p logs
  export RSC_STRESS_LOG="$LOGFILE"
  {
    echo "# stress 报告 $LABEL"
    echo
    echo "- 时间：$(date '+%F %T')"
    echo "- HEAD：$(git rev-parse --short HEAD 2>/dev/null || echo '（非 git 环境，读数照样能说出自己来自哪个版本：见下面编译器行）')"
    if [[ -x "${RSC_BIN:-}" ]]; then echo "- 被测编译器：$("$RSC_BIN" --version 2>&1 | head -1)"
    elif [[ -x "target/release/rscel.exe" ]]; then echo "- 被测编译器：$(target/release/rscel.exe --version 2>&1 | head -1)"
    elif [[ -x "target/release/rscel" ]]; then echo "- 被测编译器：$(target/release/rscel --version 2>&1 | head -1)"
    else echo "- 被测编译器：本轮由 cargo build --release -p rscel-cli 现场构建"
    fi
    echo "- 规模：CELLS=${RSC_STRESS_CELLS:-2000} ITEMS=${RSC_STRESS_ITEMS:-20000} DEPTH=${RSC_STRESS_DEPTH:-500}"
    echo "  FUZZ_N=${RSC_STRESS_FUZZ_N:-200} SEED=${RSC_STRESS_SEED:-20261018} PROFILE=${RSC_STRESS_PROFILE:-debug}"
    echo
  } > "$REPORT"
else
  REPORT=/dev/null
fi

echo "== RSupercell 压力测试｜模式 $MODE｜分类 ${CATS[*]} =="
if [[ "$MODE" == "dry" ]]; then
  echo "（干跑：下面每行 PLAN 都是「将要测什么」，本轮一个被测进程都不起。真跑请加 --apply）"
fi

cnt_pass=0 cnt_fail=0 cnt_skip=0 bad_cats=0
for c in "${CATS[@]}"; do
  echo
  echo "── $c ──"
  out=$(bash "$STRESS_DIR/$c/run.sh" 2>&1); code=$?
  printf '%s\n' "$out"
  p=$(printf '%s\n' "$out" | grep -c '^  PASS' || true)
  f=$(printf '%s\n' "$out" | grep -c '^  FAIL' || true)
  s=$(printf '%s\n' "$out" | grep -c '^  SKIP' || true)
  cnt_pass=$((cnt_pass + p)); cnt_fail=$((cnt_fail + f)); cnt_skip=$((cnt_skip + s))
  {
    echo "## $c"
    printf '%s\n' "$out" | grep -E '^  (PASS|FAIL|SKIP|小计|样本)' || echo "（这一类没有输出 PASS/FAIL 行）"
    echo
  } >> "$REPORT"
  # 分类脚本自己有失败，或者整段脚本挂掉（退非 0 且一条读数都没有）都要记账。
  if [[ "$f" != "0" || ( "$code" != "0" && "$p" == "0" && "$s" == "0" ) ]]; then
    bad_cats=$((bad_cats + 1))
  fi
done

echo
if [[ "$MODE" == "dry" ]]; then
  echo "== 干跑结束：以上 PLAN 就是 --apply 会跑的全部内容 =="
  exit 0
fi

{
  echo "## 汇总"
  echo "- PASS $cnt_pass ／ FAIL $cnt_fail ／ SKIP $cnt_skip，异常分类 $bad_cats / ${#CATS[@]}"
  echo "- 原始逐条读数：logs/stress-$LABEL.log"
  echo "- 判定：$([[ "$cnt_fail" == "0" && "$bad_cats" == "0" ]] && echo '全部按预期' || echo '有失败项，按缺陷登记到 docs/05')"
} >> "$REPORT"
echo "== 跑完：PASS $cnt_pass / FAIL $cnt_fail / SKIP $cnt_skip（报告 $REPORT，日志 logs/stress-$LABEL.log）=="
[[ "$cnt_fail" == "0" && "$bad_cats" == "0" ]] || exit 1
exit 0
