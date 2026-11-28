#!/usr/bin/env bash
# stress 公共库：被 stress/<类>/run.sh 与 stress/run.sh 共用。
#
# 为什么所有断言都收在这一个文件里：同一份"通过"的定义只能有一处。
# 各分类脚本只写"要什么"（want / expect_*），不自己拼命令行、不自己判退出码 ——
# 一旦某类自己决定怎么算过，压测结果就没有可比性了。
#
# 依赖口径（发布物必须能独立跑通）：bash + awk + 同包 `rscel` 源码构建出来的编译器。
# 线程数采样额外用 PowerShell，仅为 Windows 便利；拿不到就记 UNMEASURED，**不记 0**。
# 这里不许出现本机绝对路径（publish.sh 的体检会按 ALLOW 递归扫 stress/）。

STRESS_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$STRESS_DIR/.." && pwd)"
# WORK / RSC 一律用**相对仓库根**的路径：读数会写进 stress/REPORT-<label>.md，而这份报告
# 随修复版发布；绝对路径里的本机目录布局正是 publish.sh 体检要拦的那一类（docs/05 P1-29 同源）。
WORK="${RSC_STRESS_WORK:-target/stress}"
PROFILE="${RSC_STRESS_PROFILE:-debug}"        # debug 生成物带 [rsc] 追踪行，release 不带
LABEL="${RSC_STRESS_LABEL:-local}"
MODE="${RSC_STRESS_MODE:-dry}"                # dry | apply
LOG="${RSC_STRESS_LOG:-}"                      # 非空时把逐条读数追加过去

# 量墙钟用 ns，报告里换算成 ms；计时口径统一在这里，别处不许自己 date。
now_ns() { date +%s%N; }
ms_since() { echo $(( ($(now_ns) - $1) / 1000000 )); }

PASS_N=0
FAIL_N=0
PLAN_N=0
SKIP_N=0

say() {
  printf '%s\n' "$*"
  [[ -n "$LOG" ]] && mkdir -p "$(dirname "$LOG")" && printf '%s\n' "$*" >> "$LOG"
  return 0
}

# 报告行：分类脚本调 report，stress/run.sh 汇总成 stress/REPORT-<label>.md
report() {
  printf '%s\n' "$*"
  [[ -n "$LOG" ]] && printf '%s\n' "$*" >> "$LOG"
  return 0
}

pass() { PASS_N=$((PASS_N + 1)); report "  PASS  $*"; }
fail() { FAIL_N=$((FAIL_N + 1)); report "  FAIL  $*"; }
skip() { SKIP_N=$((SKIP_N + 1)); report "  SKIP  $*"; }

# want <函数名> <这条测的是什么>
#   dry：只登记名字（这就是 --apply 缺省时打印的清单）
#   apply：真跑那个函数
want() {
  local fn="$1" desc="$2"
  if [[ "$MODE" == "dry" ]]; then
    PLAN_N=$((PLAN_N + 1))
    say "  PLAN  $desc"
    return 0
  fi
  local t0; t0=$(now_ns)
  "$fn" || true          # 单条失败不中断整轮：压测要的是清单，不是第一个红就停
  say "        （$desc 用时 $(ms_since "$t0") ms）"
}

# ---------- 编译器入口 ----------
RSC=""
locate_rsc() {
  [[ -n "$RSC" ]] && return 0
  if [[ -n "${RSC_BIN:-}" ]]; then RSC="$RSC_BIN"; return 0; fi
  local cand
  for cand in target/release/rscel.exe target/release/rscel \
              target/debug/rscel.exe target/debug/rscel; do
    [[ -x "$cand" ]] && { RSC="$cand"; return 0; }
  done
  return 1
}

build_rsc() { # 发布物里没有 target/，现场编一个（cargo build --release -p rscel-cli）
  say "  未找到 rscel 二进制，正在 cargo build --release -p rscel-cli（几分钟）…"
  ( cd "$ROOT" && cargo build --release -q -p rscel-cli ) || return 1
  locate_rsc
}

