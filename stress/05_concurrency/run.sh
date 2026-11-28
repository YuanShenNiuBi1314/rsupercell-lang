#!/usr/bin/env bash
# 第 5 类：并发与一致性（docs/05 压测批第 2 步第 5 项）。
# 打的是 `rscel edit` 那台服务：并发请求互不串内容、会话内串行不被绕过、
# 失败路径的退出码必须进结果（不许"看起来成功"）。
set -u
source "$(cd "$(dirname "$0")/.." && pwd)/lib.sh"

PORT="${RSC_STRESS_PORT:-0}"     # 0 = 随机挑一个高位端口
DIR="$WORK/http5"
LOGD="$WORK/http5-server.log"

# 表单编码：只依赖 sed（发布物里不许出现 python/perl）。% 必须第一个换，否则会把
# 后面生成的 %20 二次编码成 %2520。
urlencode() {
  sed -e ':a' -e 'N' -e '$!ba' \
      -e 's/%/%25/g; s/\n/%0A/g; s/ /%20/g; s/;/%3B/g; s/(/%28/g; s/)/%29/g; s/,/%2C/g; s/:/%3A/g; s/=/%3D/g; s/"/%22/g; s/\[/%5B/g; s/\]/%5D/g; s/{/%7B/g; s/}/%7D/g; s/+/%2B/g; s/&/%26/g; s/|/%7C/g; s/!/%21/g; s/\//%2F/g; s/\*/%2A/g; s/</%3C/g; s/>/%3E/g' \
      | tr -d '\n'
}

SERVER_PID=""
stress_install_server_trap
start_server() {
  mkdir -p "$DIR"
  printf 'entry main;\n\ncell main;\nreceive();\nlet v: i64 = 1;\nout(v);\nexit go with();\n' > "$DIR/base.rscel"
  local next_port
  next_port=$(stress_pick_port "$PORT") || { say "        并发面：挑不到空闲端口（请求端口=$PORT）"; return 1; }
  PORT="$next_port"
  rm -f "$LOGD"
  stress_track_server "$DIR" "$PORT" "$(basename "$RSC")"
  rsc edit "$DIR/base.rscel" --port "$PORT" --workdir "$DIR" > "$LOGD" 2>&1 &
  SERVER_PID=$!
  RSC_STRESS_SERVER_PID="$SERVER_PID"
  local i
  for i in $(seq 1 80); do
    (exec 3<>"/dev/tcp/127.0.0.1/$PORT") 2>/dev/null && return 0
    sleep 0.1
  done
  return 1
}

stop_server() {
  local rc=0
  stress_stop_server || rc=$?
  SERVER_PID=""
  return "$rc"
}

