// 压力复现：1200+ 题的题库，测量 qv_open_last_vault / qv_vault_stats 的耗时。
// 用法：QV_STRESS_VAULT=/path/to/vault cargo test -p qv-ffi --test open_stress --release
use std::time::Instant;

#[test]
fn open_stress() {
    let vault = std::env::var("QV_STRESS_VAULT").expect("set QV_STRESS_VAULT");
    std::env::set_var("QV_VAULT_PATH", &vault);
    let _ = quizvault_core::vault::register_vault("压力测试库", std::path::Path::new(&vault));
    let t = Instant::now();
    let r = qv_ffi::qv_open_last_vault().expect("open_last");
    assert!(r.is_some(), "应能打开");
    println!("open_last_vault: {:?}", t.elapsed());

    let t = Instant::now();
    let stats = qv_ffi::qv_vault_stats().expect("stats");
    println!("vault_stats: {:?}  ({} bytes)", t.elapsed(), stats.len());

    let t = Instant::now();
    let inbox = qv_ffi::qv_inbox_list().expect("inbox");
    println!("inbox_list: {:?}  ({} bytes)", t.elapsed(), inbox.len());

    let t = Instant::now();
    let exams = qv_ffi::qv_exam_list().expect("exams");
    println!("exam_list: {:?}  ({} bytes)", t.elapsed(), exams.len());

    let t = Instant::now();
    let q = qv_ffi::qv_question("q00001".to_string()).expect("question");
    println!("question: {:?}  ({} bytes)", t.elapsed(), q.len());
}