# 真跑之前把两件事办掉：① 中间产物目录（生成器往这里写，目录不在就是 No such file or directory）；
# ② 编译器出身。办不成就直接退出 —— 让"没被测对象"读成一屏 127 的 FAIL 是假读数
# （所有断言都会退 127，比值那一类还会把两腿都坏算成"零位移 PASS"，docs/12 L-10 同族）。
if [[ "$MODE" == "apply" ]]; then
  cd "$ROOT" || { echo "FAIL  回不到仓库根 $ROOT" >&2; exit 2; }
  mkdir -p "$WORK" || { echo "FAIL  中间产物目录建不出来：$WORK" >&2; exit 2; }
  if ! locate_rsc && ! build_rsc; then
    echo "FAIL  找不到也没能构建出 rscel 二进制 —— 本轮所有读数无效（先手动 cargo build --release -p rscel-cli）" >&2
    exit 2
  fi
  say "  被测编译器 = $RSC（$("$RSC" --version 2>&1 | head -1)）"
fi

rsc() { "$RSC" "$@"; }

# Git Bash 的后台 $! 不是 Windows ProcessId；按本次启动的三条身份判据反查真 PID。
# 夹具与端口都走环境变量，避免查询命令自身包含待匹配的字面量。
RSC_STRESS_IMG=""
RSC_STRESS_FIX=""
RSC_STRESS_PORT=""
RSC_STRESS_SERVER_PID=""

stress_track_server() { # <夹具目录> <端口> <镜像名> [Git-Bash 后台 pid]
  local fixture="$1" port="$2" image="$3" pid="${4:-}"
  [[ "$port" =~ ^[0-9]+$ ]] || { echo "FAIL 服务端口不是数字：$port" >&2; return 64; }
  RSC_STRESS_FIX="${fixture//\\//}"
  RSC_STRESS_PORT="$port"
  RSC_STRESS_IMG="$image"
  RSC_STRESS_SERVER_PID="$pid"
}

stress_pick_port() { # <指定端口，0 表示自动挑选> -> echo 当前无人监听的端口
  local requested="${1:-0}" p tries=0
  if [[ "$requested" != "0" ]]; then
    [[ "$requested" =~ ^[0-9]+$ ]] || return 64
    (exec 3<>"/dev/tcp/127.0.0.1/$requested") 2>/dev/null && return 1
    echo "$requested"
    return 0
  fi
  while [[ "$tries" -lt 100 ]]; do
    p=$(( 21000 + RANDOM % 18000 ))
    if ! (exec 3<>"/dev/tcp/127.0.0.1/$p") 2>/dev/null; then
      echo "$p"
      return 0
    fi
    tries=$((tries + 1))
  done
  return 1
}

