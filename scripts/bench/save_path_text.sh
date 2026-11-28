#!/usr/bin/env bash
# `/api/save` 与启动横幅的**路径文案**读数台（docs/05 P1-17 的入库台）。
#
# # 这台量什么
# 不量时间，只量**给用户抄的那串字**。四条对外文案 + 一条回传闭环：
#   G1  400 拒绝文案（`file=inside/inner.rscel`，`inside/` 预先建好）——条目点名的那一格：
#       两个路径都出自 `std::fs::canonicalize`，Windows 上带 `\\?\` verbatim 前缀；
#   G2  启动横幅的「可写范围」那一行（写根取自命令行里那份**字面**父目录，可能含 `/`）；
#   G3  「已保存到 …」与 `file` 字段（`workdir.join(用户传的名字)` ⇒ `/` 与 `\` 混着印）；
#   G4  `--workdir` 指向不存在的目录时的那句启动错误；
#   G5  **回传闭环**：把 G3 返回的 `file` 原样再 POST 一次 `/api/save`。
#       前端就是这么做的（`editor.html`：`state.file = r.file`，下一次保存 POST `state.file`），
#       所以这一格答的是「用户在页面上按第二次保存会不会被拒」，与文案无关但同一段代码。
#   G6  `/api/build` 响应里的 `rsPath`/`mapPath`/`exePath` 三串文本（页面拿去印）。
#
# # 为什么必须落盘成脚本而不是手敲 curl
# ① 要起一个常驻服务并回收它 —— 进程操作按批次 prompt 第 0 条 A 走脚本，且**只收本脚本自己
#    起的那一个 PID**（启动前记下命令行，收尾时核对命令行里含本次夹具目录才动）；
# ② 夹具目录每臂新建、只写 `target/` 下，不碰仓库文件；
# ③ 两臂（改前/改后）要用**同一段代码**采读数，手敲必然漂移。
#
# # 两条 Windows/Git-Bash 混合环境才有的坑（本批实测，都写进判据里了）
# ① `stress/05_concurrency/run.sh` 的 `stop_server` 用裸 `kill "$SERVER_PID"`，本批开工时仓库里
#    残留 **10** 个 `rscel.exe edit ... target/stress/...` 进程，而 `target/release/rscel.exe`
#    因为被运行中的镜像占住而**换不掉**（⇒ 本批两臂二进制都建在 `target/` 下的副本）。
# ② 更要命的是 **Git Bash 的 `$!` 不是 Windows 的 ProcessId**（实测 `$!`=21249 而 netstat 上
#    那个端口的 `OwningProcess`=64716），所以 `kill`/`taskkill //PID $!`/`Get-Process -Id $!`
#    **全都打空** —— 本台第一版就是这样把 7 个服务全留在机器上的（不是没写 trap，是 PID 错了）。
#    ⇒ 收尾改成「按命令行同时含本次夹具目录与本次端口」反查真 PID 再 `taskkill`，
#    两条条件都命中才动，绝不按镜像名或端口单独匹配（会打到别的批次的服务）。
#
# # 用法
#   bash scripts/bench/save_path_text.sh                        # 干跑：只列动作清单
#   RSC_BIN=target/scratch/batch-p117/before_rscel.exe \
#     bash scripts/bench/save_path_text.sh --apply --tag before # 真跑，读数进 logs/
#
# 环境变量：
#   RSC_BIN   被测二进制（**必须**指到 scratch 里的副本：运行中的 exe 换不掉）。
#   RSC_SPT_TAG 臂标签（默认 before）；--tag 优先。
#   RSC_SPT_PORT 端口（默认 0 = 自己在 28000–28999 里挑一个没被占的；绝不复用别人的端口，
#                也绝不因为端口冲突去杀别人的进程）。
#   RSC_SPT_BUILD=0 跳过 G6（那一格要真起 rustc，慢十几秒）。
set -uo pipefail
cd "$(dirname "$0")/../.."

REPO="$(pwd)"
LOG=logs/save_path_text.log
APPLY=0
TAG="${RSC_SPT_TAG:-before}"
PORT="${RSC_SPT_PORT:-0}"
# G7 那一格用的端口要到跑到那儿才知道；先占位成空，trap 才敢无脑调 stop_by_fixture_port
PORT7=""
DO_BUILD="${RSC_SPT_BUILD:-1}"

