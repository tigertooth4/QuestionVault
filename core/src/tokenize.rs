//! FTS5 中文检索的分词预处理。
//!
//! SQLite FTS5 自带的 unicode61 tokenizer 对中文按"整段连续汉字"建一个词，
//! 导致单字/词组检索全部失效。这里的策略：
//! - CJK 字符：单字 + 相邻双字（bigram）都入索引，召回优先；
//! - 拉丁字母/数字：按词切分并小写化；
//! 查询端用同一函数分词后以 AND 连接，保证一致性。

fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x4E00..=0x9FFF      // CJK 统一表意文字
        | 0x3400..=0x4DBF    // 扩展 A
        | 0xF900..=0xFAFF    // 兼容表意文字
        | 0x3040..=0x30FF    // 日文平/片假名
        | 0xAC00..=0xD7AF) // 韩文音节
}

fn flush_latin(latin: &mut String, out: &mut Vec<String>) {
    if !latin.is_empty() {
        out.push(std::mem::take(latin));
    }
}

fn flush_cjk(cjk: &mut Vec<char>, out: &mut Vec<String>) {
    if cjk.is_empty() {
        return;
    }
    if cjk.len() == 1 {
        out.push(cjk[0].to_string());
    } else {
        for w in cjk.windows(2) {
            out.push(w.iter().collect());
        }
    }
    cjk.clear();
}

/// 将任意文本转换为索引串（空格分隔的 token）。
pub fn index_text(s: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut latin = String::new();
    let mut cjk: Vec<char> = Vec::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            flush_cjk(&mut cjk, &mut out);
            latin.push(c.to_ascii_lowercase());
        } else if is_cjk(c) {
            flush_latin(&mut latin, &mut out);
            cjk.push(c);
        } else {
            flush_latin(&mut latin, &mut out);
            flush_cjk(&mut cjk, &mut out);
        }
    }
    flush_latin(&mut latin, &mut out);
    flush_cjk(&mut cjk, &mut out);
    out.into_iter()
        .map(|t| t.replace('"', ""))
        .collect::<Vec<_>>()
        .join(" ")
}

/// 将用户查询转换为 FTS5 MATCH 表达式（token 加引号、AND 连接）。
pub fn match_query(s: &str) -> String {
    index_text(s)
        .split(' ')
        .filter(|t| !t.is_empty())
        .map(|t| format!("\"{t}\""))
        .collect::<Vec<_>>()
        .join(" AND ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cjk_bigrams() {
        let idx = index_text("中值定理");
        assert!(idx.contains("中"));
        assert!(idx.contains("中值"));
        assert!(idx.contains("值定"));
        assert!(idx.contains("定理"));
    }

    #[test]
    fn latin_words() {
        let idx = index_text("Solve f(x)=0 in R");
        assert!(idx.contains("solve"));
        assert!(idx.contains("f"));
        assert!(idx.contains("x"));
    }

    #[test]
    fn mixed() {
        let idx = index_text("证明 Rolle 定理");
        assert!(idx.contains("rolle"));
        assert!(idx.contains("定理"));
        let q = match_query("证明 Rolle");
        assert!(q.contains("\"rolle\""));
        assert!(q.contains(" AND "));
    }
}
