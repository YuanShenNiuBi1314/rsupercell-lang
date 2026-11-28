#!/usr/bin/env bash
# P1-38③ 的正式测量窗目前保持关闭：本机没有受支持的本机定时任务暂停/恢复接口。
#
# 这里不再用“记录未停用”冒充前置条件。迭代与语法糖两条 cron 未同时停用时，
# before/after 读数不合法；没有 callable interface 就必须零写入退出，不能测量后补解释。
# 默认干跑只打印拒绝原因；--apply 也拒绝，不创建目录、不写日志、不起编译。
#
# 退出码：0 = 干跑；10 = 正式窗口前置条件不满足，本轮零仓库写入。
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
APPLY=0
ARM=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --apply) APPLY=1; shift ;;
    --arm) ARM="${2:-}"; shift 2 ;;
    *) echo "未知参数：$1" >&2; exit 64 ;;
  esac
done
case "$ARM" in
  ""|before|after) ;;
  *) echo "必须给 --arm before|after" >&2; exit 64 ;;
esac

if [[ "$APPLY" != "1" ]]; then
  echo "干跑（零写入）：P1-38③ 正式测量窗关闭。"
  echo "原因：qoder-settings 未暴露本机 Desktop 定时任务 pause/resume；QMind/Cloud 的接口不作用于本机两条 cron。"
  echo "闭环条件：出现受支持接口后，在同一脚本里同时停用 0fd0903d 与 7e9f661f，trap 恢复并核验，才允许 --apply。"
  exit 0
fi

if [[ -f "$ROOT/Lock" ]]; then
  echo "检测到 Lock，本班次放弃，等下一次调度"
  exit 10
fi

echo "拒绝正式开窗：没有受支持接口同时停用迭代与语法糖两条 cron；本轮零写入（退出码 10）。" >&2
exit 10
