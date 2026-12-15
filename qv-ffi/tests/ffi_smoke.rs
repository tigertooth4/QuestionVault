//! qv-ffi 主机端冒烟测试：在临时目录造一个最小题库，走一遍
//! 打开 → 统计 → 搜索 → 详情 → 设置读写 → 事件出口注册 的全链路。
//! iOS 上的真实路径与之相同（差别仅在默认题库目录来自容器 Documents）。

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use qv_ffi::*;

struct TestSink(Arc<Mutex<Vec<String>>>);

impl QvEventSink for TestSink {
    fn on_event(&self, event_json: String) {
        self.0.lock().unwrap().push(event_json);
    }
}

fn sample_question(root: &std::path::Path) {
    let dir = root.join("questions").join("第一章");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("q_test001").join("..").join("placeholder.md"),
        "",
    )
    .ok();
    let qdir = dir.join("q_test001");
    std::fs::create_dir_all(&qdir).unwrap();
    std::fs::write(
        qdir.join("question.md"),
        r#"---
id: test001
type: 计算
chapter: 第一章
knowledge: ["极限"]
---

求 $\lim_{x \to 0} \frac{\sin x}{x}$。

## 答案

1。
"#,
    )
    .unwrap();
}

#[test]
fn ffi_full_flow() {
    let root = std::env::temp_dir().join(format!(
        "qv-ffi-test-{}-{}",
        std::process::id(),
        chrono_free_nonce()
    ));
    std::fs::remove_dir_all(&root).ok();
    std::fs::create_dir_all(&root).unwrap();
    sample_question(&root);
    std::env::set_var("QV_VAULT_PATH", &root);
    // 清掉历次运行残留在注册表里的临时题库（上次失败中断会留下条目）
    if let Ok(vs) = quizvault_core::vault::list_vaults() {
        for v in vs {
            if v.path.contains("qv-ffi-test-") {
                let _ = quizvault_core::vault::unregister_vault(&v.path);
            }
        }
    }

    // 1. 打开（注册表为空 → 走默认题库分支自动打开）
    let opened = qv_open_last_vault().expect("open_last").expect("some vault");
    let parsed: serde_json::Value = serde_json::from_str(&opened).unwrap();
    assert_eq!(parsed["path"].as_str().unwrap(), root.to_string_lossy().as_ref());
    assert_eq!(parsed["stats"]["question_count"], 1i64);
    let chapters = parsed["stats"]["chapters"].as_array().unwrap();
    assert!(chapters.iter().any(|c| c["chapter"] == "第一章"));

    // 2. 搜索：空 query + 空筛选 = 全部
    let filter = r#"{"limit":50}"#.to_string();
    let results = qv_search(String::new(), filter).expect("search");
    let list: serde_json::Value = serde_json::from_str(&results).unwrap();
    assert_eq!(list.as_array().unwrap().len(), 1);
    let qid = list[0]["id"].as_str().unwrap().to_string();

    // 3. 全文检索（CJK bigram FTS，索引只覆盖正文——与桌面端一致）
    let hits = qv_search("sin".to_string(), r#"{"limit":50}"#.to_string()).expect("fts");
    let hits: serde_json::Value = serde_json::from_str(&hits).unwrap();
    assert_eq!(hits.as_array().unwrap().len(), 1);

    // 4. 详情
    let detail = qv_question(qid).expect("question");
    let detail: serde_json::Value = serde_json::from_str(&detail).unwrap();
    assert!(detail["doc"]["body"].as_str().unwrap().contains("\\lim"));

    // 5. 知识点标签
    let tags = qv_knowledge_tags().expect("tags");
    let tags: serde_json::Value = serde_json::from_str(&tags).unwrap();
    assert!(tags.as_array().unwrap().iter().any(|t| t["tag"] == "极限"));

    // 6. 设置读写回环（含 WebDAV 配置段）
    let s = qv_settings().expect("settings");
    let mut cfg: serde_json::Value = serde_json::from_str(&s).unwrap();
    cfg["webdav"] = serde_json::json!({
        "server_url": "https://dav.example.com/dav",
        "username": "u",
        "password": "p",
        "remote_dir": "/QV"
    });
    let saved = qv_save_settings(cfg.to_string()).expect("save settings");
    let saved: serde_json::Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(saved["webdav"]["server_url"], "https://dav.example.com/dav");

    // 7. 未配置完整时的中文报错（把用户名清空）
    let mut bad = saved.clone();
    bad["webdav"]["username"] = serde_json::json!("");
    qv_save_settings(bad.to_string()).unwrap();
    let e = qv_sync_status().unwrap_err();
    match e {
        QvError::Message { msg } => assert!(msg.contains("用户名"), "unexpected: {msg}"),
    }

    // 8. 事件出口注册（同步事件分发通路；真实同步需网络，这里只验证注册不崩）
    let log = Arc::new(Mutex::new(Vec::new()));
    qv_set_event_sink(Box::new(TestSink(log.clone())));
    qv_sync_cancel(); // 无同步在跑，应为无操作不崩
    assert!(!qv_sync_running());

    // 9. 统计口径
    let stats = qv_vault_stats().expect("stats");
    let stats: serde_json::Value = serde_json::from_str(&stats).unwrap();
    assert_eq!(stats["question_count"], 1);

    // 10. 组卷：抽题（固定种子可复现）→ 换一题 → 建卷/列表/删卷
    let draw_req = serde_json::json!({
        "chapters": [], "qtype": null, "difficulty": null, "knowledge": null,
        "count": 1, "exclude_ids": [], "exclude_used": false, "seed": 42
    });
    let drawn = qv_draw_scope(draw_req.to_string()).expect("draw");
    let drawn: serde_json::Value = serde_json::from_str(&drawn).unwrap();
    assert_eq!(drawn["questions"].as_array().unwrap().len(), 1);
    assert_eq!(drawn["seed"], 42);
    let drawn_id = drawn["questions"][0]["summary"]["id"].as_str().unwrap().to_string();

    let redraw_req = serde_json::json!({
        "chapters": [], "qtype": null, "difficulty": null, "knowledge": null,
        "count": 1, "exclude_ids": [drawn_id], "exclude_used": false, "seed": 43
    });
    // 池子里只剩 1 道题且被排除 → 换题应返回 null
    let none = qv_redraw_one(redraw_req.to_string()).expect("redraw");
    assert!(none.is_none(), "expected None when pool exhausted, got {none:?}");

    let exam = qv_exam_create("测试卷".into(), serde_json::json!([drawn_id]).to_string())
        .expect("exam create");
    let exam: serde_json::Value = serde_json::from_str(&exam).unwrap();
    let exam_id = exam["id"].as_str().unwrap().to_string();
    let exams = qv_exam_list().expect("exam list");
    let exams: serde_json::Value = serde_json::from_str(&exams).unwrap();
    assert!(exams.as_array().unwrap().iter().any(|e| e["id"] == exam_id));
    qv_exam_delete(exam_id.clone()).expect("exam delete");
    let exams = qv_exam_list().expect("exam list 2");
    let exams: serde_json::Value = serde_json::from_str(&exams).unwrap();
    assert!(!exams.as_array().unwrap().iter().any(|e| e["id"] == exam_id));

    // 11. 待入库队列（无导入时为空；读取不崩）
    let inbox = qv_inbox_list().expect("inbox");
    let inbox: serde_json::Value = serde_json::from_str(&inbox).unwrap();
    assert_eq!(inbox.as_array().unwrap().len(), 0);
    assert!(!qv_import_running());

    // 12. 助手未配置大模型时的中文报错（恢复 webdav 前先清 llm）
    let e = qv_assistant_send("你好".into(), "[]".into()).unwrap_err();
    match e {
        QvError::Message { msg } => assert!(msg.contains("大模型"), "unexpected: {msg}"),
    }
    assert!(!qv_assistant_running());
    qv_assistant_stop(); // 无回复在跑，应为无操作不崩
    qv_assistant_clear_session();

    // 13. 同步方向参数校验
    let e = qv_sync_start(false, "sideways".into()).unwrap_err();
    match e {
        QvError::Message { msg } => assert!(msg.contains("同步方向"), "unexpected: {msg}"),
    }
    let e = qv_sync_preview("merge".into()).unwrap_err();
    match e {
        QvError::Message { msg } => assert!(msg.contains("镜像"), "unexpected: {msg}"),
    }
    assert!(!qv_sync_running());

    let opened_path = parsed["path"].as_str().unwrap().to_string();
    let _ = quizvault_core::vault::unregister_vault(&opened_path);
    std::fs::remove_dir_all(&root).ok();
    let _ = PathBuf::from(&root); // keep root used
}

fn chrono_free_nonce() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos()
}
