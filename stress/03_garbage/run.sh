#!/usr/bin/env bash
# 第 3 类：垃圾代码——用这门语言故意写坏（docs/05 压测批第 2 步第 3 项）。
# 验收口径要说清楚：**不是"不崩"，是"必须按预期报错"**。
# 每条垃圾样本要么给出点名式诊断（E/W 码 + 位置），要么明确拒绝；
# 静默通过、退 0、或只丢一个 RSC-E900 反映射兜底不说根因，都算缺陷。
set -u
source "$(cd "$(dirname "$0")/.." && pwd)/lib.sh"

CAT_DIR="$(cd "$(dirname "$0")" && pwd)"
IDENT_LEN="${RSC_STRESS_IDENT_LEN:-200000}"    # 超长标识符的字符数
NEST_DEPTH="${RSC_STRESS_NEST:-5000}"          # 嵌套括号层数（递归下降前端的经典打崩点）

# ①点名式拒绝矩阵：每行一条，期望值来自规范文本而不是当前实现（见 matrix.tsv 头几行）。
gb_matrix() {
  local file we wc note
  while IFS=$'\t' read -r file we wc note; do
    [[ -z "$file" || "$file" == \#* ]] && continue
    if [[ "$MODE" == "dry" ]]; then
      say "  PLAN  03 垃圾代码｜$file ⇒ 退 $we + 点名 RSC-$wc（$note）"
      continue
    fi
    expect_check "matrix $file（$note）" "$CAT_DIR/$file" "$we" "$wc"
    expect_no_panic "matrix $file 不崩" "$CAT_DIR/$file"
  done < "$CAT_DIR/matrix.tsv"
}

# ②超长标识符：20 万字符一个 token。这一格判的是活性，不是性能。
gb_overlong_ident() {
  local f="$WORK/overlong.rscel"
  awk -v n="$IDENT_LEN" 'BEGIN{
    id=""; while (length(id) < n) id = id "abcdefghij";
    id = substr(id, 1, n);
    print "entry main;";
    print "";
    print "cell main;";
    print "receive();";
    print "let " id " = 1;";
    print "out(" id ");";
    print "exit go with();";
  }' > "$f"
  expect_bounded "超长标识符（${IDENT_LEN} 字符 token）" "$f"
  expect_no_panic "超长标识符不崩前端" "$f"
}

# ③超深嵌套：把 Rust 透传表达式套 N 层括号，打的是 parser 的递归下降深度。
gb_nested() {
  local f="$WORK/nested.rscel"
  awk -v n="$NEST_DEPTH" 'BEGIN{
    p=""; for (i = 0; i < n; i++) p = p "(";
    q=""; for (i = 0; i < n; i++) q = q ")";
    print "entry main;";
    print "";
    print "cell main;";
    print "receive();";
    print "let v: i64 = " p "1" q ";";
    print "out(v);";
    print "exit go with();";
  }' > "$f"
  expect_bounded "嵌套 ${NEST_DEPTH} 层括号的透传表达式" "$f"
  expect_no_panic "嵌套 ${NEST_DEPTH} 层不崩前端" "$f"
}

# ④非 UTF-8 字节流：编码错误必须在契约期点名，不许当成标识符读进去。
gb_nonutf8() {
  local f="$WORK/nonutf8.rscel"
  { printf 'entry main;\n\ncell main;\nreceive();\nlet v: i64 = 1;\n'; printf '\xff\xfe\xc3'; printf '\nout(v);\nexit go with();\n'; } > "$f"
  expect_reject "非 UTF-8 字节（0xFF 0xFE 0xC3 断尾）" "$f"
  expect_no_panic "非 UTF-8 不崩前端" "$f"
}

# ⑤空 body 与只有注释的文件：这两个形状在改前是"0 cells, check OK"。
gb_empty_body() {
  local f="$CAT_DIR/g_empty.rscel"
  expect_reject "空文件（只有一个注释）" "$f"
  local f2="$WORK/only-comment.rscel"
  printf '// 只有一个注释，一个 token 都没有\n' > "$f2"
  expect_reject "只有注释的文件" "$f2"
}

want gb_matrix        "03 垃圾代码｜matrix.tsv 的点名式拒绝矩阵（逐行）"
want gb_overlong_ident "03 垃圾代码｜超长标识符（${IDENT_LEN} 字符）不挂死、不崩"
want gb_nested        "03 垃圾代码｜透传表达式嵌套 ${NEST_DEPTH} 层括号不挂死、不崩"
want gb_nonutf8       "03 垃圾代码｜非 UTF-8 字节流必须点名拒绝"
want gb_empty_body    "03 垃圾代码｜空 body / 只有注释的文件"
