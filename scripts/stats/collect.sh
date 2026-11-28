#!/usr/bin/env bash
# 传播指标采集：把 GitHub 上的可见反馈落成 CSV，供 plot.py 画图。
#
# 为什么坚持"每批次采一次 + 星历史单独可回填"：
#   - stars 是**累计量**，只轮询就只能看到两次采样之间的台阶，采样断了就永久缺一段；
#     而 GitHub 的 stargazers 接口带 `starred_at`，能**回填完整曲线**，不受采样断档影响。
#   - watchers/subscribers、forks、views、clones 没有历史接口，只能靠轮询积累 ——
#     所以现在就开始记，比事后懊悔便宜。
#   - views/clones 需要仓库写权限的 token 才给（我们正是），能拿到"真实到站的人"，
#     比 stars 更接近"有没有人真的打开看"。
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"
REPO="${RSC_REPO_FULL:-YuanShenNiuBi1314/rsupercell-lang}"
DATA="stats"
mkdir -p "$DATA"

api() { gh api "$@" 2>/dev/null || echo ""; }

# ---------- 1) 快照（追加一行；同分钟重复采样会被覆盖成同一时间戳，无碍） ----------
SNAP="$DATA/snapshots.csv"
[[ -f "$SNAP" ]] || echo "ts,stars,watchers_subscribers,forks,open_issues,release_count,tag_count" > "$SNAP"
meta=$(api "repos/$REPO" -q '[.stargazers_count,.subscribers_count,.forks_count,.open_issues_count]|join(",")')
relc=$(api "repos/$REPO/releases" -q 'length')
tagc=$(api "repos/$REPO/tags" -q 'length')
[[ -z "$meta" ]] && { echo "拿不到 $REPO 元数据（token 失效？网络？），本次跳过"; exit 1; }
ts=$(date -u +%Y-%m-%dT%H:%M:%SZ)
row="$ts,$meta,$relc,$tagc"
# 只有和上一行不同才追加，避免任务重复触发把同一分钟写成几十条
last=$(tail -1 "$SNAP" | cut -d, -f2-)
if [[ "$last" != "${row#*,}" ]]; then
  printf '%s\n' "$row" >> "$SNAP"
  echo "snapshot: $row"
else
  echo "snapshot: 与上一行相同，未追加（$row）"
fi

# ---------- 2) 流量（views / clones：需要写权限 token，拿不到就跳过不编造） ----------
TRAF="$DATA/traffic.csv"
[[ -f "$TRAF" ]] || echo "ts,views_uniques,views_count,clones_uniques,clones_count" > "$TRAF"
v=$(api "repos/$REPO/traffic/views" -q '[.uniques,.count]|join(",")')
c=$(api "repos/$REPO/traffic/clones" -q '[.uniques,.count]|join(",")')
if [[ -n "$v" && -n "$c" ]]; then
  printf '%s,%s,%s\n' "$ts" "$v" "$c" >> "$TRAF"
  echo "traffic: uniques/views=$v clones=$c"
else
  echo "traffic: 接口无返回（权限或尚未产生数据），跳过"
fi

# ---------- 3) 星历史回填（有 starred_at，能重建完整曲线） ----------
STARH="$DATA/star_history.csv"
echo "starred_at,stars" > "$STARH"          # 覆盖式：它是可回填的完整数据，不是增量
page=1; n=0
while :; do
  chunk=$(api "repos/$REPO/stargazers?per_page=100&page=$page" -H "Accept: application/vnd.github.star+json" \
           -q '[.[] | .starred_at] | join("\n")')
  [[ -z "$chunk" ]] && break
  while IFS= read -r t; do
    [[ -z "$t" ]] && continue
    n=$((n+1))
    printf '%s,%s\n' "$t" "$n" >> "$STARH"
  done <<< "$chunk"
  cnt=$(printf '%s' "$chunk" | grep -c . || true)
  (( cnt < 100 )) && break
  page=$((page+1))
done
echo "star_history: 回填 $n 个点"

# ---------- 4) 讨论出处（Reddit/HN/V2EX 等手动登记，脚本不猜） ----------
[[ -f "$DATA/channels.csv" ]] || printf 'date,channel,url,note\n' > "$DATA/channels.csv"

bash "$(dirname "$0")/plot.sh"