while [ $# -gt 0 ]; do
  case "$1" in
    --apply) APPLY=1; shift ;;
    --tag) TAG=$2; shift 2 ;;
    --port) PORT=$2; shift 2 ;;
    *) echo "未知参数：$1" >&2; exit 64 ;;
  esac
done

RSC="${RSC_BIN:-target/scratch/batch-$TAG/before_rscel.exe}"
# 反查进程时要按**镜像名**再挡一道：本台跑的是 `target/` 下的副本（before_rscel.exe /
# after_rscel.exe），光按命令行里的目录与端口匹配，理论上还能撞上一个恰好带同一段
# `--port N` 与同一个目录的别的进程（而 powershell 自己那条查询语句就是活教材，见下）。
RSC_IMG=$(basename "$RSC")
OUT="$REPO/target/scratch/batch-p117/$TAG"
# python 的 stdout 默认按控制台码页（这台机器是 GBK）写，重定向进 UTF-8 的读数文件就把
# 中文洗成乱码（路径是 ASCII 所以判据没受影响，但读数要能给人读）。显式指定 UTF-8。
export PYTHONIOENCODING=utf-8

log() { mkdir -p logs; printf '%s %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$*" >> "$LOG"; }

# ------------------------------------------------------------------ 判据小工具
# verbatim 前缀就是 `\\?\` 这四个字符；用变量装needle，免得 `[[ ]]` 与 `${s#…}` 两套转义规则混在一起。
VERBATIM_NEEDLE='\\?\'
# count_verbatim：串里还有没有 `\\?\`（用户抄不进资源管理器的那个前缀），数出现次数
count_verbatim() {
  local s=$1 n=0
  while [[ "$s" == *"$VERBATIM_NEEDLE"* ]]; do
    n=$((n + 1))
    s=${s#*"$VERBATIM_NEEDLE"}
  done
  echo "$n"
}
# 混分隔符：同一段里既出现 `/` 又出现 `\`（`\r\n\t` 这类转义不在文案里，不必排）
mixed_sep() {
  local s=$1
  [[ $s == */* && $s == *\\* ]] && echo 1 || echo 0
}
# 解过 JSON 转义的字段值 —— 前端 `JSON.parse` 拿到的就是这一份，
# 直接 sed 抠原始 body 会把 `\\` 当成两个字面反斜杠带回去，回传那一格就不是同一个请求了。
json_field() { # json_field <body-file> <字段名>
  python3 - "$1" "$2" <<'PY'
import json, sys
obj = json.loads(open(sys.argv[1], encoding="utf-8").read())
v = obj.get(sys.argv[2], "")
print(v if isinstance(v, str) else "")
PY
}

ACTIONS=(
  "夹具：新建 $OUT/doc 写 base.rscel（LEGAL），并在其下预建 inside/"
  "起服务：$RSC edit <带 / 的绝对文档路径> --port <自动挑空端口> --workdir <带 / 的绝对目录>，收横幅（G2）"
  "G1 POST /api/save file=inside/inner.rscel ⇒ 取 400 文案（判 \\?\\ 前缀与混分隔符）"
  "G3 POST /api/save file=brand_new.rscel ⇒ 取 message 与 file（判混分隔符）"
  "G5 把 G3 的 file 原样再 POST 一次 ⇒ 取 HTTP 状态与文案（页面第二次保存的真实形状）"
  "G6 POST /api/build mode=debug ⇒ 取 rsPath/mapPath/exePath 三串文本"
  "G4 起一条 --workdir 指到不存在目录的命令 ⇒ 取那句启动错误并核退出码（应当 3）"
  "G7 再起一条**相对带目录**的文档（edit target/…/doc/base.rscel）：先 file= 存回文档、再把回执的 file 原样 POST 回去（页面第二次保存的形状），取两次状态码与文案、两份横幅"
  "收尾：只 taskkill 本脚本起的 PID（先核命令行），trap 做 + 事后核验；夹具留在 target/ 下不删"
)

if [ $APPLY -ne 1 ]; then
  echo "干跑（未执行任何动作）。参数：TAG=$TAG RSC_BIN=$RSC OUT=$OUT DO_BUILD=$DO_BUILD"
  printf '  - %s\n' "${ACTIONS[@]}"
  echo "加 --apply 才真跑。"
  exit 0
fi

[[ -f "$RSC" ]] || { echo "找不到被测二进制：$RSC"; exit 1; }
BIN_SHA=$(sha1sum "$RSC" | cut -c1-12)
mkdir -p "$OUT"
rm -f "$OUT"/*.txt "$OUT"/server.log 2>/dev/null

DOC_DIR="$OUT/doc"
mkdir -p "$DOC_DIR/inside"
printf 'entry main;\n\ncell main;\nreceive();\nlet v: i64 = 1;\nout(v);\nexit go with();\n' > "$DOC_DIR/base.rscel"
# `cygpath -m` 出的是 `D:/proj/doc` 这种**Windows 能用、分隔符是 `/`** 的形状 ——
# 就是 2026-10-15 登记这一格时用户实际会敲的那一份（本批在残留进程命令行里又见到一次）。
# 直接传 MSYS 的 `/d/…` 要靠自动转换，判据不该压在转换规则上。
DOC_WIN=$(cygpath -m "$DOC_DIR")

# 挑端口：28000–28999 里第一个连不上的（连得上=有人占着，跳过；绝不动别人的进程）
pick_port() {
  local p
  for p in $(seq 28000 28099); do
    (exec 3<>"/dev/tcp/127.0.0.1/$p") 2>/dev/null || { echo "$p"; return 0; }
  done
  return 1
}
[ "$PORT" != 0 ] || PORT=$(pick_port) || { echo "28000-28099 全被占"; exit 1; }
BASE="http://127.0.0.1:$PORT"

# 收服务：按「命令行含本次夹具」+「命令行含本次端口」反查**真 Windows PID**。
# 为什么不能拿 `$!`：Git Bash 给后台任务的是它自己的 pid，跟 Windows 的 ProcessId 不是一个数
# （本批实测：`$!`=21249，netstat 上那个端口的 OwningProcess=64716）⇒ 任何
# `taskkill //PID $!` 与 `Get-Process -Id $!` 都打空，服务全留在机器上。
# 为什么两个条件都要：光按夹具目录匹配会误伤别的批次在同一棵树里的服务，光按端口匹配
# 会打到一个数字撞上却毫不相干的过程。两条都命中才动。
# 反查用的夹具串取**相对那一段**：G2/G1…G6 的服务是用绝对路径（`D:/…`）起的，而 G7 那一格
# 刻意用相对带目录的路径起（`target/scratch/batch-p117/<tag>/doc/base.rscel`），
# 拿绝对夹具目录去比会**判不到 G7 那个服务**（本批第一版就是这么又漏了一次）。
# `target/scratch/batch-p117/<tag>` 这一截在两种形状里都在，且带本批 tag ⇒ 不会打到别人的服务。
FIX_MATCH="target/scratch/batch-p117/$TAG"

stop_by_fixture_port() { # stop_by_fixture_port <port>
  local port=$1 pids pid left
  # trap 可能在这一格之前就触发（挑端口那一步失败），空端口就是"这台子还没起过第二个服务"
  [ -n "$port" ] || return 0
  pids=$(RSC_FIX="$FIX_MATCH" RSC_PORT="$port" RSC_IMG="$RSC_IMG" powershell -NoProfile -Command '
    Get-CimInstance Win32_Process | Where-Object {
      $_.Name -like ("*" + $env:RSC_IMG) -and
      $_.CommandLine -like ("*" + $env:RSC_FIX + "*") -and $_.CommandLine -like ("*--port " + $env:RSC_PORT + "*")
    } | ForEach-Object { $_.ProcessId }' 2>/dev/null | tr -d '\r ')
  if [ -z "$pids" ]; then
    log "kill tag=$TAG port=$port：按 镜像名+夹具+端口 反查 0 个进程（已经自己退了？幂等）"
    return 0
  fi
  for pid in $pids; do
    taskkill //PID "$pid" //F >/dev/null 2>&1
    log "kill tag=$TAG port=$port pid=$pid 已发（三条判据都命中才动）"
  done
  sleep 0.5
  left=$(RSC_FIX="$DOC_WIN" RSC_PORT="$port" RSC_IMG="$RSC_IMG" powershell -NoProfile -Command '
    (Get-CimInstance Win32_Process | Where-Object {
      $_.Name -like ("*" + $env:RSC_IMG) -and
      $_.CommandLine -like ("*" + $env:RSC_FIX + "*") -and $_.CommandLine -like ("*--port " + $env:RSC_PORT + "*")
    } | Measure-Object).Count' 2>/dev/null | tr -d '\r ')
  log "核验 tag=$TAG port=$port 事后存活读数=${left:-未知}（必须 0）"
}
kill_own_server() { stop_by_fixture_port "$PORT"; stop_by_fixture_port "$PORT7"; }
trap 'kill_own_server' EXIT INT TERM

"$RSC" edit "$DOC_WIN/base.rscel" --port "$PORT" --workdir "$DOC_WIN" > "$OUT/server.log" 2>&1 &

ready=0
for _ in $(seq 1 80); do
  (exec 3<>"/dev/tcp/127.0.0.1/$PORT") 2>/dev/null && { ready=1; break; }
  sleep 0.1
done
[ $ready -eq 1 ] || { echo "服务没起来（端口 $PORT）"; exit 1; }

post() { # post <out-file> <form-body>
  local out=$1 body=$2
  curl -s -o "$out.body" -w '%{http_code}' --max-time 120 -X POST "$BASE/api/save" \
    --data-urlencode "source=$(cat "$DOC_DIR/base.rscel")" --data-urlencode "file=$body" > "$out.code"
  cat "$out.body" > "$out"
}

# ---- G2 横幅
BANNER=$(grep -a '可写范围' "$OUT/server.log" | head -1)

# ---- G1 越界拒绝
G1=""
post "$OUT/g1" "inside/inner.rscel"
G1=$(cat "$OUT/g1")
G1_CODE=$(cat "$OUT/g1.code")

# ---- G3 新建保存
G3=""
post "$OUT/g3" "brand_new.rscel"
G3=$(cat "$OUT/g3")
G3_CODE=$(cat "$OUT/g3.code")
FILE_FIELD=$(json_field "$OUT/g3" file)

# ---- G5 回传闭环（前端第二次按保存就是这个形状）
G5=""
G5_CODE=""
if [ -n "$FILE_FIELD" ]; then
  post "$OUT/g5" "$FILE_FIELD"
  G5=$(cat "$OUT/g5")
  G5_CODE=$(cat "$OUT/g5.code")
fi

# ---- G6 build 响应里的三串路径
G6=""
G6_CODE=""
if [ "$DO_BUILD" = 1 ]; then
  G6_CODE=$(curl -s -o "$OUT/g6.body" -w '%{http_code}' --max-time 180 -X POST "$BASE/api/build" \
    --data-urlencode "source=$(cat "$DOC_DIR/base.rscel")" --data 'mode=debug')
  G6=$(cat "$OUT/g6.body")
fi

kill_own_server

# ---- G7 「相对路径启动 + 页面再按一次保存」的真实形状
# 这一格答的不是文案，而是**回传闭环**：`editor.html` 把 `/api/save` 的 `file` 字段存进
# `state.file`，下一次保存就把它原样 POST 回去。命令行刻意取相对带目录那一份
# （本批在残留的 stress 服务命令行里实测到 `rscel edit target/stress/http-root/base.rscel`）。
REL_DOC="target/scratch/batch-p117/$TAG/doc/base.rscel"
PORT7=$(pick_port)
BASE7="http://127.0.0.1:$PORT7"
"$RSC" edit "$REL_DOC" --port "$PORT7" > "$OUT/server-rel.log" 2>&1 &
for _ in $(seq 1 80); do
  (exec 3<>"/dev/tcp/127.0.0.1/$PORT7") 2>/dev/null && break
  sleep 0.1
done
BANNER7=$(grep -a '可写范围' "$OUT/server-rel.log" | head -1)
G7A_CODE=$(curl -s -o "$OUT/g7a.body" -w '%{http_code}' --max-time 60 -X POST "$BASE7/api/save" \
  --data-urlencode "source=$(cat "$DOC_DIR/base.rscel")" --data 'file=')
G7A=$(cat "$OUT/g7a.body")
FILE7=$(json_field "$OUT/g7a.body" file)
G7B=""
G7B_CODE=""
if [ -n "$FILE7" ]; then
  G7B_CODE=$(curl -s -o "$OUT/g7b.body" -w '%{http_code}' --max-time 60 -X POST "$BASE7/api/save" \
    --data-urlencode "source=$(cat "$DOC_DIR/base.rscel")" --data-urlencode "file=$FILE7")
  G7B=$(cat "$OUT/g7b.body")
fi
kill_own_server

# ---- G4 启动错误（不起服务，直接退 3）
G4=$("$RSC" edit --workdir "$(cygpath -m "$OUT/does-not-exist")" --port "$(pick_port)" 2>&1 | head -3 | tr '\n' '|')
G4_CODE=${PIPESTATUS[0]}

# ------------------------------------------------------------------ 报表
# 判的是**解过 JSON 转义**的那一份 —— 用户在页面上与终端里看到的就是这一份。原始 body 里
# 每个 `\` 写成两个，拿原始 body 去数 `\\?\` 会数不到（本批第一版差点读出一个"没有前缀"的假读数）。
rows=()
add_row() { rows+=("$1|$2|$3|$4"); }
probe() { # probe <名字> <解码后的文本>
  add_row "$1" "$(count_verbatim "$2")" "$(mixed_sep "$2")" "$2"
}

E1=$(json_field "$OUT/g1" error)
E5=$(json_field "$OUT/g5" error)
M3=$(json_field "$OUT/g3" message)
F3=$(json_field "$OUT/g3" file)
M7=$(json_field "$OUT/g7a.body" message)
E7=$(json_field "$OUT/g7b.body" error)
RS6=$(json_field "$OUT/g6.body" rsPath)

echo "== 臂 tag=$TAG 二进制 sha1=$BIN_SHA 端口=$PORT（G7 用 $PORT7）=="
echo "读数列：verbatim（\\\\?\\ 出现次数）/ mixed（同一段里是否混着两种分隔符）/ 被判的那串字"
probe "G1 400 拒绝文案[$G1_CODE]" "$E1"
probe "G2 横幅可写范围" "$BANNER"
probe "G3 已保存到[$G3_CODE]" "$M3"
probe "G3 file 字段" "$F3"
probe "G5 回传 file 之后[$G5_CODE]" "$E5"
[ -n "$RS6" ] && probe "G6 build 的 rsPath[$G6_CODE]" "$RS6"
# G4 那句正文里本来就带 `/api/save` 这个端点名 ⇒ 混分隔符只判**回显的那串路径**，不判整行。
G4_PATH=""
if [[ $G4 == *\`*\`* ]]; then
  G4_PATH=${G4#*\`}
  G4_PATH=${G4_PATH%%\`*}
fi
probe "G4 --workdir 回显的写根[$G4_CODE]" "$G4_PATH"
probe "G7a 相对启动的回执[$G7A_CODE]" "$M7"
probe "G7a 相对启动的 file" "$FILE7"
probe "G7 横幅（相对启动）" "$BANNER7"
probe "G7b 页面再按一次保存[$G7B_CODE]" "$E7"
printf '%s\n' "${rows[@]}" | while IFS='|' read -r n v m c; do
  printf '%-34s verbatim=%s mixed=%s  %s\n' "$n" "$v" "$m" "$c"
done

{
  echo "---- 逐字读数（解过 JSON 转义的那一份）----"
  echo "G1[$G1_CODE] error   = $E1"
  echo "G2         banner    = $BANNER"
  echo "G3[$G3_CODE] message = $M3"
  echo "G3         file      = $F3"
  echo "G5[$G5_CODE] error   = $E5   (回传的 file = $FILE_FIELD)"
  echo "G6[$G6_CODE] rsPath  = $RS6"
  echo "G4[$G4_CODE] stderr  = $G4"
  echo "G7a[$G7A_CODE] message = $M7"
  echo "G7a        file      = $FILE7"
  echo "G7         banner    = $BANNER7"
  echo "G7b[$G7B_CODE] error   = $E7"
} > "$OUT/readings.txt"
echo "逐字读数已落 $OUT/readings.txt"
log "run tag=$TAG bin=$BIN_SHA port=$PORT g1=$G1_CODE g3=$G3_CODE g5=$G5_CODE g6=$G6_CODE g7a=$G7A_CODE g7b=$G7B_CODE"
