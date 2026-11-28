//! fan-in + `go with` 同名糖的生成侧端到端验收。
//!
//! `one` 与 `two` 两条边都汇入 `three`（`two` 只是静态入边，运行期不走）。
//! 中间 Cell 把四个槽位打包成 `A*1000 + B*100 + C*10 + D`：**只要有一条边的槽位
//! 错序**（同名糖被按位置解析、或被调方顺序变了），结果就不再是 1234。

use rscel_gen::generate;
use rscel_parser::parse_program;
use std::process::Command;

const SRC: &str = r#"
cell main;
receive();
let A = 1i64;
let B = 2i64;
let C = 3i64;
let D = 4i64;
// 裸同名糖：等价于 go with(A -> A, B -> B, C -> C, D -> D)
jump one go with(A, B, C, D);

cell one;
receive(A: i64, B: i64, C: i64, D: i64);
let packed = A * 1000 + B * 100 + C * 10 + D;
jump three go with(packed -> A, 0i64 -> B, 0i64 -> C, 0i64 -> D);

cell two;
receive(A: i64, B: i64, C: i64, D: i64);
jump three go with(A -> A, B -> B, C -> C, D -> D);

cell three;
receive(A: i64, B: i64, C: i64, D: i64);
out("packed=", A + B + C + D);
exit go with();
"#;

#[test]
fn fan_in_with_bare_name_sugar_compiles_and_runs() {
    let out = parse_program(SRC, 0);
    assert!(!out.has_errors(), "解析失败: {:#?}", out.diagnostics);
    let g = generate(&out.program);

    let dir = std::env::temp_dir().join("rscel-gen-fan-in");
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let rs = dir.join("fan_in.rs");
    let exe = dir.join("fan_in.exe");
    std::fs::write(&rs, &g.rust_source).expect("write generated .rs");

    let st = Command::new("rustc")
        .arg("--edition=2021")
        .arg("-O")
        .arg(&rs)
        .arg("-o")
        .arg(&exe)
        .status()
        .expect("rustc 可用");
    assert!(st.success(), "rustc 编译失败，生成物:\n{}", g.rust_source);

    let run = Command::new(&exe).output().expect("run");
    let so = String::from_utf8_lossy(&run.stdout);
    assert!(so.contains("1234"), "期望 packed=1234，实际 stdout: {so}");
}