stress_matching_server_pids() { # list|count -> 真 Windows PID 列表或数量
  local mode="$1" output rc script
  script='
    $matches = @(Get-CimInstance Win32_Process | Where-Object {
      $_.Name -eq $env:RSC_STRESS_IMG -and $_.CommandLine -and
      ([string]$_.CommandLine).Replace("\", "/").Contains($env:RSC_STRESS_FIX.Replace("\", "/")) -and
      ([string]$_.CommandLine) -match ("(?:^|\s)--port\s+" + [regex]::Escape($env:RSC_STRESS_PORT) + "(?:\s|$)")
    })'
  if [[ "$mode" == "count" ]]; then script+='
    ($matches | Measure-Object).Count'; else script+='
    $matches | ForEach-Object { $_.ProcessId }'; fi
  output=$(RSC_STRESS_IMG="$RSC_STRESS_IMG" RSC_STRESS_FIX="$RSC_STRESS_FIX" RSC_STRESS_PORT="$RSC_STRESS_PORT" \
    powershell -NoProfile -Command "$script" 2>/dev/null)
  rc=$?
  [[ "$rc" == 0 ]] || return "$rc"
  output="${output//$'\r'/}"
  if [[ "$mode" == "count" ]]; then
    output="${output//[[:space:]]/}"
    [[ "$output" =~ ^[0-9]+$ ]] || return 1
    printf '%s\n' "$output"
    return 0
  fi
  local pid
  for pid in $output; do
    [[ "$pid" =~ ^[0-9]+$ ]] || return 1
    printf '%s\n' "$pid"
  done
}

stress_stop_server() { # 只收本次跟踪的服务；可重复调用
  [[ -n "$RSC_STRESS_PORT" ]] || return 0
  local rc=0 left="" raw="" pid tries=0
  local -a pids=()
  case "${OSTYPE:-}" in
    msys*|cygwin*)
      if ! command -v powershell >/dev/null 2>&1 || ! command -v taskkill >/dev/null 2>&1; then
        report "  FAIL  服务回收缺少 PowerShell/taskkill，拒绝按 Git Bash pid 盲杀（镜像=$RSC_STRESS_IMG 夹具=$RSC_STRESS_FIX 端口=$RSC_STRESS_PORT）"
        return 1
      fi
      if ! raw=$(stress_matching_server_pids list); then
        report "  FAIL  服务回收反查失败，未杀任何进程（镜像=$RSC_STRESS_IMG 夹具=$RSC_STRESS_FIX 端口=$RSC_STRESS_PORT）"
        return 1
      fi
      for pid in $raw; do pids+=("$pid"); done
      for pid in "${pids[@]}"; do
        taskkill //PID "$pid" //F >/dev/null 2>&1 || rc=1
        report "        服务回收：taskkill PID=$pid（镜像=$RSC_STRESS_IMG 夹具=$RSC_STRESS_FIX 端口=$RSC_STRESS_PORT）"
      done
      while [[ "$tries" -lt 30 ]]; do
        if ! left=$(stress_matching_server_pids count); then
          report "  FAIL  服务回收后复核失败（夹具=$RSC_STRESS_FIX 端口=$RSC_STRESS_PORT）"
          return 1
        fi
        [[ "$left" == 0 ]] && break
        sleep 0.1
        tries=$((tries + 1))
      done
      [[ -n "$RSC_STRESS_SERVER_PID" ]] && wait "$RSC_STRESS_SERVER_PID" 2>/dev/null || true
      ;;
    *)
      if [[ -z "$RSC_STRESS_SERVER_PID" ]]; then
        report "  FAIL  非 Windows 回收缺少后台 pid（夹具=$RSC_STRESS_FIX 端口=$RSC_STRESS_PORT）"
        return 1
      fi
      kill "$RSC_STRESS_SERVER_PID" 2>/dev/null || rc=$?
      wait "$RSC_STRESS_SERVER_PID" 2>/dev/null || true
      if kill -0 "$RSC_STRESS_SERVER_PID" 2>/dev/null; then left=1; else left=0; fi
      ;;
  esac
  if [[ "$left" != 0 || "$rc" != 0 ]]; then
    report "  FAIL  服务回收未闭环（夹具=$RSC_STRESS_FIX 端口=$RSC_STRESS_PORT 残留=$left taskkill_rc=$rc）"
    return 1
  fi
  report "        服务回收核验：0 残留（夹具=$RSC_STRESS_FIX 端口=$RSC_STRESS_PORT）"
  RSC_STRESS_IMG=""
  RSC_STRESS_FIX=""
  RSC_STRESS_PORT=""
  RSC_STRESS_SERVER_PID=""
}

stress_cleanup_exit() {
  local rc=$?
  trap - EXIT
  stress_stop_server || rc=1
  exit "$rc"
}

stress_install_server_trap() {
  trap stress_cleanup_exit EXIT
  trap 'exit 130' INT
  trap 'exit 143' TERM
}

