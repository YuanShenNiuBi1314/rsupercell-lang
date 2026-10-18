#!/usr/bin/env bash
# 把 stats/*.csv 画成一张 SVG 增长图，并生成 docs/09-传播指标.md。
# 为什么手写 SVG 而不用 matplotlib/Chart.js：这个仓库的纪律是零外部依赖，
# 工具脚本也不该引入需要安装的东西 —— python3 标准库 + 手写 <svg> 就够画折线了。
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"
mkdir -p stats docs
python3 - <<'PY'
import csv, io, os

def rows(path):
    if not os.path.exists(path):
        return []
    with io.open(path, encoding='utf-8') as f:
        return list(csv.DictReader(f))

snap = rows('stats/snapshots.csv')
star = rows('stats/star_history.csv')
traf = rows('stats/traffic.csv')

# 优先用 star_history（有精确时间戳、可回填），退化时用 snapshots 的 stars 列
series = [(r['starred_at'], int(r['stars'])) for r in star if r.get('starred_at')]
if not series:
    series = [(r['ts'], int(r['stars'])) for r in snap if r.get('ts')]
series.sort()

W, H, PAD = 720, 260, 44
def chart(points, fname, title):
    if len(points) < 2:
        # 单点画不出趋势，就明确写"数据不足"，而不是画一条骗人的水平线
        svg = ('<svg xmlns="http://www.w3.org/2000/svg" width="%d" height="%d">'
               '<rect width="%d" height="%d" fill="#0f1418"/><text x="20" y="%d" '
               'fill="#8fa2b1" font-size="14" font-family="monospace">%s：数据点不足（%d 个），'
               '暂不绘制趋势。至少需要 2 个采样点。</text></svg>') % (
                  W, H, W, H, H // 2, title, len(points))
        io.open(fname, 'w', encoding='utf-8', newline='\n').write(svg)
        return
    ys = [p[1] for p in points]
    ymax = max(ys + [1]) * 1.15
    ymin = 0
    n = len(points)
    def x(i):
        return PAD + i * (W - 2 * PAD) / max(1, n - 1)
    def y(v):
        return H - PAD - (v - ymin) * (H - 2 * PAD) / (ymax - ymin)
    pts = ' '.join('%.1f,%.1f' % (x(i), y(v)) for i, v in enumerate(ys))
    parts = ['<svg xmlns="http://www.w3.org/2000/svg" width="%d" height="%d" font-family="monospace">' % (W, H),
             '<rect width="%d" height="%d" fill="#0f1418"/>' % (W, H)]
    for k in range(5):
        v = ymin + (ymax - ymin) * k / 4
        parts.append('<line x1="%d" y1="%.1f" x2="%d" y2="%.1f" stroke="#243039"/>' % (PAD, y(v), W - PAD, y(v)))
        parts.append('<text x="6" y="%.1f" fill="#8fa2b1" font-size="10">%d</text>' % (y(v) + 3, round(v)))
    parts.append('<polyline fill="none" stroke="#4fd1c5" stroke-width="2" points="%s"/>' % pts)
    for i, v in enumerate(ys):
        if i == 0 or i == n - 1 or n <= 12:
            parts.append('<circle cx="%.1f" cy="%.1f" r="2.6" fill="#4fd1c5"/>' % (x(i), y(v)))
    parts.append('<text x="%d" y="18" fill="#d7e2ea" font-size="13">%s</text>' % (PAD, title))
    parts.append('<text x="%d" y="%d" fill="#8fa2b1" font-size="10">%s</text>' % (PAD, H - 12, points[0][0][:10]))
    parts.append('<text x="%d" y="%d" fill="#8fa2b1" font-size="10" text-anchor="end">%s</text>' % (W - PAD, H - 12, points[-1][0][:10]))
    parts.append('</svg>')
    io.open(fname, 'w', encoding='utf-8', newline='\n').write('\n'.join(parts))

chart(series, 'stats/growth.svg', 'stars over time (GitHub stargazers starred_at)')

last = snap[-1] if snap else {}
tlast = traf[-1] if traf else {}
md = []
md.append('# 传播指标观测')
md.append('')
md.append('> 由 `bash scripts/stats/collect.sh` 生成（`gh api` + python3 标准库手写 SVG，零外部依赖）。')
md.append('> 数据源与口径：`stats/star_history.csv` 来自 stargazers 的 `starred_at`（**可回填**，断采样不丢曲线）；')
md.append('> `stats/snapshots.csv` 是轮询快照（watchers/forks/releases 无历史接口，只能这样积累）；')
md.append('> `stats/traffic.csv` 是 GitHub 流量（需写权限 token），它比 stars 更接近"真的有人打开看了"。')
md.append('')
md.append('![stars](../stats/growth.svg)')
md.append('')
md.append('| 指标 | 最新值 | 采集时间 |')
md.append('| --- | --- | --- |')
for k, label in [('stars', '★ stars'), ('watchers_subscribers', '👁 watchers'),
                 ('forks', '⑂ forks'), ('open_issues', 'issues+PRs'),
                 ('release_count', 'releases'), ('tag_count', 'tags')]:
    md.append('| %s | %s | %s |' % (label, last.get(k, '—'), last.get('ts', '—')))
if tlast:
    md.append('| 独立访客 (2周窗口) | %s | %s |' % (tlast.get('views_uniques', '—'), tlast.get('ts', '—')))
    md.append('| 页面浏览 | %s | %s |' % (tlast.get('views_count', '—'), tlast.get('ts', '—')))
    md.append('| 独立克隆者 | %s | %s |' % (tlast.get('clones_uniques', '—'), tlast.get('ts', '—')))
md.append('')
md.append('## 采样点：%d 个星历史点 / %d 个快照' % (len(series), len(snap)))
md.append('')
md.append('## 发布渠道登记（手动，脚本不猜）')
md.append('')
md.append('改了 `stats/channels.csv` 就会出现在这里 —— 记录每条帖子发在哪、什么时候，')
md.append('才能把"某平台带来几个 star"和曲线上的台阶对上；不记就等于事后靠印象编因果。')
md.append('')
ch = rows('stats/channels.csv')
if ch:
    md.append('| 日期 | 渠道 | 链接 | 备注 |')
    md.append('| --- | --- | --- | --- |')
    for r in ch:
        md.append('| %s | %s | %s | %s |' % (r.get('date', ''), r.get('channel', ''),
                                             r.get('url', ''), r.get('note', '')))
io.open('docs/09-传播指标.md', 'w', encoding='utf-8', newline='\n').write('\n'.join(md) + '\n')
print('docs/09-传播指标.md + stats/growth.svg 已生成（星历史 %d 点，快照 %d 行）' % (len(series), len(snap)))
PY