# <path> <body> <响应输出文件>：把一条 HTTP/1.1 请求写进去、把响应整份读出来。
http_post() {
  local path="$1" body="$2" out="$3"
  local n=${#body}
  printf "POST %s HTTP/1.1\r\nHost: 127.0.0.1:%s\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: %s\r\nConnection: close\r\n\r\n%s" \
    "$path" "$PORT" "$n" "$body" \
    | timeout 30 bash -c "exec 3<>/dev/tcp/127.0.0.1/$PORT; cat >&3; cat <&3" > "$out" 2>&1
  return $?
}

LEGAL='entry main;
cell main;
receive(v: i64);
let w = v * 2;
exit go with(w -> w);'
ILLEGAL='entry main;
cell main;
receive(v: i64);
jump nowhere go with(v -> v);'

# ①并发 /api/check：一半合法一半非法，每路的响应必须只反映自己那份源。
# 串内容的形状是"响应 200 但把别人的诊断装进来"或反过来，所以每条都单独判。
conc_crosstalk() {
  if ! start_server; then fail "并发面：「rscel edit」 没在 $PORT 上起来（日志首行=[$(head -1 "$LOGD" | cut -c1-120)])"; stop_server; return; fi
  local i ok_n=0 bad_n=0
  local le ge
  le=$(printf '%s' "$LEGAL" | urlencode)
  ge=$(printf '%s' "$ILLEGAL" | urlencode)
  # 只等自己派出去的那几路。**裸 `wait` 会把后台的 rscel edit 也等上**，
  # 服务永远不退出 ⇒ 整条用例永久挂住（这一版就是这么卡死的）。
  local pids=()
  for i in $(seq 1 6); do
    if [[ $((i % 2)) == 0 ]]; then
      http_post /api/check "source=$le" "$DIR/c$i.out" &
    else
      http_post /api/check "source=$ge" "$DIR/c$i.out" &
    fi
    pids+=("$!")
  done
  for i in "${pids[@]}"; do wait "$i"; done
  for i in $(seq 1 6); do
    local want_diag file="$DIR/c$i.out"
    if [[ $((i % 2)) == 0 ]]; then want_diag="no"; else want_diag="yes"; fi
    local cl bl
    cl=$(sed -n 's/^[Cc]ontent-[Ll]ength: *\([0-9]*\).*/\1/p' "$file" 2>/dev/null | head -1 | tr -d '\r')
    bl=$(body_bytes "$file")
    if [[ -z "$cl" ]]; then bad_n=$((bad_n + 1)); fail "并发 check 第 $i 路：响应没有 Content-Length（前端会永久挂着）"; continue; fi
    if [[ "$cl" != "$bl" ]]; then bad_n=$((bad_n + 1)); fail "并发 check 第 $i 路：Content-Length=$cl 与正文字节 $bl 不符"; continue; fi
    # 机读字段的口径（api.rs 里那句注释）：诊断给**数字 code** + 单独的 severity，前端自己拼
    # `RSC-${severity 首字母}${code 补零到三位}`。所以这里不许拿 "RSC-" 字符串去 grep 响应 ——
    # HTTP 面从来不写码串，那是设计而不是漏码（docs/05 P2-⑥ 定的分工）。
    # 两个字段按出现顺序 zip，不按"同一对象里谁在前"判：code 确实排在 severity 前面，
    # 但按对象内顺序解析会把它当成空 severity（上一版就是这么漏掉整条诊断的）。
    local codes sevs n_c n_s assembled
    codes=$(tr -d '\r' < "$file" | grep -oE '"code": *[0-9]+' | grep -oE '[0-9]+')
    sevs=$(tr -d '\r' < "$file" | grep -oE '"severity": *"(error|warning)"' | sed 's/.*: *"//; s/"//')
    n_c=$(printf '%s\n' "$codes" | grep -c . || true)
    n_s=$(printf '%s\n' "$sevs" | grep -c . || true)
    if [[ "$n_c" != "$n_s" ]]; then
      bad_n=$((bad_n + 1)); fail "并发 check 第 $i 路：code 有 $n_c 个而 severity 有 $n_s 个 —— 机读字段不成对"; continue
    fi
    assembled=$(paste -d' ' <(printf '%s\n' "$sevs") <(printf '%s\n' "$codes") \
                | awk 'NF==2 {printf "RSC-%s%03d ", toupper(substr($1,1,1)), $2}')
    if [[ "$want_diag" == "yes" ]]; then
      if [[ -z "$assembled" ]]; then
        bad_n=$((bad_n + 1)); fail "并发 check 第 $i 路（非法源）没有机读诊断：[$(tr -d '\r' < "$file" | tail -1 | cut -c1-80)]"
      elif ! printf '%s' "$assembled" | grep -qE 'RSC-E[0-9]{3}'; then
        bad_n=$((bad_n + 1)); fail "并发 check 第 $i 路：severity+code 拼不出 error 级码串（[$assembled]）"
      else
        ok_n=$((ok_n + 1))
      fi
    else
      if tr -d '\r' < "$file" | grep -qE '"errors": *0'; then
        ok_n=$((ok_n + 1))
      else
        bad_n=$((bad_n + 1)); fail "并发 check 第 $i 路（合法源）却报了错 —— 大概率是别人的诊断串进来了：[$assembled]"
      fi
    fi
  done
  stop_server
  if [[ "$bad_n" == "0" ]]; then
    pass "并发 check 6 路：$ok_n 路各归各的响应，Content-Length 全对得上"
  else
    fail "并发 check 6 路：$bad_n 路形状不对（详情见上一屏）"
  fi
}

# ②并发 save 两个不同文件：每个文件落的内容必须是自己那份，谁也不许覆盖谁。
conc_save() {
  if ! start_server; then fail "并发面：「rscel edit」 没在 $PORT 上起来"; stop_server; return; fi
  local a b ea eb
  a="$DIR/saved_a.rscel"; b="$DIR/saved_b.rscel"
  rm -f "$a" "$b"
  ea=$(printf 'entry main;\ncell main;\nreceive();\nlet a1: i64 = 1;\nexit go with();\n' | urlencode)
  eb=$(printf 'entry main;\ncell main;\nreceive();\nlet b2: i64 = 2;\nexit go with();\n' | urlencode)
  http_post /api/save "file=saved_a.rscel&source=$ea" "$DIR/sa.out" &
  local p1=$!
  http_post /api/save "file=saved_b.rscel&source=$eb" "$DIR/sb.out" &
  local p2=$!
  wait $p1; wait $p2
  stop_server
  local bad=""
  [[ -f "$a" ]] || bad="$bad saved_a.rscel 没落盘"
  [[ -f "$b" ]] || bad="$bad saved_b.rscel 没落盘"
  grep -q 'a1' "$a" 2>/dev/null || bad="$bad a 文件里没有它自己的内容（a1）"
  grep -q 'b2' "$b" 2>/dev/null || bad="$bad b 文件里没有它自己的内容（b2）"
  grep -q 'b2' "$a" 2>/dev/null && bad="$bad 串了：b 的内容出现在 a 文件里"
  grep -q 'a1' "$b" 2>/dev/null && bad="$bad 串了：a 的内容出现在 b 文件里"
  if [[ -z "$bad" ]]; then pass "并发 save 两路：各写各的文件，内容没有互相覆盖"; else fail "并发 save：$bad"; fi
}

# ③失败路径必须进结果：非法源的 /api/check 可以回 200（请求被正常服务），
# 但正文里的 errors 不许是 0、也不许带 "ok":true —— 那才是"看起来成功"。
conc_exitcode() {
  if ! start_server; then fail "并发面：「rscel edit」 没在 $PORT 上起来"; stop_server; return; fi
  local ge
  ge=$(printf '%s' "$ILLEGAL" | urlencode)
  http_post /api/check "source=$ge" "$DIR/e.out"
  local errs code
  errs=$(tr -d '\r' < "$DIR/e.out" | sed -n 's/.*"errors": *\([0-9]*\).*/\1/p' | head -1)
  code=$(tr -d '\r' < "$DIR/e.out" | awk '/"code"/{if (match($0,/[0-9]+/)) {print substr($0,RSTART,RLENGTH); exit}}')
  stop_server
  if [[ "${errs:-}" == "0" ]]; then
    fail "非法源的 /api/check 报了 errors:0 —— 失败没进结果，这就是「看起来成功」"
  elif [[ -z "$errs" ]]; then
    fail "非法源的响应里没有 errors 字段：[$(tr -d '\r' < "$DIR/e.out" | tail -1 | cut -c1-80)]"
  elif [[ -z "$code" ]]; then
    fail "非法源的响应有 errors:$errs 但没有机读 code —— 前端拼不出码串（api.rs 的分工：给数字 code + severity）"
  else
    pass "非法源的 /api/check 把失败带进了结果（errors=$errs，机读 code=$code，前端可拼成 RSC-E$(printf '%03d' "$code")）"
  fi
}

want conc_crosstalk "05 并发｜6 路并发 /api/check：响应互不串内容、Content-Length 逐路对得上"
want conc_save      "05 并发｜两路并发 /api/save 写不同文件：各写各的，不互相覆盖"
want conc_exitcode  "05 并发｜失败路径的退出码必须进结果（非法源不许回 ok:true）"