# 生成器自检：文件真的落盘、Cell 数对得上、而且 check 退 0。
# 计时类的判据**必须**先过这一关 —— 两腿都跑在一个不存在的文件上，
# 比值会读成"1.05 ≤ 8.0 PASS"，那是把"没测到"报成"没退化"（docs/12 L-10 那一族假读数）。
gen_ok() { # <file> <应有的 cell 行数> -> 0 才算形状对
  local f="$1" want="$2" got
  [[ -f "$f" ]] || { say "        自检：生成物没落盘（$f）"; return 1; }
  got=$(grep -c '^cell ' "$f")
  [[ "$got" == "$want" ]] || { say "        自检：cell 行数 $got ≠ 期望 $want（$f）"; return 1; }
  check_src "$f"
  [[ "$CODE" == "0" ]] || { say "        自检：check 退 $CODE（$f）"; return 1; }
  return 0
}

# ---------- 断言原语 ----------
# 取码口径固定：先赋值再 $?（管道末端会偷走退出码，docs/12 L-13）。
check_src() { # <file> -> 全局 OUT / CODE，跑 `rscel check`
  OUT=$(rsc check "$1" 2>&1); CODE=$?
}

expect_check() { # <说明> <file> <要的退出码> <要点名到的码，没有写 ->
  local desc="$1" file="$2" want_code="$3" want_diag="$4"
  if [[ ! -f "$file" ]]; then fail "$desc：源文件不存在 $file"; return; fi
  check_src "$file"
  local bad=""
  [[ "$CODE" != "$want_code" ]] && bad="退出码 $CODE（要 $want_code）"
  if [[ "$want_diag" != "-" ]]; then
    if ! printf '%s\n' "$OUT" | grep -q "RSC-$want_diag"; then
      bad="$bad 诊断没点名 RSC-$want_diag"
    fi
  fi
  if [[ -z "$bad" ]]; then
    pass "$desc（退 $CODE，$(printf '%s\n' "$OUT" | grep -c 'RSC-') 条形如 RSC-E*/W*）"
  else
    fail "$desc：$bad；首行诊断=[$(printf '%s\n' "$OUT" | grep -m1 'RSC-' | cut -c1-120)]"
  fi
}

# 垃圾样本的验收口径（docs/05 压测批第 2 步第 3 类）：**不是"不崩"，是"必须按预期报错"**。
# 所以这一条要求 退非 0 且 要么给出契约码（RSC-E/RSC-W），要么是**写得出根因的 IO 拒绝**。
# 非 UTF-8 这一族本来就没有契约码：退 3（参数或 IO 错误）+ 消息点名"stream did not contain
# valid UTF-8"，那就是"明确拒绝"，与"静默通过"或"裸 error"是两回事。除这一族之外，
# 任何"退了非 0 但只吐一句没头没尾的 error"仍按缺陷算。
expect_reject() { # <说明> <file>   （退非 0 + 点名式诊断或点名式 IO 根因）
  local desc="$1" file="$2"
  check_src "$file"
  if [[ "$CODE" == "0" ]]; then
    fail "$desc：静默通过了（check 退 0）—— 按验收口径这就是缺陷"
    return
  fi
  local first
  first=$(printf '%s\n' "$OUT" | grep -m1 -oE 'RSC-[EwW][0-9]+' || true)
  if [[ -z "$first" ]] && printf '%s\n' "$OUT" | grep -qE 'cannot read .*valid UTF-8'; then
    pass "$desc（退 $CODE，IO 层点名根因=非 UTF-8 解码失败，这一族没有契约码）"
    return
  fi
  if [[ -z "$first" ]]; then
    fail "$desc：退 $CODE 但没有点名式诊断（首行=[$(printf '%s\n' "$OUT" | head -1 | cut -c1-120)])"
  elif [[ "$first" == "RSC-E900" || "$first" == "RSC-E901" ]]; then
    fail "$desc：只给 $first 没说根因（反映射兜底不算契约期点名）"
  else
    pass "$desc（退 $CODE，点名 $first）"
  fi
}

