#!/usr/bin/env bash
# 编译器自身延迟的 before/after 交错 A/B —— `docs/05` P0-13（行首索引）。
#
# 为什么是这个形状：
#   * P0-13 那条缺陷是 **O(n²)**（每个 Span 都从文件头数一遍换行），量级是三个到四个
#     数量级，不是门禁台那种"几个百分点"的场景 ⇒ 本机 ±5% 的复现分辨率够用，
#     但**绝对值仍不可跨窗引用**（`docs/05`「测量纪律」），所以一次运行里
#     同时握两个二进制、逐轮 before→after 交错，只报同窗比值与倍数。
#   * 复现线沿用仓库口径：同一臂 5 轮的 max/min 差 > 15% ⇒ 该 shape 作废（脚本给
#     `INVALID`，不给你挑好看的轮的余地）。
#   * 两个形状都要跑：`cells-*` 会打 N 条 W001（CLI 口径把"打印诊断"算进同一趟，
#     这是用户真实看到的东西）；`stmts-*` 一份诊断都不打（纯 front-end 那一趟）。
#
# 用法（默认值就是 P0-13 那一批的台子）：
#   RSC_BEFORE_DIR=target/p013-before RSC_AFTER_DIR=target/p013-after \
#     bash scripts/bench/span_latency_ab.sh
#   可选：RSC_TIERS=release（只跑一档）、RSC_ROUNDS=5、RSC_IN_DIR、RSC_SHAPE_LIST
#   （用 `;` 分隔 `档位|文件|说明` 三段，换掉整套形状）。
# 输入文件按需自建（脚本只读，不生成，避免和别的批次抢 target/scratch）：
#   见 `docs/05` P0-13 的复现命令，或 `docs/06` 实验十一表 4。
set -u

BEFORE_DIR="${RSC_BEFORE_DIR:-target/p013-before}"
AFTER_DIR="${RSC_AFTER_DIR:-target/p013-after}"
DIR="${RSC_IN_DIR:-target/scratch/batch-p013}"
ROUNDS="${RSC_ROUNDS:-5}"
# 只跑某一档时用它过滤（`RSC_TIERS=release`）。
TIERS="${RSC_TIERS:-debug,release}"

# 每行一个形状：档位|输入文件|说明
if [ -z "${RSC_SHAPE_LIST:-}" ]; then
  SHAPE_LIST=(
    "debug|$DIR/cells-8000.rscel|231KB 合法 DSL，8001 个不可达 cell（含 8001 条 W001 打印）"
    "release|$DIR/cells-8000.rscel|同第一行，release 档（发布给用户的二进制在这一档）"
    "release|$DIR/stmts-8000.rscel|174 KB，单个可达 cell 内 8000 条语句，零诊断"
    "release|$DIR/cells-20000.rscel|600 KB 合法 DSL，20001 个不可达 cell"
  )
else
  IFS=';' read -r -a SHAPE_LIST <<< "$RSC_SHAPE_LIST"
fi

ts_ns() { date +%s%N; }

# 跑一次，输出微秒（Git Bash 没有 /usr/bin/time，`docs/05`「环境坑」写的就是这个）
one() {
  local bin="$1" src="$2" s e
  s=$(ts_ns)
  "$bin" check "$src" >/dev/null 2>&1
  e=$(ts_ns)
  echo $(( (e - s) / 1000 ))
}

echo "# P0-13 CLI 交错 A/B（ROUNDS=$ROUNDS，同窗 before→after，判定取最小值，µs）"
echo "# before=$BEFORE_DIR  after=$AFTER_DIR"
for entry in "${SHAPE_LIST[@]}"; do
  IFS='|' read -r tier src desc <<< "$entry"
  case ",$TIERS," in
    *",$tier,"*) ;;
    *) continue ;;
  esac
  if [ ! -f "$src" ]; then
    echo "# SKIP $src（不存在）—— $desc"
    continue
  fi
  b="$BEFORE_DIR/$tier/rscel.exe"
  a="$AFTER_DIR/$tier/rscel.exe"
  if [ ! -x "$b" ] || [ ! -x "$a" ]; then
    echo "# SKIP $tier（二进制缺失：$b / $a）"
    continue
  fi
  echo "# SHAPE $tier $(basename "$src") $(wc -c < "$src") bytes —— $desc"
  # RAW 名带 PID：本批实测有两个实例先后写同一个文件，聚合行被交错覆盖（读数本身没坏，
  # 但汇总行不可读）。带上 PID 让并发/重跑互不覆盖。
  RAW="$DIR/ab-raw-$tier-$(basename "$src").$$.txt"
  : > "$RAW"
  for i in $(seq 1 "$ROUNDS"); do
    bu=$(one "$b" "$src")
    au=$(one "$a" "$src")
    # 原始读数当场落盘（target/ 不入库，但读数要能被下一批逐字抄）
    echo "READ|before|$i|$bu" | tee -a "$RAW"
    echo "READ|after|$i|$au" | tee -a "$RAW"
  done
  awk -F'|' -v shape="$tier/$(basename "$src")" '
    $1=="READ" { arm=$2; v=$4+0; n[arm]++;
      if (!(arm in mn) || v < mn[arm]) mn[arm]=v;
      if (!(arm in mx) || v > mx[arm]) mx[arm]=v }
    END {
      for (arm in n) {
        if (mn[arm] <= 0) { printf "MIN %-7s %-24s 读数全为 0，台子有问题\n", arm, shape; continue }
        spread=(mx[arm]-mn[arm])*100.0/mn[arm];
        printf "MIN %-7s %-24s min=%.1f ms  轮间差=%.1f%%  %s\n",
               arm, shape, mn[arm]/1000.0, spread, (spread>15?"INVALID(>15%)":"OK");
      }
      if (("before" in n) && ("after" in n) && mn["after"] > 0)
        printf "JUDGE %-24s 倍数=%.1fx  （两臂各取 %d 轮最小值）\n",
               shape, mn["before"]/mn["after"], n["after"];
    }' "$RAW"
done
