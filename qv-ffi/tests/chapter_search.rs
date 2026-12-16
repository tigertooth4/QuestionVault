// 复现：iPhone 版章节子目录（如 "第一章 不定积分/§1 不定积分的概念和运算"）点进去空白。
// 本测试在宿主机上验证：core 的章节前缀匹配对含「§ / 空格」的章节名是否正常返回题目。
// 用法：cargo test -p qv-ffi --test chapter_search --release
use std::fs;

fn tempdir() -> std::path::PathBuf {
    let p = std::env::temp_dir().join(format!("qv-chsearch-{}", std::process::id()));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

fn write_q(root: &std::path::Path, id: &str, chapter: &str, body: &str) {
    let qdir = root.join("questions").join(id);
    fs::create_dir_all(&qdir).unwrap();
    fs::write(
        qdir.join("question.md"),
        format!("---\nid: {id}\ntype: 计算题\nchapter: {chapter}\ndifficulty: 3\nsource: 教科书\n---\n\n{body}\n\n## 答案\n\n略。"),
    )
    .unwrap();
}

#[test]
fn chapter_prefix_search_with_special_chars() {
    let tmp = tempdir();
    let root = tmp.join("vault");
    let v = quizvault_core::vault::Vault::create(&root).unwrap();

    let sub1 = "第一章 不定积分/§1 不定积分的概念和运算";
    let sub2 = "第一章 不定积分/§2 换元积分法";
    for i in 1..=4 {
        write_q(&root, &format!("q1{i:02}"), sub1, &format!("求不定积分 {i}：$\\int x^{i}\\,dx$"));
    }
    for i in 1..=2 {
        write_q(&root, &format!("q2{i:02}"), sub2, &format!("换元积分 {i}"));
    }
    write_q(&root, "q300", "第一章 不定积分", "章首题");

    let stats = v.scan().expect("scan");
    assert_eq!(stats.question_count, 7, "应扫到 7 题");

    let db = v.open_index().expect("open_index");

    // 与 Swift 侧一致的 filter JSON（Swift SearchFilter 编码产物含全部键）
    let search = |chapter: &str| -> usize {
        let filter_json = format!(
            r#"{{"chapters":["{chapter}"],"qtype":null,"difficulty_min":null,"difficulty_max":null,"knowledge":[],"has_answer":null,"sort":"updated","sort_asc":false,"limit":300}}"#
        );
        // 走 FFI 层完整链路（含 serde 解析），与 iPhone 完全一致
        let out = qv_ffi::qv_search(String::new(), filter_json).expect("qv_search");
        let list: serde_json::Value = serde_json::from_str(&out).unwrap();
        list.as_array().unwrap().len()
    };

    // 直接走 core
    let filter = |chapters: Vec<String>| quizvault_core::model::SearchFilter {
        chapters,
        qtype: None,
        difficulty_min: None,
        difficulty_max: None,
        knowledge: Vec::new(),
        source_sel: Vec::new(),
        has_images: None,
        has_answer: None,
        sort: None,
        sort_asc: None,
        limit: Some(300),
    };

    let via_core_sub1 = db.search("", &filter(vec![sub1.to_string()])).unwrap();
    assert_eq!(via_core_sub1.len(), 4, "子目录 §1 应命中 4 题");
    let via_core_parent = db.search("", &filter(vec!["第一章 不定积分".to_string()])).unwrap();
    assert_eq!(via_core_parent.len(), 7, "父章节应前缀命中全部 7 题");

    // 走 FFI（每个进程只能持一个 vault，放最后）：模拟 iPhone 打开流程
    std::env::set_var("QV_VAULT_PATH", &root);
    let _ = quizvault_core::vault::register_vault("t", std::path::Path::new(&root));
    assert!(qv_ffi::qv_open_last_vault().expect("open_last").is_some());
    assert_eq!(search(sub1), 4, "FFI 子目录 §1 应命中 4 题");
    assert_eq!(search("第一章 不定积分"), 7, "FFI 父章节应命中 7 题");
    println!("OK: 章节前缀匹配（含 § / 空格）正常");
}