# 生成物里不许出现 panic：压测把编译器打崩了就是要登记的缺陷，哪怕它同时退了非 0。
expect_no_panic() { # <说明> <file>
  local desc="$1" file="$2"
  check_src "$file"
  if printf '%s\n' "$OUT" | grep -qiE 'panicked|internal error|stack overflow'; then
    fail "$desc：前端崩了 —— [$(printf '%s\n' "$OUT" | grep -iE 'panicked|internal error|stack overflow' | head -1 | cut -c1-140)]"
  else
    pass "$desc（退 $CODE，无 panic 字样）"
  fi
}

# 活性下界：垃圾输入不许把前端挂住。30 秒**不是性能门禁**，是"还在动"的证据 ——
# 绝对秒数当判据会踩 docs/12 L-01/L-06，但"挂死"与"慢"是两件事，只有前者在这里判。
expect_bounded() { # <说明> <file>
  local desc="$1" file="$2" cap="${RSC_STRESS_WATCHDOG:-30}"
  local t0; t0=$(now_ns)
  OUT=$(timeout "$cap" "$RSC" check "$file" 2>&1); CODE=$?
  local ms; ms=$(ms_since "$t0")
  case "$CODE" in
    124|137) fail "$desc：$cap 秒没跑完（挂住）—— 这是活性缺陷，不是性能读数" ;;
    *)
      if printf '%s\n' "$OUT" | grep -qiE 'panicked|stack overflow|internal error'; then
        fail "$desc：退 $CODE 且崩了 —— [$(printf '%s\n' "$OUT" | grep -iE 'panicked|stack overflow|internal error' | head -1 | cut -c1-140)]"
      else
        pass "$desc（退 $CODE，$ms ms < ${cap}s 活性上界）"
      fi ;;
  esac
}

# 构建 + 运行；stdout 单独落文件（--debug 生成物每个实例打 6 行 [rsc] 追踪，
# 大样本直接倒进管道会写出几百 MB，docs/05 实测：200 万元素 486MB）。
build_src() { # <src> <件名> [额外 flag] -> 全局 OUT / CODE
  local src="$1" name="$2"; shift 2
  mkdir -p "$WORK"
  rm -f "$WORK/$name" "$WORK/$name".rs "$WORK/$name".map.json "$WORK/$name".pdb
  OUT=$(rsc build "$src" -o "$WORK/$name" --"$PROFILE" "$@" 2>&1); CODE=$?
}

run_bin() { # <件名> -> 全局 OUT / CODE（stdout 去追踪行；原始件在 $WORK/<名>.out）
  local name="$1" raw="$WORK/$name.out"
  "$WORK/$name" > "$raw" 2>&1; CODE=$?
  OUT=$(grep -v '^\[rsc\]' "$raw" 2>/dev/null || true)
  RAW_LINES=$(grep -c . "$raw" 2>/dev/null || echo 0)
}

expect_run() { # <说明> <src> <件名> <stdout 要匹配的正则>
  local desc="$1" src="$2" name="$3" want_re="$4"
  build_src "$src" "$name"
  if [[ "$CODE" != "0" ]]; then
    fail "$desc：build 退 $CODE（首行=[$(printf '%s\n' "$OUT" | head -1 | cut -c1-140)])"
    return
  fi
  run_bin "$name"
  if [[ "$CODE" != "0" ]]; then
    fail "$desc：运行退 $CODE"
    return
  fi
  if printf '%s\n' "$OUT" | grep -qE "$want_re"; then
    pass "$desc（stdout 命中 /$want_re/，追踪行数 $RAW_LINES）"
  else
    fail "$desc：stdout 没命中 /$want_re/，实际=[$(printf '%s\n' "$OUT" | head -3 | tr '\n' ' ' | cut -c1-160)]"
  fi
}

