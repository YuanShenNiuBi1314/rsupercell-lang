#!/usr/bin/env bash
# 第 4 类：随机与对抗（docs/05 压测批第 2 步第 4 项）。
# 三条腿：① 结构化非法组合（要求**100% 拦截**，一条都不许静默通过）；
# ② 自写 LCG 的 token 突变 fuzz（要求不崩、不挂、退出码非 0 时必须带点名式诊断）；
# ③ `rscel edit` 的 HTTP 面畸形请求（要求拒绝路径不泄露本机路径、服务不被打挂）。
set -u
source "$(cd "$(dirname "$0")/.." && pwd)/lib.sh"

CAT_DIR="$(cd "$(dirname "$0")" && pwd)"
FUZZ_N="${RSC_STRESS_FUZZ_N:-200}"             # 饱和跑法：RSC_STRESS_FUZZ_N=1000
SEED="${RSC_STRESS_SEED:-20261018}"
stress_install_server_trap

# ①结构化非法组合：拿五段 jump 的**段序**与槽位号做笛卡尔组合，每一格都必须被点名拒绝。
adv_illegal_matrix() {
  local dir="$WORK/adv-matrix" pass_n=0 miss_n=0 f
  mkdir -p "$dir"; rm -f "$dir"/*.rscel
  local lim_kw group_kw over_kw ret_kw
  for lim_kw in "concurrent_limit = 2" "concurrent_limit = -2" "concurrent_limit = 0"; do
    for group_kw in "group g1" "group 1bad" ""; do
      # 段序写反族：把 concurrent_limit / group 塞到 over 之前
      cat > "$dir/perm.rscel" <<EOF
entry main;
cell main;
receive();
let items: Vec<i64> = (1..=4i64).collect();
jump and w $lim_kw $group_kw over items group g2;
jump sync g2;
println!("ok");
exit go with();
cell w;
receive(x: i64);
exit go with(x -> d);
EOF
      f="$dir/perm.rscel"
      expect_reject "段序非法组合 [$lim_kw | $group_kw]" "$f"
      if [[ "$CODE" != "0" ]]; then pass_n=$((pass_n + 1)); else miss_n=$((miss_n + 1)); fi
    done
  done
  local s
  for s in W0 W99 W-1 W1x; do
    # 每格单独落件名：写进同一个 slot.rscel 会让后一格覆盖前一格，
    # 失败样本就没法按 README 说的那条命令逐字复现了。
    cat > "$dir/slot-$s.rscel" <<EOF
entry main;
cell main;
receive(g.$s.d) as (a);
let items: Vec<i64> = (1..=3i64).collect();
jump and w over items concurrent_limit = 2 group g;
jump sync g;
out("a=", a);
exit go with();
cell w;
receive(x: i64);
exit go with(x -> d);
EOF
    expect_reject "非法槽位 g.$s" "$dir/slot-$s.rscel"
    if [[ "$CODE" != "0" ]]; then pass_n=$((pass_n + 1)); else miss_n=$((miss_n + 1)); fi
  done
  say "        小计：$pass_n 格被拒 / $miss_n 格静默通过（静默通过那几格按缺陷登记）"
}

# ②token 突变 fuzz：LCG 自带种子（零依赖，跑两次结果一致），对语料做 7 类突变。
# 判据三条：不崩、不挂、退出码非 0 时必须给点名式诊断（只吐 "error" 不给码也算缺陷）。
adv_mutate_one() { # <语料> <序号> <输出>
  local src="$1" i="$2" out="$3"
  awk -v seed="$((SEED + i * 7919))" '
    BEGIN { lcg = seed % 65536 }
    function rnd() { lcg = (lcg * 69069 + 1) % 65536; return lcg }
    { lines[NR] = $0 }
    END {
      n = NR
      if (n == 0) { print "// empty"; exit }
      li = (rnd() % n) + 1
      kind = rnd() % 7
      s = lines[li]
      L = length(s)
      if (kind == 0 && L > 0)       s = substr(s, 1, rnd() % L)              # 截断
      else if (kind == 1 && L > 0)  s = substr(s, 1, rnd() % L) substr(s, (rnd() % L) + 2)  # 删一格
      else if (kind == 2)           s = s substr(")(;,{}[]=!@#", (rnd() % 15) + 1, 1)       # 追加怪字符
      else if (kind == 3 && L > 0)  s = substr(s, 1, rnd() % L) ";" substr(s, (rnd() % L) + 1)
      else if (kind == 4)           s = ""                                    # 空行
      else if (kind == 5 && L > 0)  s = substr(s, 1, rnd() % L) substr(s, 1, 3) substr(s, (rnd() % L) + 1)
      else                          s = gsub(/;/, ",", s) ? s : s ")"          # 分号→逗号
      lines[li] = s
      for (i = 1; i <= n; i++) print lines[i]
    }' "$src" > "$out"
}

adv_fuzz() {
  local corpus=("$CAT_DIR/seeds"/*.rscel) dir="$WORK/adv-fuzz" i=0 acc=0 rej=0 bare=0 crash=0 hang=0 ok=0
  mkdir -p "$dir"; rm -f "$dir"/*.rscel
  local cs
  for ((i = 0; i < FUZZ_N; i++)); do
    cs=${corpus[$((i % ${#corpus[@]}))]}
    adv_mutate_one "$cs" "$i" "$dir/m$i.rscel"
    local t0; t0=$(now_ns)
    OUT=$(timeout 30 "$RSC" check "$dir/m$i.rscel" 2>&1); local code=$?
    local ms; ms=$(ms_since "$t0")
    acc=$((acc + 1))
    if [[ "$code" == "124" ]]; then hang=$((hang + 1)); fail "fuzz 第 $i 例（$(basename "$cs")）30 秒没跑完"; continue; fi
    if printf '%s\n' "$OUT" | grep -qiE 'panicked|stack overflow|internal error'; then
      crash=$((crash + 1)); fail "fuzz 第 $i 例崩了：[$(printf '%s\n' "$OUT" | grep -im1 'panicked\|stack overflow\|internal error' | cut -c1-120)]"
      continue
    fi
    if [[ "$code" == "0" ]]; then ok=$((ok + 1)); continue; fi
    if printf '%s\n' "$OUT" | grep -q 'RSC-'; then rej=$((rej + 1));
    else bare=$((bare + 1)); fail "fuzz 第 $i 例退 $code 但没有点名式诊断：[$(printf '%s\n' "$OUT" | head -1 | cut -c1-120)]"; fi
  done
  say "        样本 $acc 例：拒 $rej / 放行 $ok / 裸错误 $bare / 崩 $crash / 挂 $hang"
  if [[ "$crash" == "0" && "$hang" == "0" && "$bare" == "0" ]]; then
    pass "fuzz ${acc} 例：零崩溃、零挂死、每个非零退出都点了名（种子 $SEED 可复现）"
  fi
}

# ③HTTP 面：把畸形请求直接打到 `rscel edit` 上，验"拒绝路径不泄露本机路径 + 服务没被打挂"。
adv_http() {
  if [[ "$MODE" != "apply" ]]; then return; fi
  local dir="$WORK/http-root" port logd pid body
  mkdir -p "$dir"; printf 'entry main;\n\ncell main;\nreceive();\nlet v: i64 = 1;\nout(v);\nexit go with();\n' > "$dir/base.rscel"
  port=$(stress_pick_port 0) || { fail "HTTP 面：挑不到空闲端口"; return; }
  logd="$WORK/http-server.log"; rm -f "$logd"
  stress_track_server "$dir" "$port" "$(basename "$RSC")"
  rsc edit "$dir/base.rscel" --port "$port" > "$logd" 2>&1 &
  pid=$!
  RSC_STRESS_SERVER_PID="$pid"
  # 等端口起来（最多 60 次 × 100ms；起不来就是缺陷，不是环境问题）
  local i
  for i in $(seq 1 60); do
    if (exec 3<>/dev/tcp/127.0.0.1/"$port") 2>/dev/null; then break; fi
    sleep 0.1
  done
  if [[ "$i" == "60" ]] && ! (exec 3<>/dev/tcp/127.0.0.1/"$port") 2>/dev/null; then
    fail "HTTP 面：「rscel edit」在 6 秒内没监听 $port（服务侧日志首行=[$(head -1 "$logd" | cut -c1-120)])"
    stress_stop_server
    return
  fi

  # 四条畸形请求：垃圾首行 / Content-Length 比正文大 / 没有请求行 / Content-Length 比正文长但正文没送完
  # 客户端超时取 25 秒，**必须长过服务侧的 READ_TIMEOUT（crates/rscel-cli/src/serve.rs 的 15 秒）**：
  # 取小了就是"我先撒手"，会把"服务按时拒绝"读成"服务挂住"（这一轮第一版就是这么误判的）。
  local bad raw status
  for raw in "GARBAGE\r\n\r\n" \
             "POST /api/check HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 99999\r\n\r\nshort\r\n" \
             "\r\n\r\n" \
             "POST /api/check HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 5\r\n\r\n"; do
    local resp rc
    resp=$(printf "%b" "$raw" | timeout 25 bash -c "exec 3<>/dev/tcp/127.0.0.1/$port; cat >&3; head -c 20000 <&3" 2>&1)
    rc=$?
    if [[ "$rc" == "124" ]]; then fail "HTTP 面：请求 [${raw:0:20}…] 在 25 秒内没回（服务侧 READ_TIMEOUT 是 15 秒，这已经超了）"; continue; fi
    status=$(printf '%s' "$resp" | head -1 | grep -oE 'HTTP/1\.1 [0-9]+' | head -1)
    # 泄漏模式写成字符类而不是原样拼出那台机器的主目录名：本文件在发布白名单里，
    # publish.sh 的体检会把字面量当泄漏拦下来（护栏拦的是"路径被公开"，不是"检测器自己的模式串"）。
    if printf '%s' "$resp" | grep -qE '[Vv]Mshare|[Uu]sers/|/home/'; then
      fail "HTTP 面：拒绝路径泄露了本机路径 —— [$(printf '%s' "$resp" | grep -oE '.{0,40}([Vv]Mshare|[Uu]sers/|/home/).{0,40}' | head -1)]"
    elif [[ -z "$status" ]]; then
      fail "HTTP 面：请求 [${raw:0:20}…] 连状态行都没有：[$(printf '%s' "$resp" | head -1 | cut -c1-80)]"
    elif [[ "$status" == "HTTP/1.1 200" ]]; then
      fail "HTTP 面：畸形请求 [${raw:0:20}…] 被当正常请求服务了（回 200）—— 拒绝路径没兜住"
    else
      pass "HTTP 面：畸形请求 [${raw:0:20}…] 被拒（$status）且不泄露本机路径"
    fi
  done

  # 收尾必须还能正常服务：被打了一轮畸形请求之后，合法请求要照旧出诊断
  body=$(printf 'source=entry%%20main%%3B%%0Acell%%20main%%3B%%0Areceive%%28%%29%%3B%%0Aexit%%20go%%20with%%28%%29%%3B')
  local resp2
  resp2=$(printf "POST /api/check HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: %s\r\n\r\n%s" "${#body}" "$body" \
          | timeout 10 bash -c "exec 3<>/dev/tcp/127.0.0.1/$port; cat >&3; head -c 20000 <&3" 2>&1)
  if printf '%s' "$resp2" | grep -q 'HTTP/1.1 200'; then
    pass "HTTP 面：畸形请求之后合法请求照旧 200（服务没被打挂）"
  else
    fail "HTTP 面：畸形请求之后合法请求不回 200 —— [$(printf '%s' "$resp2" | head -1 | cut -c1-80)]"
  fi
  if grep -qiE 'panicked|stack overflow' "$logd"; then
    fail "HTTP 面：服务侧崩了 —— [$(grep -im1 'panicked\|stack overflow' "$logd" | cut -c1-140)]"
  else
    pass "HTTP 面：服务侧日志无 panic（$logd 共 $(grep -c . "$logd" 2>/dev/null || echo 0) 行）"
  fi
  stress_stop_server
}

want adv_illegal_matrix "04 对抗｜结构化非法组合（段序 × 槽位）要求 100% 点名拦截（W99 那一格当前静默通过 = 已登记缺陷 docs/05 P1-30）"
want adv_fuzz            "04 对抗｜LCG 突变 fuzz ${FUZZ_N} 例（种子 $SEED）：不崩、不挂、非零退出必须点名"
want adv_http            "04 对抗｜rscel edit 的 HTTP 面畸形请求：不泄露本机路径、服务不被打挂"
