#!/usr/bin/env bash
# P2-㉔ 回收判据回归：mock Windows 进程查询与 taskkill，不启动也不杀真实进程。
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"

if [[ "${1:-}" != "--apply" ]]; then
  echo "干跑：将验证 stress 回收函数按镜像名、夹具目录、端口反查，只杀命中 PID，并复核零残留。"
  echo "本次不启动 rscel，不调用 taskkill，不写文件；加 --apply 才执行 mock 回归。"
  exit 0
fi
[[ $# == 1 ]] || { echo "未知参数：$2" >&2; exit 64; }

RSC_STRESS_MODE=dry source "$ROOT/stress/lib.sh"
OSTYPE=msys
PIDS_NOW=""
KILLED=""
PS_RC=0

powershell() {
  [[ "$*" == *'$env:RSC_STRESS_IMG'* ]] || { echo "查询没用环境变量传镜像名" >&2; return 90; }
  [[ "$*" == *'$env:RSC_STRESS_FIX'* ]] || { echo "查询没用环境变量传夹具目录" >&2; return 91; }
  [[ "$*" == *'$env:RSC_STRESS_PORT'* ]] || { echo "查询没用环境变量传端口" >&2; return 92; }
  [[ "$PS_RC" == 0 ]] || return "$PS_RC"
  if [[ "$*" == *'Measure-Object'* ]]; then
    if [[ -z "$PIDS_NOW" ]]; then printf '0\r\n'; else printf '%s\r\n' "$(wc -w <<<"$PIDS_NOW" | tr -d ' ')"; fi
  else
    printf '%s\r\n' "$PIDS_NOW"
  fi
}

taskkill() {
  [[ "$1" == "//PID" && "$3" == "//F" ]] || { echo "taskkill 参数形状不对：$*" >&2; return 93; }
  KILLED="$KILLED $2"
  PIDS_NOW=""
}

assert_eq() {
  [[ "$1" == "$2" ]] || { echo "FAIL $3：实际=[$1] 期望=[$2]" >&2; exit 1; }
  echo "PASS $3"
}

stress_track_server 'target/stress/http5' 23456 rscel.exe 999
assert_eq "$RSC_STRESS_IMG" rscel.exe "记录本次服务镜像名"
assert_eq "$RSC_STRESS_FIX" 'target/stress/http5' "记录本次夹具目录"
assert_eq "$RSC_STRESS_PORT" 23456 "记录本次端口"

PIDS_NOW=$'41\n42'
stress_stop_server
assert_eq "${KILLED# }" '41 42' "只回收三条判据反查到的两个 PID"
assert_eq "$PIDS_NOW" '' "回收后复核零残留"
assert_eq "$RSC_STRESS_PORT" '' "成功后清空跟踪，重复调用幂等"

stress_track_server 'target/stress/http5' 23457 rscel.exe 1000
stress_stop_server
assert_eq "${KILLED# }" '41 42' "零命中时不调用 taskkill"

stress_track_server 'target/stress/http5' 23458 rscel.exe 1001
PS_RC=7
if stress_stop_server; then echo "FAIL 查询失败被当成回收成功" >&2; exit 1; fi
assert_eq "${KILLED# }" '41 42' "查询失败不杀任何进程"
assert_eq "$RSC_STRESS_PORT" 23458 "查询失败保留跟踪供退出清理重试"
echo "PASS 查询失败不静默降级"