# 从一份完整 HTTP 响应里取正文字节数：先把 CRLF 归一成 LF，找第一个空行（头尾分隔），
# 再取它之后的所有字节数。两个坑都在这条路上踩过：
#   ① `awk RS="\r\n\r\n"` —— 多数 awk 只认 RS 的第一个字符 ⇒ 把整个响应当正文（69 vs 215）；
#   ② `grep -abo $'\r\n\r\n'` —— grep 按行匹配，模式里带换行**永远匹配不到** ⇒ -1。
# 正文本身带 CR 的话这里会少数几个字节；JSON 正文没有 CR，真出现就是形状不对，会红。
body_bytes() { # <响应文件> -> echo 正文字节数（找不到头尾分隔就 echo -1）
  local f="$1" n
  n=$(tr -d '\r' < "$f" 2>/dev/null | grep -n '^$' | head -1 | cut -d: -f1)
  [[ -z "$n" ]] && { echo "-1"; return; }
  tr -d '\r' < "$f" | tail -n +"$((n + 1))" | wc -c | tr -d ' '
}

# 峰值在飞实例数：从 [rsc] 追踪的 permit acquire/release 配对算出来。
# 这一路不需要 PowerShell，是跨平台的主判据；线程数采样只是它的旁证。
max_inflight() { # <raw 追踪文件> -> echo 峰值
  awk '/permit cell=.* acquire/ {c++; if(c>m)m=c}
       /permit cell=.* release/ {c--}
       END{print m+0}' "$1"
}

expect_inflight() { # <说明> <src> <件名> <允许的最大在飞实例数>
  local desc="$1" src="$2" name="$3" cap="$4"
  if [[ "$PROFILE" == "release" ]]; then
    skip "$desc：release 生成物没有 [rsc] 追踪行，量不到 permit（要这条请把 RSC_STRESS_PROFILE 设成 debug）"
    return
  fi
  build_src "$src" "$name"
  [[ "$CODE" == "0" ]] || { fail "$desc：build 退 $CODE"; return; }
  "$WORK/$name" > "$WORK/$name.out" 2>&1
  local code=$? peak
  peak=$(max_inflight "$WORK/$name.out")
  if [[ "$code" != "0" ]]; then fail "$desc：运行退 $code"; return; fi
  if [[ "$peak" -le "$cap" ]]; then
    pass "$desc：峰值在飞 $peak ≤ 上限 $cap"
  else
    fail "$desc：峰值在飞 $peak > 上限 $cap —— 限流没兜住"
  fi
}

# 进程级线程数旁证（Windows + PowerShell）。拿不到工具就 UNMEASURED，绝不记 0 ——
# 记 0 会让"测不到"读成"很省"，那是 docs/12 L-09/L-10 那一族假读数。
sample_threads() { # <进程名(不含后缀)> -> echo 峰值线程数 或 UNMEASURED
  local name="$1" out="$WORK/threads-$name.txt"
  if ! command -v powershell >/dev/null 2>&1; then echo UNMEASURED; return; fi
  rm -f "$out"
  powershell -NoProfile -ExecutionPolicy Bypass \
    -File "$STRESS_DIR/tools/threads.ps1" -Name "$name" -Out "$out" >/dev/null 2>&1
  if [[ -s "$out" ]]; then cat "$out"; else echo UNMEASURED; fi
}

