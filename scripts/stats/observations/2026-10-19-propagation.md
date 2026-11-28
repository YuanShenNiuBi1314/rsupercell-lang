
## 传播指标观察（2026-10-19，观测批次 05:10Z 采样）

**本轮新增**：`stats/snapshots.csv` +1 行、`stats/traffic.csv` +1 行（采集提交 `9899ef8`）；
`stats/star_history.csv` 覆盖式回填后与上轮逐字节相同（仍是 1 个点），未进提交。

- **曲线值 stars = 1，外部 star = 0**：`stargazers`（`Accept: application/vnd.github.star+json`）回的唯一点是
  `YuanShenNiuBi1314 / 2026-10-11T13:40:41Z`，账号就是仓库所有者本人 ⇒ 曲线上那个 1 是自星。
  此后 8 天、2 次发布，`stars / watchers / forks / open_issues` 一直是 `1 / 0 / 0 / 0`，未变。
- **到站访客零增长**：`views` 在连续四个采样点完全相同（`2026-10-13`、`10-14`、`10-15`、`10-19` 都是 `1 unique / 4 count`），
  14 天滚动窗口内新增独立访客 0。
- **只有克隆在动**：`clones` 独立数 `76→79→82→88`（6 天 +12）、次数 `127→130→134→141`（6 天 +14）。
  同窗口内 views 不动、clones 单调上升，两个量不同向 —— 本条只记事实，不判因果。
- **本轮实测「无渠道可归」**：`traffic/popular/referrers` = `[]`（窗口内零外部引荐），
  `traffic/popular/paths` 只有 1 条 `/pulls`（`count 2 / uniques 1`）⇒ 窗口内唯一那次到站看的是 pulls 页，
  README 与 Releases 页 0 记录。`stats/channels.csv` 至今只有 2 行 `github-release`（v0.1.0-a、v0.1.1-a），
  没有任何外部投放登记。
- **台阶对不上发布日，因为接口不给按天粒度**：`traffic/views/day` 与 `traffic/clones/day` 都回 **HTTP 404**，
  而同一 token、同一仓库的聚合接口 `traffic/views`、`traffic/clones`、`popular/paths` 都正常返回。
  发布事件本身能对上账：`v0.1.1-a` 的 `published_at = 2026-10-18T05:20:33Z`，与上面发布记录那条（2026-10-18 13:20 本地）一致；
  但没有按天数据，`+6 clones` 落不到发布前还是发布后 ⇒ 对这次台阶的归因结论是**判不了**，
  只能记成「出现在 2026-10-15 与 2026-10-19 两个采样点之间、无渠道可归」。

**下一轮我自己接的处置**：
1. 口径固定：曲线照记 1，但一切文字写「外部 star = 0（自星 1）」，防止下批把 1 读成有人认可。
2. 按天接口下轮**只再探一次**（一条 `gh api`）；若仍 404 就停止重试，把「本仓库拿不到按天粒度」当既有约束，
   后续对齐只走聚合窗口差值 + `channels.csv` 时间轴。
3. 在 `channels.csv` 出现非 `github-release` 的投放登记之前，克隆量一律标「无渠道可归」，
   不写「某次发布带来 N 个克隆」这类归因句；每轮继续采合并值并逐轮算窗口差。