expect_threads() { # <说明> <src> <件名> <线程上限>
  local desc="$1" src="$2" name="$3" cap="$4" raw max samples
  build_src "$src" "$name"
  [[ "$CODE" == "0" ]] || { fail "$desc：build 退 $CODE"; return; }
  # 采样器与程序同时起：PowerShell 冷启动要半秒左右，后起就漏采。
  ( "$WORK/$name" > "$WORK/$name.out" 2>&1 ) &
  local bp=$!
  raw=$(sample_threads "$name")
  wait $bp; local code=$?
  if [[ "$raw" == "UNMEASURED" ]]; then
    skip "$desc：本机量不到线程数（没有 powershell，或采样器没写出文件）；在飞实例数那一路才是主判据"
    return
  fi
  max=${raw%% *}
  samples=${raw##* }
  # samples=0 表示一次都没赶上（这一格跑得太短）。**0 不是读数**，不能当"很省"报成 PASS。
  if [[ "${samples:-0}" == "0" ]]; then
    skip "$desc：采样器一次都没赶上（程序在 PowerShell 冷启动之前就退出了）—— 这一格没有线程读数"
    return
  fi
  if [[ "$code" != 0 ]]; then fail "$desc：运行退 $code"; return; fi
  if [[ "$max" -le "$cap" ]]; then
    pass "$desc：峰值线程 $max ≤ $cap（采样 $samples 次）—— 形状是 min(limit,n)，不是按元素数开线程"
  else
    fail "$desc：峰值线程 $max > $cap（采样 $samples 次）—— 按元素数开线程的老缺陷复发"
  fi
}

expect_repro() { # <说明> <src> <件名>：同源码连跑两次，生成物与 .map.json 逐字节一致
  local desc="$1" src="$2" name="$3"
  local leg="$WORK/repro-$name"
  # 两腿必须写进**同一个 -o 件名**再各自把产物挪进 leg/ 比对：`.map.json` 里有一行
  # `"file": "<生成物基名>"`，两腿用不同件名会把它自己写的名字差出来（这一版先踩过：
  # 报"map.json 字节不同"，diff 一看只有那一行）—— 那是台子脏，不是被测对象漂移。
  # 两腿都带 --no-cache：否则第二腿可能整段跳过 rustc 去重放缓存，那测的是缓存而不是
  # "同一份源码能不能稳定生成同一份字节"（docs/12 L-12）。
  rm -rf "$leg"; mkdir -p "$leg" || { fail "$desc：比对目录建不出来"; return; }
  build_src "$src" "$name" --no-cache
  [[ "$CODE" == "0" ]] || { fail "$desc：第一次 build 退 $CODE"; return; }
  cp "$WORK/$name.rs" "$leg/1.rs"
  cp "$WORK/$name.map.json" "$leg/1.map.json"
  build_src "$src" "$name" --no-cache
  [[ "$CODE" == "0" ]] || { fail "$desc：第二次 build 退 $CODE"; return; }
  cp "$WORK/$name.rs" "$leg/2.rs"
  cp "$WORK/$name.map.json" "$leg/2.map.json"
  local bad=""
  cmp -s "$leg/1.rs" "$leg/2.rs" || bad="$bad .rs 字节不同（$(diff "$leg/1.rs" "$leg/2.rs" | head -2 | tr '\n' ' ' | cut -c1-120)）"
  cmp -s "$leg/1.map.json" "$leg/2.map.json" || bad="$bad .map.json 字节不同（$(diff "$leg/1.map.json" "$leg/2.map.json" | head -3 | tr '\n' ' ' | cut -c1-120)）"
  # 可执行文件字节**不比**：里面编了路径与链接器时间戳，两次独立编译必然不同，
  # 拿它当"出身证明"会假红（docs/12 L-12）。
  if [[ -z "$bad" ]]; then
    pass "$desc：.rs / .map.json 逐字节一致（sha1 $(sha1sum "$leg/1.rs" | cut -c1-12)）"
  else
    fail "$desc：$bad"
  fi
}

# ---------- 生成器（大源不进仓库，按参数现场造；README 写了怎么复现）----------
# 一条直线链：entry -> c1 -> c2 -> … -> cN（每个 Cell 收一个 i64 再传下去）。
gen_chain() { # <输出文件> <Cell 数>
  local out="$1" n="$2"
  awk -v n="$n" 'BEGIN{
    print "entry main;";
    print "";
    print "cell main;";
    print "receive(v: i64);";
    print "jump c1 go with(v -> v);";
    for (i = 1; i <= n; i++) {
      print "";
      print "cell c" i ";";
      print "receive(v: i64);";
      if (i < n) print "jump c" i+1 " go with(v -> v);";
      else { print "let w = v + 1;"; print "exit go with(w -> w);"; }
    }
  }' > "$out"
}

# `jump and w over items` 的模板：元素数与上限都由参数给；lim 写 NONE 就整段不写
# （默认上限是 available_parallelism()，那一格的判据要换成 CPU 逻辑核数）。
# 抄 bench/pipeline_and.rscel 的合法形状（items 在 jump 之前取长度：over 会把 Vec move 进组）。
gen_and_over() { # <输出文件> <元素数> <concurrent_limit 文本或 NONE> <组名>
  local out="$1" n="$2" lim="$3" g="${4:-g1}" clause=""
  [[ "$lim" != "NONE" ]] && clause=" concurrent_limit = $lim"
  cat > "$out" <<EOF
// 由 stress/lib.sh 的 gen_and_over 生成：$n 个元素，concurrent_limit 写成「${lim}」。
entry main;

cell main;
receive();
let items: Vec<i64> = (1..=${n}i64).collect();
let total = items.len();
jump and w over items${clause} group $g;
jump sync $g;
println!("done={}", total);
exit go with();

cell w;
receive(x: i64);
jump stage1 go with(x -> v);

cell stage1;
receive(v: i64);
let y = v * 2 + 1;
exit go with(y -> d);
EOF
}

# 深度递归：deep 自递归 N 层（recurse + 紧邻 sync ⇒ 内联），spin 一段 loop 归约。
# 形状在 target/scratch 实测过：depth=200 时输出 `deep= 200  sum= 500500`（和是 1..1000）。
gen_deep() { # <输出文件> <递归深度> <loop 上界>
  local out="$1" d="$2" lp="$3"
  cat > "$out" <<EOF
// 由 stress/lib.sh 的 gen_deep 生成：递归 $d 层 + 到 $lp 的 loop 归约混在一张图里。
entry main;

cell main;
receive();
let mut deep_val: Option<i64> = None;
jump recurse deep go with(${d}i64 -> n) return(d -> deep_val) group gdeep;
jump sync gdeep;
let mut sum_val: Option<i64> = None;
jump recurse spin go with(0i64 -> acc, 1i64 -> i) return(s -> sum_val) group gspin;
jump sync gspin;
out("deep=", deep_val.unwrap_or(-1), " sum=", sum_val.unwrap_or(-1));
exit go with();

cell deep;
receive(n: i64);
let mut sub: Option<i64> = None;
let m: i64 = n - 1;
jump recurse deep when m > 0 go with(m -> n) return(d -> sub) group rr;
jump sync rr;
let d = sub.unwrap_or(0) + 1;
exit go with(d -> d);

cell spin;
receive(acc: i64, i: i64);
let next_acc = acc + i;
let next_i = i + 1;
jump loop spin when next_i <= ${lp} go with(next_acc, next_i);
exit go with(next_acc -> s);
EOF
}

# ---------- 计时原语（口径与 crates/rscel-parser/tests/keyword_gate.rs 同源）----------
# 绝对秒数在这台机器上不是判据（docs/12 L-01/L-06）：只比**同窗双规模比值**，
# 每条腿取多轮里的最小值。比值阈值 8.0 = "规模 4 倍、时间最多 8 倍"，
# 线性应得 ~4、二次应得 ~16 ⇒ 拓扑构造退化成二次时这一条必红。
timed_check() { # <file> -> 全局 T_MS / CODE / OUT
  local t0; t0=$(now_ns)
  check_src "$1"
  T_MS=$(ms_since "$t0")
}
