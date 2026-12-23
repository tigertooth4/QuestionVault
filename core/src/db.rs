//! 派生索引数据库：FTS5 全文检索 + frontmatter 字段过滤 + 向量相似度。
//! 整个数据库可从 questions/ 目录全量重建，不参与同步。

use crate::model::*;
use crate::pipeline::truncate_math_safe;
use crate::tokenize;
use anyhow::Result;
use rusqlite::{
    params, params_from_iter, types::Value, Connection, OptionalExtension, Row, Transaction,
    TransactionBehavior,
};
use std::path::Path;

pub struct IndexDb {
    conn: Connection,
}

impl IndexDb {
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "busy_timeout", 5000)?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        let db = Self { conn };
        db.migrate()?;
        Ok(db)
    }

    fn migrate(&self) -> Result<()> {
        self.conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS questions(
                id TEXT PRIMARY KEY,
                relpath TEXT NOT NULL UNIQUE,
                chapter TEXT, qtype TEXT, difficulty INTEGER, score REAL, source TEXT,
                has_images INTEGER NOT NULL DEFAULT 0,
                has_tikz INTEGER NOT NULL DEFAULT 0,
                answer_ai INTEGER NOT NULL DEFAULT 0,
                knowledge TEXT NOT NULL DEFAULT '[]',
                keywords TEXT NOT NULL DEFAULT '[]',
                created TEXT, updated TEXT,
                content TEXT NOT NULL,
                file_mtime INTEGER NOT NULL DEFAULT 0,
                file_size INTEGER NOT NULL DEFAULT 0
            );
            CREATE VIRTUAL TABLE IF NOT EXISTS questions_fts USING fts5(id UNINDEXED, text);
            CREATE TABLE IF NOT EXISTS embeddings(
                question_id TEXT PRIMARY KEY REFERENCES questions(id) ON DELETE CASCADE,
                vector BLOB NOT NULL,
                model TEXT
            );
            CREATE TABLE IF NOT EXISTS exams(
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                spec TEXT NOT NULL,
                created TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS chapter_meta(
                name TEXT PRIMARY KEY,
                created TEXT NOT NULL DEFAULT (datetime('now','localtime'))
            );
            CREATE TABLE IF NOT EXISTS index_revision(
                id INTEGER PRIMARY KEY CHECK(id = 1), revision INTEGER NOT NULL
            );
            INSERT OR IGNORE INTO index_revision(id, revision) VALUES(1, 0);
            CREATE TRIGGER IF NOT EXISTS questions_revision_insert AFTER INSERT ON questions BEGIN
                UPDATE index_revision SET revision = revision + 1 WHERE id = 1;
            END;
            CREATE TRIGGER IF NOT EXISTS questions_revision_delete AFTER DELETE ON questions BEGIN
                UPDATE index_revision SET revision = revision + 1 WHERE id = 1;
            END;
            CREATE TRIGGER IF NOT EXISTS questions_revision_update
            AFTER UPDATE OF id, relpath, content ON questions BEGIN
                UPDATE index_revision SET revision = revision + 1 WHERE id = 1;
            END;
            CREATE TRIGGER IF NOT EXISTS embeddings_revision_insert AFTER INSERT ON embeddings BEGIN
                UPDATE index_revision SET revision = revision + 1 WHERE id = 1;
            END;
            CREATE TRIGGER IF NOT EXISTS embeddings_revision_delete AFTER DELETE ON embeddings BEGIN
                UPDATE index_revision SET revision = revision + 1 WHERE id = 1;
            END;
            CREATE TRIGGER IF NOT EXISTS embeddings_revision_update AFTER UPDATE ON embeddings BEGIN
                UPDATE index_revision SET revision = revision + 1 WHERE id = 1;
            END;
            ",
        )?;
        // 增量列（v0.15.0 source_detail）：老库补列
        let cols: Vec<String> = self
            .conn
            .prepare("PRAGMA table_info(questions)")?
            .query_map([], |r| r.get(1))?
            .collect::<std::result::Result<_, _>>()?;
        if !cols.iter().any(|c| c == "source_detail") {
            self.conn
                .execute("ALTER TABLE questions ADD COLUMN source_detail TEXT", [])?;
        }
        // 增量列（v0.26.6 embeddings.sig）：LCS 通道的字符骨架签名；
        // 增量列（v0.41.0 embeddings.etext）：embedding 实际输入（规范化 LaTeX）。
        // 老库两列都留空，重算索引时回填。
        {
            let cols: Vec<String> = self
                .conn
                .prepare("PRAGMA table_info(embeddings)")?
                .query_map([], |r| r.get(1))?
                .collect::<std::result::Result<_, _>>()?;
            if !cols.iter().any(|c| c == "sig") {
                self.conn
                    .execute("ALTER TABLE embeddings ADD COLUMN sig TEXT", [])?;
            }
            if !cols.iter().any(|c| c == "etext") {
                self.conn
                    .execute("ALTER TABLE embeddings ADD COLUMN etext TEXT", [])?;
            }
            for (name, sql) in [
                ("content_hash", "TEXT"),
                ("clean_version", "INTEGER"),
                ("config_key", "TEXT"),
                ("dimensions", "INTEGER"),
            ] {
                if !cols.iter().any(|c| c == name) {
                    self.conn.execute(
                        &format!("ALTER TABLE embeddings ADD COLUMN {name} {sql}"),
                        [],
                    )?;
                }
            }
        }
        // 嵌入格式 v3（v0.41.0）：embedding 输入从"字符签名"改为"规范化 LaTeX"，
        // v0.27.3 的本地 sig 重算（user_version 2）随之作废。旧向量与新查询向量
        // 不在同一分布，直接比较会失真 → 全量清除，打开题库后点一次
        // 「重新计算相似索引」按新规则重算（embed_reset_cmd 流程，按题量耗 embedding 调用）。
        let sig_ver: i32 = self
            .conn
            .pragma_query_value(None, "user_version", |r| r.get(0))?;
        if sig_ver < 4 {
            self.conn.execute("DELETE FROM embeddings", [])?;
            self.conn.pragma_update(None, "user_version", 4)?;
        }
        // 增量列（v0.24.3 answer_len）：答案小节字符数（0=无答案），老库按内容回填
        if !cols.iter().any(|c| c == "answer_len") {
            self.conn.execute(
                "ALTER TABLE questions ADD COLUMN answer_len INTEGER NOT NULL DEFAULT 0",
                [],
            )?;
            self.conn.execute(
                "UPDATE questions SET answer_len = CASE
                     WHEN content LIKE '%## 答案%' OR content LIKE '%## 参考答案%' OR content LIKE '%# 答案%'
                     THEN 1 ELSE 0 END",
                [],
            )?;
        }
        // 增量列（v0.44.9 file_mtime/file_size）：增量扫描的跳过判据，老库 0 = 首次全量重建
        if !cols.iter().any(|c| c == "file_mtime") {
            self.conn.execute(
                "ALTER TABLE questions ADD COLUMN file_mtime INTEGER NOT NULL DEFAULT 0",
                [],
            )?;
            self.conn.execute(
                "ALTER TABLE questions ADD COLUMN file_size INTEGER NOT NULL DEFAULT 0",
                [],
            )?;
        }
        Ok(())
    }

    pub(crate) fn clone_connection(&self) -> Result<Self> {
        let path: String = self
            .conn
            .query_row("PRAGMA database_list", [], |r| r.get(2))?;
        Self::open(Path::new(&path))
    }

    // ---------- 题目写入 ----------

    /// 常规写入（不携带文件元数据：file_mtime/size 记 0，下次 scan 会重扫该题一次后收敛）。
    /// 刚写完文件、知道元数据的调用方请用 `upsert_question_meta` 避免这次重扫。
    pub fn upsert_question(&self, relpath: &str, doc: &QuestionDoc) -> Result<()> {
        Self::upsert_on(&self.conn, relpath, doc, 0, 0)
    }

    /// 携带文件元数据的写入（file_mtime/file_size 是增量扫描的跳过判据）。
    pub fn upsert_question_meta(
        &self,
        relpath: &str,
        doc: &QuestionDoc,
        file_mtime: i64,
        file_size: i64,
    ) -> Result<()> {
        Self::upsert_on(&self.conn, relpath, doc, file_mtime, file_size)
    }

    /// 底层写入：任意 Connection（单条或事务共用）。file_mtime/file_size 为
    /// 增量扫描（scan 跳过未改动文件）的判据，调用方取 fs metadata。
    fn upsert_on(
        conn: &Connection,
        relpath: &str,
        doc: &QuestionDoc,
        file_mtime: i64,
        file_size: i64,
    ) -> Result<()> {
        let m = &doc.meta;
        let knowledge = serde_json::to_string(&m.knowledge)?;
        let keywords = serde_json::to_string(&m.keywords)?;
        conn.execute(
            "INSERT INTO questions(id,relpath,chapter,qtype,difficulty,score,source,source_detail,
                    has_images,has_tikz,answer_ai,answer_len,knowledge,keywords,created,updated,content,
                    file_mtime,file_size)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19)
             ON CONFLICT(id) DO UPDATE SET
                relpath=?2, chapter=?3, qtype=?4, difficulty=?5, score=?6, source=?7,
                source_detail=?8,
                has_images=?9, has_tikz=?10, answer_ai=?11, answer_len=?12, knowledge=?13, keywords=?14,
                created=?15, updated=?16, content=?17, file_mtime=?18, file_size=?19",
            params![
                m.id, relpath, m.chapter, m.qtype, m.difficulty, m.score, m.source,
                m.source_detail,
                m.has_images as i32, m.has_tikz as i32, m.answer_ai_generated as i32,
                crate::export::split_answer(&doc.body).1.trim().len() as i64,
                knowledge, keywords, m.created, m.updated, doc.body, file_mtime, file_size
            ],
        )?;
        conn.execute("DELETE FROM questions_fts WHERE id = ?1", params![m.id])?;
        conn.execute(
            "INSERT INTO questions_fts(id, text) VALUES(?1, ?2)",
            params![m.id, tokenize::index_text(&doc.body)],
        )?;
        let hash = embedding_content_hash(&doc.body);
        conn.execute(
            "DELETE FROM embeddings WHERE question_id = ?1
             AND (content_hash IS NULL OR content_hash != ?2)",
            params![m.id, hash],
        )?;
        Ok(())
    }

    /// 扫描落库（v0.44.9）：全部 upsert + 删除缺失文件单事务提交。
    /// 此前 scan 逐题逐语句 autocommit，1900 题 ≈ 上万次 fsync，是大库打开慢的元凶。
    /// 返回 (新增或更新数, 删除数)。
    pub fn sync_scan(
        &mut self,
        upserts: &[(String, QuestionDoc, i64, i64)],
        keep: &[String],
    ) -> Result<(u32, u32)> {
        let tx = self.conn.transaction()?;
        let mut upserted = 0u32;
        for (rp, doc, mt, sz) in upserts {
            Self::upsert_on(&tx, rp, doc, *mt, *sz)?;
            upserted += 1;
        }
        let mut stmt = tx.prepare("SELECT relpath FROM questions")?;
        let existing: Vec<String> = stmt
            .query_map([], |r| r.get(0))?
            .collect::<std::result::Result<_, _>>()?;
        drop(stmt);
        let keep: std::collections::HashSet<&str> = keep.iter().map(|s| s.as_str()).collect();
        let mut removed = 0u32;
        for rp in existing {
            if !keep.contains(rp.as_str()) {
                Self::remove_by_relpath_on(&tx, &rp)?;
                removed += 1;
            }
        }
        tx.commit()?;
        Ok((upserted, removed))
    }

    /// relpath → (file_mtime, file_size) 全量预载：增量扫描的跳过判据。
    pub fn file_meta_map(&self) -> Result<std::collections::BTreeMap<String, (i64, i64)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT relpath, file_mtime, file_size FROM questions")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?;
        let mut map = std::collections::BTreeMap::new();
        for r in rows {
            let (rp, mt, sz) = r?;
            map.insert(rp, (mt, sz));
        }
        Ok(map)
    }

    pub fn remove_by_relpath(&self, relpath: &str) -> Result<()> {
        Self::remove_by_relpath_on(&self.conn, relpath)
    }

    fn remove_by_relpath_on(conn: &Connection, relpath: &str) -> Result<()> {
        conn.execute(
            "DELETE FROM questions_fts WHERE id = (SELECT id FROM questions WHERE relpath = ?1)",
            params![relpath],
        )?;
        conn.execute("DELETE FROM questions WHERE relpath = ?1", params![relpath])?;
        Ok(())
    }

    /// 删除不在 keep 集合中的题目（文件已消失）。
    pub fn delete_missing(&self, keep: &[String]) -> Result<u32> {
        let mut stmt = self.conn.prepare("SELECT relpath FROM questions")?;
        let existing: Vec<String> = stmt
            .query_map([], |r| r.get(0))?
            .collect::<std::result::Result<_, _>>()?;
        let keep: std::collections::HashSet<&str> = keep.iter().map(|s| s.as_str()).collect();
        let mut removed = 0u32;
        for rp in existing {
            if !keep.contains(rp.as_str()) {
                self.remove_by_relpath(&rp)?;
                removed += 1;
            }
        }
        Ok(removed)
    }

    // ---------- 查询 ----------

    fn row_to_summary(row: &Row) -> rusqlite::Result<QuestionSummary> {
        let content: String = row.get(6)?;
        let snippet: String = content.chars().take(160).collect();
        // 列表渲染用：截到答案标记之前、最多 400 字符（前端每行都要跑 KaTeX，
        // 传整篇正文会让大题库列表严重卡顿）。
        // 硬截断可能切在公式中间：无论 $…$、$$…$$ 还是 \(…\)、\[…\]，没闭合
        // 的定界符都会让整段公式在卡片里退回原始文本（详情页读全文不受影响，
        // 只有列表露馅）。用共享的 math-safe 截断把未闭合公式连同起点一并丢掉。
        let head = content.split("\n## 答案").next().unwrap_or(&content);
        let list_body = truncate_math_safe(head, 400);
        let knowledge_raw: String = row.get(8)?;
        Ok(QuestionSummary {
            id: row.get(0)?,
            relpath: row.get(1)?,
            qtype: row.get(2)?,
            chapter: row.get(3)?,
            difficulty: row.get(4)?,
            score: row.get(5)?,
            source: row.get(7)?,
            source_detail: row.get(9)?,
            snippet: snippet.chars().filter(|c| *c != '\n').collect(),
            body: list_body,
            knowledge: serde_json::from_str(&knowledge_raw).unwrap_or_default(),
        })
    }

    /// search / search_count 共用的 WHERE 子句与参数（全文检索 + 全部过滤条件；不含 ORDER BY / LIMIT）。
    fn build_search_where(query: &str, f: &SearchFilter) -> (Vec<String>, Vec<Value>) {
        let has_q = !query.trim().is_empty();
        let mut clauses: Vec<String> = Vec::new();
        let mut args: Vec<Value> = Vec::new();
        if has_q {
            // v0.39.0 全文检索命中 FTS 正文索引；若查询串本身是十六进制（题号形态，
            // ≥4 位），追加题号前缀匹配——复制题号（哪怕只复制前 8 位）也能定位题目。
            let lower = query.trim().to_ascii_lowercase();
            let is_id_like =
                (4..=32).contains(&lower.len()) && lower.chars().all(|c| c.is_ascii_hexdigit());
            let fts = "q.id IN (SELECT id FROM questions_fts WHERE questions_fts MATCH ?)";
            if is_id_like {
                clauses.push(format!("({fts} OR q.id LIKE ?)"));
                args.push(Value::Text(tokenize::match_query(query)));
                args.push(Value::Text(format!("{lower}%")));
            } else {
                clauses.push(fts.into());
                args.push(Value::Text(tokenize::match_query(query)));
            }
        }
        if !f.chapters.is_empty() {
            // 每个选中章节命中自身 + 其全部下级（"一级/二级" 前缀匹配）
            let mut or: Vec<String> = Vec::new();
            for c in &f.chapters {
                or.push("(q.chapter = ? OR q.chapter LIKE ?)".into());
                args.push(Value::Text(c.clone()));
                args.push(Value::Text(format!("{c}/%")));
            }
            clauses.push(format!("({})", or.join(" OR ")));
        }
        if let Some(t) = &f.qtype {
            clauses.push("q.qtype = ?".into());
            args.push(Value::Text(t.clone()));
        }
        if let Some(lo) = f.difficulty_min {
            clauses.push("q.difficulty >= ?".into());
            args.push(Value::from(lo));
        }
        if let Some(ha) = f.has_answer {
            clauses.push(
                if ha {
                    "q.answer_len > 0"
                } else {
                    "q.answer_len = 0"
                }
                .into(),
            );
        }
        if let Some(hi) = f.difficulty_max {
            clauses.push("q.difficulty <= ?".into());
            args.push(Value::from(hi));
        }
        if !f.knowledge.is_empty() {
            // 多选：命中任一选中标签（knowledge 是 JSON 数组文本，按 "标签" 子串匹配）
            let mut or: Vec<String> = Vec::new();
            for k in &f.knowledge {
                or.push("q.knowledge LIKE ?".into());
                args.push(Value::Text(format!("%\"{k}%")));
            }
            clauses.push(format!("({})", or.join(" OR ")));
        }
        // v0.40.6 来源多选（并集）：每项「大类 + 可选细分」；
        // 大类 "" 哨兵 = 「未填来源」（IS NULL）；细分 "" 哨兵 = 「未细分」（NULL 或空串都算）
        if !f.source_sel.is_empty() {
            let mut or: Vec<String> = Vec::new();
            for sel in &f.source_sel {
                let src = if sel.source.is_empty() {
                    "q.source IS NULL".to_string()
                } else {
                    args.push(Value::Text(sel.source.clone()));
                    "q.source = ?".to_string()
                };
                match &sel.detail {
                    None => or.push(src),
                    Some(d) => {
                        let det = if d.is_empty() {
                            "(q.source_detail IS NULL OR q.source_detail = '')".to_string()
                        } else {
                            args.push(Value::Text(d.clone()));
                            "q.source_detail = ?".to_string()
                        };
                        or.push(format!("({src} AND {det})"));
                    }
                }
            }
            clauses.push(format!("({})", or.join(" OR ")));
        }
        // v0.40.6 有图/无图筛选（frontmatter has_images 入索引列）
        if let Some(hi) = f.has_images {
            clauses.push(
                if hi {
                    "q.has_images = 1"
                } else {
                    "q.has_images = 0"
                }
                .into(),
            );
        }
        (clauses, args)
    }

    pub fn search(&self, query: &str, f: &SearchFilter) -> Result<Vec<QuestionSummary>> {
        let mut sql = String::from(
            "SELECT q.id, q.relpath, q.qtype, q.chapter, q.difficulty, q.score, q.content, q.source, q.knowledge, q.source_detail
             FROM questions q",
        );
        let (clauses, mut args) = Self::build_search_where(query, f);
        if !clauses.is_empty() {
            sql.push_str(" WHERE ");
            sql.push_str(&clauses.join(" AND "));
        }
        // 排序键白名单拼接（col 不含用户输入，无注入风险）；NULL（未填日期/难度）沉底
        let col = match f.sort.as_deref().unwrap_or("updated") {
            "created" => "q.created",
            "difficulty" => "q.difficulty",
            "source" => "q.source",
            _ => "q.updated",
        };
        let dir = if f.sort_asc.unwrap_or(false) {
            "ASC"
        } else {
            "DESC"
        };
        sql.push_str(&format!(
            " ORDER BY {col} {dir} NULLS LAST, q.id DESC LIMIT ?"
        ));
        args.push(Value::from(f.limit.unwrap_or(500) as i64));

        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(args.iter()), Self::row_to_summary)?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// v0.42.4 候选题池真实总数：与 search 完全相同的 WHERE，只取 COUNT（不受 LIMIT 影响）。
    pub fn search_count(&self, query: &str, f: &SearchFilter) -> Result<u32> {
        let (clauses, args) = Self::build_search_where(query, f);
        let mut sql = String::from("SELECT COUNT(*) FROM questions q");
        if !clauses.is_empty() {
            sql.push_str(" WHERE ");
            sql.push_str(&clauses.join(" AND "));
        }
        let mut stmt = self.conn.prepare(&sql)?;
        let n: i64 = stmt.query_row(params_from_iter(args.iter()), |r| r.get(0))?;
        Ok(n as u32)
    }

    /// 知识点标签聚合：扫描全部题目的 knowledge JSON 数组，统计每个标签的持题数，
    /// 按持题数降序、同数按名称排序（前端左栏标签云）。
    pub fn knowledge_tags(&self) -> Result<Vec<KnowledgeTag>> {
        let mut stmt = self.conn.prepare("SELECT knowledge FROM questions")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut counts: std::collections::BTreeMap<String, u32> = std::collections::BTreeMap::new();
        for raw in rows {
            let raw = raw?;
            let tags: Vec<String> = serde_json::from_str(&raw).unwrap_or_default();
            for t in tags {
                let t = t.trim();
                if !t.is_empty() {
                    *counts.entry(t.to_string()).or_insert(0) += 1;
                }
            }
        }
        let mut tags: Vec<KnowledgeTag> = counts
            .into_iter()
            .map(|(tag, count)| KnowledgeTag { tag, count })
            .collect();
        tags.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.tag.cmp(&b.tag)));
        Ok(tags)
    }

    pub fn get_question(&self, id: &str) -> Result<Option<QuestionRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, relpath, chapter, qtype, difficulty, score, source, source_detail,
                    has_images, has_tikz, answer_ai, knowledge, keywords, created, updated, content
             FROM questions WHERE id = ?1",
        )?;
        let rec = stmt
            .query_row(params![id], |row| {
                let knowledge: String = row.get(11)?;
                let keywords: String = row.get(12)?;
                Ok(QuestionRecord {
                    relpath: row.get(1)?,
                    doc: QuestionDoc {
                        meta: QuestionMeta {
                            id: row.get(0)?,
                            chapter: row.get(2)?,
                            qtype: row.get(3)?,
                            difficulty: row.get(4)?,
                            score: row.get(5)?,
                            source: row.get(6)?,
                            source_detail: row.get(7)?,
                            has_images: row.get::<_, i32>(8)? != 0,
                            has_tikz: row.get::<_, i32>(9)? != 0,
                            answer_ai_generated: row.get::<_, i32>(10)? != 0,
                            knowledge: serde_json::from_str(&knowledge).unwrap_or_default(),
                            keywords: serde_json::from_str(&keywords).unwrap_or_default(),
                            created: row.get(13)?,
                            updated: row.get(14)?,
                            similar_to: Vec::new(),
                            duplicate_of: None,
                            duplicate_similarity: None,
                        },
                        body: row.get(15)?,
                    },
                })
            })
            .optional()?;
        Ok(rec)
    }

    pub fn chapters(&self) -> Result<Vec<crate::model::ChapterStat>> {
        // 有题目的章节按题目数统计；手工创建的空目录（chapter_meta）以 0 题并入
        let mut stmt = self.conn.prepare(
            "SELECT name, cnt FROM (
                 SELECT chapter AS name, COUNT(*) AS cnt FROM questions
                 WHERE chapter IS NOT NULL AND chapter != '' GROUP BY chapter
                 UNION ALL
                 SELECT name, 0 FROM chapter_meta
                 WHERE name NOT IN (
                     SELECT chapter FROM questions WHERE chapter IS NOT NULL AND chapter != ''
                 )
             ) ORDER BY name",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(crate::model::ChapterStat {
                chapter: r.get(0)?,
                count: r.get::<_, i64>(1)? as u32,
            })
        })?;
        let items = rows.collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(items)
    }

    // ---------- 章节目录管理（chapter_meta：仅存"尚无题目的手工目录"） ----------

    /// 手工新建空目录。返回 true 表示插入成功，false 表示已存在。
    pub fn create_chapter_meta(&self, name: &str) -> Result<bool> {
        let n = self.conn.execute(
            "INSERT OR IGNORE INTO chapter_meta(name) VALUES (?1)",
            [name],
        )?;
        Ok(n > 0)
    }

    /// 删除手工目录记录。返回删除的行数。
    pub fn delete_chapter_meta(&self, name: &str) -> Result<usize> {
        Ok(self
            .conn
            .execute("DELETE FROM chapter_meta WHERE name = ?1", [name])?)
    }

    /// 重命名手工目录（前缀级联：from 及其下级一并改名）。
    pub fn rename_chapter_meta(&self, from: &str, to: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE chapter_meta SET name = ?2 || substr(name, length(?1) + 1)
             WHERE name = ?1 OR name LIKE (?1 || '/%')",
            rusqlite::params![from, to],
        )?;
        Ok(())
    }

    /// 合并后清除源目录记录（source 及其下级）。
    pub fn delete_chapter_meta_prefix(&self, source: &str) -> Result<()> {
        self.conn.execute(
            "DELETE FROM chapter_meta WHERE name = ?1 OR name LIKE (?1 || '/%')",
            [source],
        )?;
        Ok(())
    }

    /// 手工目录记录中，name 及其下级共有多少条。
    pub fn chapter_meta_prefix_count(&self, name: &str) -> Result<i64> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM chapter_meta WHERE name = ?1 OR name LIKE (?1 || '/%')",
            rusqlite::params![name],
            |r| r.get(0),
        )?)
    }

    /// 该目录（含下级）名下是否有题目。
    pub fn chapter_has_questions(&self, name: &str) -> Result<bool> {
        let pattern = format!("{name}/%");
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM questions
             WHERE (chapter = ?1 OR chapter LIKE ?2)
               AND chapter IS NOT NULL AND chapter != ''",
            rusqlite::params![name, pattern],
            |r| r.get(0),
        )?;
        Ok(n > 0)
    }

    /// 全部题目的 (relpath, chapter)，供章节搬移时定位文件。
    pub fn list_relpath_chapter(&self) -> Result<Vec<(String, String)>> {
        let mut stmt = self.conn.prepare(
            "SELECT relpath, chapter FROM questions
             WHERE chapter IS NOT NULL AND chapter != ''",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// 按题目 id 批量取 (id, relpath, chapter)，供题目改章节时定位文件。
    pub fn list_relpaths_by_ids(
        &self,
        ids: &[String],
    ) -> Result<Vec<(String, String, Option<String>)>> {
        if ids.is_empty() {
            return Ok(vec![]);
        }
        let marks = ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
        let sql = format!("SELECT id, relpath, chapter FROM questions WHERE id IN ({marks})");
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(ids.iter()), |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
            ))
        })?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// v0.39.2 按 id 列表批量取题目摘要（助手「界面选中」上下文用）。
    /// 返回顺序与传入 ids 一致（保持勾选顺序）；未命中的 id 静默跳过。
    pub fn summaries_by_ids(&self, ids: &[String]) -> Result<Vec<QuestionSummary>> {
        if ids.is_empty() {
            return Ok(vec![]);
        }
        // SQLite 单语句变量数上限 999：分批查询
        let mut found: Vec<QuestionSummary> = Vec::new();
        for chunk in ids.chunks(500) {
            let marks = chunk.iter().map(|_| "?").collect::<Vec<_>>().join(",");
            let sql = format!(
                "SELECT q.id, q.relpath, q.qtype, q.chapter, q.difficulty, q.score, q.content, q.source, q.knowledge, q.source_detail
                 FROM questions q WHERE q.id IN ({marks})"
            );
            let mut stmt = self.conn.prepare(&sql)?;
            let rows = stmt.query_map(
                rusqlite::params_from_iter(chunk.iter()),
                Self::row_to_summary,
            )?;
            for r in rows {
                found.push(r?);
            }
        }
        let by_id: std::collections::HashMap<&str, &QuestionSummary> =
            found.iter().map(|s| (s.id.as_str(), s)).collect();
        Ok(ids
            .iter()
            .filter_map(|id| by_id.get(id.as_str()).map(|s| (*s).clone()))
            .collect())
    }

    pub fn qtypes(&self) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT DISTINCT qtype FROM questions WHERE qtype IS NOT NULL ORDER BY qtype",
        )?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        let items = rows.collect::<std::result::Result<Vec<String>, _>>()?;
        Ok(items)
    }

    /// 来源聚合：非空来源按持题数降序、同数按名称（左栏「来源」标签页）。
    /// v0.27.4 两级聚合：来源大类 + source_detail 细分（空串归一为「未细分」），
    /// 大类按持题数降序，细分同理；供左栏「来源」标签页画二级树。
    pub fn sources(&self) -> Result<Vec<crate::model::SourceStat>> {
        let mut stmt = self.conn.prepare(
            "SELECT source, COALESCE(NULLIF(source_detail, ''), ''), COUNT(*) AS cnt
             FROM questions WHERE source IS NOT NULL AND source != ''
             GROUP BY source, COALESCE(NULLIF(source_detail, ''), '')
             ORDER BY source, cnt DESC, 2",
        )?;
        let flat: Vec<(String, String, u32)> = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)? as u32,
                ))
            })?
            .collect::<std::result::Result<_, _>>()?;
        let mut out: Vec<crate::model::SourceStat> = Vec::new();
        for (source, detail, count) in flat {
            match out.last_mut() {
                Some(s) if s.source == source => {
                    s.count += count;
                    s.details
                        .push(crate::model::SourceDetailStat { detail, count });
                }
                _ => out.push(crate::model::SourceStat {
                    source,
                    count,
                    details: vec![crate::model::SourceDetailStat { detail, count }],
                }),
            }
        }
        out.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.source.cmp(&b.source)));
        Ok(out)
    }

    pub fn count_questions(&self) -> Result<u32> {
        Ok(self
            .conn
            .query_row("SELECT COUNT(*) FROM questions", [], |r| r.get(0))?)
    }

    // ---------- 组卷 ----------

    /// v0.30.0 起 spec 列存完整 ExamSpec JSON（旧库是纯 question_ids 数组，读取时兼容）。
    pub fn save_exam(&self, spec: &ExamSpec) -> Result<()> {
        self.conn.execute(
            "INSERT INTO exams(id, name, spec, created) VALUES(?1,?2,?3,?4)
             ON CONFLICT(id) DO UPDATE SET name=?2, spec=?3",
            params![
                spec.id,
                spec.name,
                serde_json::to_string(spec)?,
                spec.created
            ],
        )?;
        Ok(())
    }

    pub fn list_exams(&self) -> Result<Vec<ExamSpec>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, name, spec, created FROM exams ORDER BY created DESC")?;
        let rows = stmt.query_map([], |r| {
            let raw: String = r.get(2)?;
            // 优先按完整 ExamSpec 解析；失败则按 v0.30.0 之前的纯 id 数组兼容
            if let Ok(full) = serde_json::from_str::<ExamSpec>(&raw) {
                return Ok(full);
            }
            Ok(ExamSpec {
                id: r.get(0)?,
                name: r.get(1)?,
                question_ids: serde_json::from_str(&raw).unwrap_or_default(),
                created: r.get(3)?,
                scores: Vec::new(),
                out_dir: None,
                overrides: Default::default(),
                template: None,
            })
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    pub fn delete_exam(&self, id: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM exams WHERE id = ?1", params![id])?;
        Ok(())
    }

    /// 所有试卷中已使用过的题目 id（智能组卷"排除已用题"）。
    pub fn used_question_ids(&self) -> Result<std::collections::HashSet<String>> {
        let mut stmt = self.conn.prepare("SELECT spec FROM exams")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut set = std::collections::HashSet::new();
        for spec in rows {
            let ids: Vec<String> = serde_json::from_str(&spec?).unwrap_or_default();
            set.extend(ids);
        }
        Ok(set)
    }

    // ---------- 向量 ----------

    pub fn set_embedding(
        &self,
        question_id: &str,
        vector: &[f32],
        model: &str,
        sig: &str,
        etext: &str,
        content_hash: &str,
        clean_version: u32,
        config_key: &str,
    ) -> Result<()> {
        if vector.is_empty() || vector.iter().any(|v| !v.is_finite()) {
            anyhow::bail!("embedding 向量为空或包含非有限数值: {question_id}");
        }
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let current: Option<String> = tx
            .query_row(
                "SELECT content FROM questions WHERE id = ?1",
                params![question_id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(current) = current else {
            return Ok(());
        };
        if embedding_content_hash(&current) != content_hash {
            return Ok(());
        }
        let bytes: Vec<u8> = vector.iter().flat_map(|f| f.to_le_bytes()).collect();
        tx.execute(
            "INSERT INTO embeddings(question_id, vector, model, sig, etext, content_hash,
                clean_version, config_key, dimensions) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)
             ON CONFLICT(question_id) DO UPDATE SET vector=?2, model=?3, sig=?4, etext=?5,
                content_hash=?6, clean_version=?7, config_key=?8, dimensions=?9",
            params![
                question_id,
                bytes,
                model,
                sig,
                etext,
                content_hash,
                clean_version,
                config_key,
                vector.len() as i64
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// 清空全部向量（换 embedding 文本清洗规则/换模型后重算用）。
    pub fn clear_embeddings(&self) -> Result<u32> {
        let n = self.conn.execute("DELETE FROM embeddings", [])?;
        Ok(n as u32)
    }

    pub fn missing_embeddings(&self, cfg: &LlmConfig) -> Result<Vec<String>> {
        let config_key = embedding_config_key(cfg);
        let mut stmt = self.conn.prepare(
            "SELECT q.id, q.content, e.content_hash, e.config_key, e.clean_version,
                    e.dimensions, length(e.vector)
             FROM questions q LEFT JOIN embeddings e ON e.question_id = q.id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<i64>>(4)?,
                r.get::<_, Option<i64>>(5)?,
                r.get::<_, Option<i64>>(6)?,
            ))
        })?;
        let mut missing = Vec::new();
        for row in rows {
            let (id, content, hash, key, clean, dims, bytes) = row?;
            let valid = hash.as_deref() == Some(embedding_content_hash(&content).as_str())
                && key.as_deref() == Some(config_key.as_str())
                && clean == Some(crate::embed::CLEAN_VERSION as i64)
                && dims.unwrap_or(0) > 0
                && bytes == dims.map(|d| d * 4);
            if !valid {
                missing.push(id);
            }
        }
        missing.sort();
        Ok(missing)
    }

    /// 当前配置下可参与比较的向量（缺少元数据或正文已变化的旧向量视为不可用）。
    pub fn all_embeddings(&self, cfg: &LlmConfig) -> Result<Vec<(String, Vec<f32>, String)>> {
        let config_key = embedding_config_key(cfg);
        let mut stmt = self.conn.prepare(
            "SELECT e.question_id, e.vector, e.sig, q.content, e.content_hash
             FROM embeddings e JOIN questions q ON q.id = e.question_id
             WHERE e.config_key = ?1 AND e.clean_version = ?2
                AND e.dimensions > 0 AND length(e.vector) = e.dimensions * 4",
        )?;
        let rows = stmt.query_map(params![config_key, crate::embed::CLEAN_VERSION], |r| {
            let bytes: Vec<u8> = r.get(1)?;
            let v: Vec<f32> = bytes
                .chunks_exact(4)
                .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                .collect();
            Ok((
                r.get::<_, String>(0)?,
                v,
                r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                r.get::<_, String>(3)?,
                r.get::<_, Option<String>>(4)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, vector, sig, content, hash) = row?;
            if hash.as_deref() == Some(embedding_content_hash(&content).as_str()) {
                out.push((id, vector, sig));
            }
        }
        Ok(out)
    }

    pub fn get_embedding(&self, question_id: &str, cfg: &LlmConfig) -> Result<Option<Vec<f32>>> {
        let config_key = embedding_config_key(cfg);
        let row: Option<(Vec<u8>, String, Option<String>)> = self
            .conn
            .query_row(
                "SELECT e.vector, q.content, e.content_hash
                 FROM embeddings e JOIN questions q ON q.id = e.question_id
                 WHERE e.question_id = ?1 AND e.config_key = ?2
                   AND e.clean_version = ?3 AND e.dimensions > 0
                   AND length(e.vector) = e.dimensions * 4",
                params![question_id, config_key, crate::embed::CLEAN_VERSION],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let Some((bytes, content, hash)) = row else {
            return Ok(None);
        };
        if hash.as_deref() != Some(embedding_content_hash(&content).as_str()) {
            return Ok(None);
        }
        Ok(Some(
            bytes
                .chunks_exact(4)
                .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                .collect(),
        ))
    }

    pub fn index_revision(&self) -> Result<u64> {
        Ok(self.conn.query_row(
            "SELECT revision FROM index_revision WHERE id = 1",
            [],
            |r| r.get(0),
        )?)
    }

    pub fn has_any_embedding(&self) -> Result<bool> {
        let n: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM embeddings", [], |r| r.get(0))?;
        Ok(n > 0)
    }
}

pub fn embedding_content_hash(body: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(crate::embed::clean_embed_text(body).as_bytes());
    hash.update([0xff]);
    hash.update(crate::embed::clean_sig_text(body).as_bytes());
    format!("{:x}", hash.finalize())
}

pub fn embedding_config_key(cfg: &LlmConfig) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    for value in [
        cfg.embedding_base_url
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&cfg.base_url)
            .trim()
            .trim_end_matches('/'),
        cfg.embedding_api_key
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&cfg.api_key)
            .trim(),
        cfg.embedding_model
            .as_deref()
            .unwrap_or("text-embedding-3-small"),
    ] {
        hash.update(value.as_bytes());
        hash.update([0xff]);
    }
    format!("{:x}", hash.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sel(source: &str, detail: Option<&str>) -> SourceSel {
        SourceSel {
            source: source.into(),
            detail: detail.map(|d| d.into()),
        }
    }
    fn sample_doc(id: &str, body: &str, chapter: &str, difficulty: i32) -> QuestionDoc {
        sample_doc_full(id, body, chapter, difficulty, "2026-10-15")
    }

    fn sample_doc_full(
        id: &str,
        body: &str,
        chapter: &str,
        difficulty: i32,
        created: &str,
    ) -> QuestionDoc {
        QuestionDoc {
            meta: QuestionMeta {
                id: id.into(),
                qtype: Some("计算题".into()),
                chapter: Some(chapter.into()),
                difficulty: Some(difficulty),
                created: Some(created.into()),
                knowledge: vec!["极限".into()],
                ..Default::default()
            },
            body: body.into(),
        }
    }

    #[test]
    fn search_filter_has_answer() {
        let tmp = tempfile::tempdir().unwrap();
        let db = IndexDb::open(&tmp.path().join("index.db")).unwrap();
        // 有非空答案 / 无答案小节 / 答案小节为空 三题
        db.upsert_question("a/q1.md", &sample_doc("q1", "题一\n\n## 答案\n\n2", "c", 3))
            .unwrap();
        db.upsert_question("a/q2.md", &sample_doc("q2", "题二", "c", 3))
            .unwrap();
        db.upsert_question("a/q3.md", &sample_doc("q3", "题三\n\n## 答案\n\n", "c", 3))
            .unwrap();

        let yes = db
            .search(
                "",
                &SearchFilter {
                    has_answer: Some(true),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(yes.len(), 1);
        assert_eq!(yes[0].id, "q1");
        let no = db
            .search(
                "",
                &SearchFilter {
                    has_answer: Some(false),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(no.len(), 2);
        // 不限 = 全部
        let all = db.search("", &SearchFilter::default()).unwrap();
        assert_eq!(all.len(), 3);
        // 答案被清空后重新 upsert，应从"有"变"无"
        db.upsert_question("a/q1.md", &sample_doc("q1", "题一改", "c", 3))
            .unwrap();
        let no2 = db
            .search(
                "",
                &SearchFilter {
                    has_answer: Some(false),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(no2.len(), 3);
    }

    #[test]
    fn knowledge_tags_aggregates_and_search_multi() {
        let tmp = tempfile::tempdir().unwrap();
        let db = IndexDb::open(&tmp.path().join("index.db")).unwrap();
        let mut d1 = sample_doc("q1", "题一", "c", 3);
        d1.meta.knowledge = vec!["中值定理".into(), "泰勒公式".into()];
        let mut d2 = sample_doc("q2", "题二", "c", 1);
        d2.meta.knowledge = vec!["中值定理".into()];
        let mut d3 = sample_doc("q3", "题三", "c", 2);
        d3.meta.knowledge = vec![]; // sample_doc 默认带"极限"，清空以精确断言
        db.upsert_question("a/q1.md", &d1).unwrap();
        db.upsert_question("b/q2.md", &d2).unwrap();
        db.upsert_question("c/q3.md", &d3).unwrap();

        // 聚合：按持题数降序
        let tags = db.knowledge_tags().unwrap();
        assert_eq!(tags[0].tag, "中值定理");
        assert_eq!(tags[0].count, 2);
        assert_eq!(tags[1].tag, "泰勒公式");
        assert_eq!(tags[1].count, 1);

        // 多选搜索：并集（命中任一标签）
        let hits = db
            .search(
                "",
                &SearchFilter {
                    knowledge: vec!["中值定理".into(), "泰勒公式".into()],
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(hits.len(), 2);
        // 单选
        let hits = db
            .search(
                "",
                &SearchFilter {
                    knowledge: vec!["泰勒公式".into()],
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(hits.len(), 1);
        // 空 = 不限
        let hits = db.search("", &SearchFilter::default()).unwrap();
        assert_eq!(hits.len(), 3);
    }

    #[test]
    fn search_source_filter_and_sources_aggregate() {
        let tmp = tempfile::tempdir().unwrap();
        let db = IndexDb::open(&tmp.path().join("index.db")).unwrap();
        let mut d1 = sample_doc("q1", "题一", "c", 3);
        d1.meta.source = Some("教科书".into());
        let mut d2 = sample_doc("q2", "题二", "c", 1);
        d2.meta.source = Some("习题集".into());
        let mut d3 = sample_doc("q3", "题三", "c", 2);
        d3.meta.source = None;
        db.upsert_question("a/q1.md", &d1).unwrap();
        db.upsert_question("b/q2.md", &d2).unwrap();
        db.upsert_question("c/q3.md", &d3).unwrap();

        // 聚合：按持题数降序
        let srcs = db.sources().unwrap();
        assert_eq!(srcs.len(), 2);
        assert_eq!(srcs[0].source, "习题集");
        assert_eq!(srcs[0].count, 1);
        assert_eq!(srcs[1].source, "教科书");
        // v0.27.4 两级聚合：未填 source_detail 归入「未细分」(空串)
        assert_eq!(srcs[0].details.len(), 1);
        assert_eq!(srcs[0].details[0].detail, "");
        assert_eq!(srcs[0].details[0].count, 1);

        // 按来源筛选
        let hits = db
            .search(
                "",
                &SearchFilter {
                    source_sel: vec![sel("教科书", None)],
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, "q1");

        // 空串哨兵 = 未填来源
        let hits = db
            .search(
                "",
                &SearchFilter {
                    source_sel: vec![sel("", None)],
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, "q3");

        // v0.40.5 多选并集：教科书 + 未填来源 = 各命中一道
        let hits = db
            .search(
                "",
                &SearchFilter {
                    source_sel: vec![sel("教科书", None), sel("", None)],
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(hits.len(), 2);

        // 不筛选 = 全部
        let hits = db.search("", &SearchFilter::default()).unwrap();
        assert_eq!(hits.len(), 3);
    }

    /// v0.27.4 来源二级细分：聚合出 大类→细分 两级，且可按细分筛选。
    #[test]
    fn search_source_detail_two_level() {
        let tmp = tempfile::tempdir().unwrap();
        let db = IndexDb::open(&tmp.path().join("index.db")).unwrap();
        let mut d1 = sample_doc("q1", "题一", "c", 3);
        d1.meta.source = Some("习题集".into());
        d1.meta.source_detail = Some("数分1作业".into());
        let mut d2 = sample_doc("q2", "题二", "c", 1);
        d2.meta.source = Some("习题集".into());
        d2.meta.source_detail = Some("数分2作业".into());
        let mut d3 = sample_doc("q3", "题三", "c", 2);
        d3.meta.source = Some("习题集".into());
        d3.meta.source_detail = None; // 未细分
        let mut d4 = sample_doc("q4", "题四", "c", 2);
        d4.meta.source = Some("教科书".into());
        d4.meta.source_detail = Some("数学分析(陈纪修)下册".into());
        db.upsert_question("a/q1.md", &d1).unwrap();
        db.upsert_question("b/q2.md", &d2).unwrap();
        db.upsert_question("c/q3.md", &d3).unwrap();
        db.upsert_question("d/q4.md", &d4).unwrap();

        // 两级聚合：习题集（3）下 数分1作业/数分2作业/未细分 各 1
        let srcs = db.sources().unwrap();
        assert_eq!(srcs.len(), 2);
        assert_eq!(srcs[0].source, "习题集");
        assert_eq!(srcs[0].count, 3);
        let det: Vec<(String, u32)> = srcs[0]
            .details
            .iter()
            .map(|d| (d.detail.clone(), d.count))
            .collect();
        assert!(det.contains(&("数分1作业".into(), 1)), "细分聚合: {det:?}");
        assert!(det.contains(&("数分2作业".into(), 1)), "细分聚合: {det:?}");
        assert!(det.contains(&(String::new(), 1)), "未细分归入空串: {det:?}");
        assert_eq!(srcs[1].details[0].detail, "数学分析(陈纪修)下册");

        // 按细分筛选
        let hits = db
            .search(
                "",
                &SearchFilter {
                    source_sel: vec![sel("习题集", Some("数分1作业"))],
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, "q1");

        // 空串哨兵 = 该来源下未细分
        let hits = db
            .search(
                "",
                &SearchFilter {
                    source_sel: vec![sel("习题集", Some(""))],
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, "q3");

        // 只筛大类 = 含全部 3 道
        let hits = db
            .search(
                "",
                &SearchFilter {
                    source_sel: vec![sel("习题集", None)],
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(hits.len(), 3);
    }

    /// v0.40.6 来源多选含细分（并集）+ 有图/无图筛选
    #[test]
    fn search_source_sel_with_detail_and_has_images() {
        let tmp = tempfile::tempdir().unwrap();
        let db = IndexDb::open(&tmp.path().join("index.db")).unwrap();
        let mut d1 = sample_doc("q1", "题一", "c", 3);
        d1.meta.source = Some("习题集".into());
        d1.meta.source_detail = Some("数分1作业".into());
        d1.meta.has_images = true;
        let mut d2 = sample_doc("q2", "题二", "c", 1);
        d2.meta.source = Some("习题集".into());
        d2.meta.source_detail = Some("数分2作业".into());
        let mut d3 = sample_doc("q3", "题三", "c", 2);
        d3.meta.source = Some("教科书".into());
        d3.meta.has_images = true;
        db.upsert_question("a/q1.md", &d1).unwrap();
        db.upsert_question("b/q2.md", &d2).unwrap();
        db.upsert_question("c/q3.md", &d3).unwrap();

        // 细分 + 整大类并集：数分1作业 1 道 + 教科书全部 1 道 = 2
        let hits = db
            .search(
                "",
                &SearchFilter {
                    source_sel: vec![sel("习题集", Some("数分1作业")), sel("教科书", None)],
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(hits.len(), 2);

        // 同大类「细分 + 整大类」并集自动覆盖习题集全部 2 道
        let hits = db
            .search(
                "",
                &SearchFilter {
                    source_sel: vec![sel("习题集", Some("数分1作业")), sel("习题集", None)],
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(hits.len(), 2);

        // 有图 = q1 + q3
        let hits = db
            .search(
                "",
                &SearchFilter {
                    has_images: Some(true),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(hits.len(), 2);
        // 无图 = q2
        let hits = db
            .search(
                "",
                &SearchFilter {
                    has_images: Some(false),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, "q2");
    }

    #[test]
    fn list_body_truncation_drops_unpaired_dollar() {
        let tmp = tempfile::tempdir().unwrap();
        let db = IndexDb::open(&tmp.path().join("index.db")).unwrap();
        // 构造 400 字截断点正好落在 $...$ 公式中间（闭 $ 被切掉）的长正文
        let filler = "字".repeat(360);
        let body = format!("${filler}$ 开头 $\\frac{{a}}{{b}}$ 结尾公式 $\\iiint_\\Omega u \\Delta u \\; dxdydz$ 后置文字");
        db.upsert_question("a/question.md", &sample_doc("q1", &body, "c", 3))
            .unwrap();
        let hits = db.search("", &SearchFilter::default()).unwrap();
        let list_body = &hits[0].body;
        // $ 必须成对，否则列表里整段会以原文显示
        assert_eq!(
            list_body.matches('$').count() % 2,
            0,
            "list_body 含未配对 $: {list_body:?}"
        );
        // 未配对的半截公式应被丢弃，但截断点之前的完整公式要保留
        assert!(
            list_body.contains("\\frac{a}{b}"),
            "完整公式应保留: {list_body:?}"
        );
        assert!(
            !list_body.contains("\\iiint"),
            "半截公式应被丢弃: {list_body:?}"
        );
    }

    #[test]
    fn list_body_truncation_drops_unclosed_bracket_math() {
        let tmp = tempfile::tempdir().unwrap();
        let db = IndexDb::open(&tmp.path().join("index.db")).unwrap();
        // 复现 MA 题库 01a24556：400 字截断点落在 \[…\] 块中、$ 恰好成对。
        // 旧逻辑只看 $ 数量，于是留下未闭合的 \[，卡片显示原始 LaTeX。
        let filler = "字".repeat(380);
        let body = format!(
            "保留 $a^2$ {filler} \\[ \\Omega_n(a)=\\left\\{{x_1,x_2\\cdots,x_n\\right\\}} \\] 结尾"
        );
        let cut: String = body.chars().take(400).collect();
        assert_eq!(cut.matches('$').count() % 2, 0);
        assert!(cut.contains("\\["));
        assert!(!cut.contains("\\]"));

        db.upsert_question("a/question.md", &sample_doc("q1", &body, "c", 3))
            .unwrap();
        let hits = db.search("", &SearchFilter::default()).unwrap();
        let list_body = &hits[0].body;
        assert!(
            !list_body.contains("\\["),
            "未闭合块级公式应被丢弃: {list_body:?}"
        );
        assert!(
            list_body.contains("保留 $a^2$"),
            "截断点之前的公式应保留: {list_body:?}"
        );
        assert!(list_body.starts_with("保留 "));
    }

    #[test]
    fn search_sort_by_created_and_difficulty() {
        let tmp = tempfile::tempdir().unwrap();
        let db = IndexDb::open(&tmp.path().join("index.db")).unwrap();
        db.upsert_question(
            "a/question.md",
            &sample_doc_full("q1", "题一", "c", 3, "2026-10-01"),
        )
        .unwrap();
        db.upsert_question(
            "b/question.md",
            &sample_doc_full("q2", "题二", "c", 1, "2026-10-03"),
        )
        .unwrap();
        db.upsert_question(
            "c/question.md",
            &sample_doc_full("q3", "题三", "c", 2, "2026-10-02"),
        )
        .unwrap();

        // 添加日期升序 / 降序
        let ids = |f: &SearchFilter| {
            db.search("", f)
                .unwrap()
                .iter()
                .map(|h| h.id.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            ids(&SearchFilter {
                sort: Some("created".into()),
                sort_asc: Some(true),
                ..Default::default()
            }),
            vec!["q1", "q3", "q2"]
        );
        assert_eq!(
            ids(&SearchFilter {
                sort: Some("created".into()),
                ..Default::default()
            }),
            vec!["q2", "q3", "q1"]
        );
        // 难度升序 / 降序
        assert_eq!(
            ids(&SearchFilter {
                sort: Some("difficulty".into()),
                sort_asc: Some(true),
                ..Default::default()
            }),
            vec!["q2", "q3", "q1"]
        );
        assert_eq!(
            ids(&SearchFilter {
                sort: Some("difficulty".into()),
                ..Default::default()
            }),
            vec!["q1", "q3", "q2"]
        );
        // 默认（不传 sort）仍是更新日期降序，行为不变
        assert_eq!(ids(&SearchFilter::default()).len(), 3);
    }

    #[test]
    fn search_sort_by_source() {
        let tmp = tempfile::tempdir().unwrap();
        let db = IndexDb::open(&tmp.path().join("index.db")).unwrap();
        let mut doc = sample_doc_full("q1", "题一", "c", 3, "2026-10-01");
        doc.meta.source = Some("教科书".into());
        db.upsert_question("a/question.md", &doc).unwrap();
        let mut doc = sample_doc_full("q2", "题二", "c", 1, "2026-10-03");
        doc.meta.source = Some("网络资源".into());
        db.upsert_question("b/question.md", &doc).unwrap();
        let mut doc = sample_doc_full("q3", "题三", "c", 2, "2026-10-02");
        doc.meta.source = Some("自拟题目".into());
        db.upsert_question("c/question.md", &doc).unwrap();
        // q4 未填来源：NULL 沉底（升序降序都最后）
        db.upsert_question(
            "d/question.md",
            &sample_doc_full("q4", "题四", "c", 2, "2026-10-04"),
        )
        .unwrap();

        let ids = |f: &SearchFilter| {
            db.search("", f)
                .unwrap()
                .iter()
                .map(|h| h.id.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            ids(&SearchFilter {
                sort: Some("source".into()),
                sort_asc: Some(true),
                ..Default::default()
            }),
            vec!["q1", "q2", "q3", "q4"]
        );
        assert_eq!(
            ids(&SearchFilter {
                sort: Some("source".into()),
                ..Default::default()
            }),
            vec!["q3", "q2", "q1", "q4"]
        );
    }

    #[test]
    fn index_and_search_chinese() {
        let tmp = tempfile::tempdir().unwrap();
        let db = IndexDb::open(&tmp.path().join("index.db")).unwrap();
        db.upsert_question(
            "ch1/q1/question.md",
            &sample_doc(
                "q1",
                "求极限 $$\\lim_{x\\to0}\\frac{\\sin x}{x}$$ 并说明理由",
                "极限",
                3,
            ),
        )
        .unwrap();
        db.upsert_question(
            "ch1/q2/question.md",
            &sample_doc("q2", "证明罗尔中值定理并举例", "中值定理", 5),
        )
        .unwrap();

        // 中文检索
        let hits = db.search("极限", &SearchFilter::default()).unwrap();
        assert_eq!(hits.len(), 1);
        // 公式符号检索
        let hits = db.search("sin", &SearchFilter::default()).unwrap();
        assert_eq!(hits.len(), 1);
        // 过滤条件
        let hits = db
            .search(
                "",
                &SearchFilter {
                    difficulty_min: Some(4),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, "q2");
        // 章节统计
        let chs = db.chapters().unwrap();
        assert_eq!(
            chs.iter().map(|c| c.chapter.as_str()).collect::<Vec<_>>(),
            vec!["中值定理", "极限"]
        );
    }

    #[test]
    fn search_count_ignores_limit_and_matches_search() {
        // v0.42.4 候选题池真实总数：COUNT 不受 LIMIT 截断，且与 search 命中集一致
        let tmp = tempfile::tempdir().unwrap();
        let db = IndexDb::open(&tmp.path().join("index.db")).unwrap();
        for i in 0..5 {
            db.upsert_question(
                &format!("q{i}/question.md"),
                &sample_doc(&format!("q{i}"), "二重积分可积性", "c", 3),
            )
            .unwrap();
        }
        // 无过滤：count = 全部，search 受 limit 截断
        let f = SearchFilter {
            limit: Some(2),
            ..Default::default()
        };
        assert_eq!(db.search_count("", &f).unwrap(), 5);
        assert_eq!(db.search("", &f).unwrap().len(), 2);
        // 全文检索词 + 过滤条件同样一致
        let f2 = SearchFilter {
            qtype: Some("计算题".into()),
            limit: Some(1),
            ..Default::default()
        };
        assert_eq!(db.search_count("二重积分", &f2).unwrap(), 5);
        assert_eq!(db.search("二重积分", &f2).unwrap().len(), 1);
        // 过滤掉一部分：count 跟随 WHERE
        let f3 = SearchFilter {
            difficulty_min: Some(4),
            ..Default::default()
        };
        assert_eq!(db.search_count("", &f3).unwrap(), 0);
    }

    fn search_by_id_prefix() {
        // v0.39.0：题号（UUIDv7 十六进制）可直接检索，复制前 8 位也能命中
        let tmp = tempfile::tempdir().unwrap();
        let db = IndexDb::open(&tmp.path().join("index.db")).unwrap();
        db.upsert_question(
            "a/question.md",
            &sample_doc("01a1b11c22d3807d8f4e5a6b7c8d9e0f", "求偏导数", "c", 3),
        )
        .unwrap();
        db.upsert_question(
            "b/question.md",
            &sample_doc("01a1b11c33d3807d8f4e5a6b7c8d9e0f", "Taylor 展开", "c", 4),
        )
        .unwrap();
        db.upsert_question(
            "c/question.md",
            &sample_doc("q3", "没有十六进制题号的题", "c", 2),
        )
        .unwrap();

        // 前缀 8 位命中唯一一题
        let hits = db.search("01a1b11c", &SearchFilter::default()).unwrap();
        assert_eq!(hits.len(), 2);
        // 更长前缀缩小到一题
        let hits = db.search("01a1b11c22", &SearchFilter::default()).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, "01a1b11c22d3807d8f4e5a6b7c8d9e0f");
        // 大写也命中（LIKE 不区分大小写，且代码内已小写化）
        let hits = db.search("01A1B11C33", &SearchFilter::default()).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, "01a1b11c33d3807d8f4e5a6b7c8d9e0f");
        // 完整 32 位题号精确命中
        let hits = db
            .search("01a1b11c22d3807d8f4e5a6b7c8d9e0f", &SearchFilter::default())
            .unwrap();
        assert_eq!(hits.len(), 1);
        // 非十六进制查询（正文里的词）不受影响
        let hits = db.search("Taylor", &SearchFilter::default()).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, "01a1b11c33d3807d8f4e5a6b7c8d9e0f");
        // 3 位短串不触发题号路径，走正文 FTS（正文无该词 = 0 命中）
        let hits = db.search("q3", &SearchFilter::default()).unwrap();
        assert_eq!(hits.len(), 0);
    }

    #[test]
    fn search_chapter_tree_prefix_match() {
        let tmp = tempfile::tempdir().unwrap();
        let db = IndexDb::open(&tmp.path().join("index.db")).unwrap();
        db.upsert_question(
            "a/question.md",
            &sample_doc("q1", "求偏导数", "多元函数微分学/偏导数", 3),
        )
        .unwrap();
        db.upsert_question(
            "b/question.md",
            &sample_doc("q2", "Taylor 展开", "多元函数微分学/Taylor公式", 4),
        )
        .unwrap();
        db.upsert_question(
            "c/question.md",
            &sample_doc("q3", "求导法则", "一元函数微分学", 2),
        )
        .unwrap();

        // 选中一级目录：命中其下所有二级
        let hits = db
            .search(
                "",
                &SearchFilter {
                    chapters: vec!["多元函数微分学".into()],
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(hits.len(), 2);
        // 多选：一级 + 另一级的二级
        let hits = db
            .search(
                "",
                &SearchFilter {
                    chapters: vec!["多元函数微分学/偏导数".into(), "一元函数微分学".into()],
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(hits.len(), 2);
        // 精确二级只命中自己
        let hits = db
            .search(
                "",
                &SearchFilter {
                    chapters: vec!["多元函数微分学/Taylor公式".into()],
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, "q2");
        // 多选两个一级目录 = 并集，各自的下级题目全部列出
        let hits = db
            .search(
                "",
                &SearchFilter {
                    chapters: vec!["多元函数微分学".into(), "一元函数微分学".into()],
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(hits.len(), 3);
        // 关键词 × 多选目录 = 交集：词不在所选目录下则不命中
        let hits = db
            .search(
                "Taylor",
                &SearchFilter {
                    chapters: vec!["多元函数微分学/偏导数".into(), "一元函数微分学".into()],
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(hits.len(), 0);
        let hits = db
            .search(
                "Taylor",
                &SearchFilter {
                    chapters: vec!["多元函数微分学".into()],
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(hits.len(), 1);
        // 父子同时选中不产生重复行
        let hits = db
            .search(
                "",
                &SearchFilter {
                    chapters: vec!["多元函数微分学".into(), "多元函数微分学/偏导数".into()],
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(hits.len(), 2);
        // 层级统计
        let chs = db.chapters().unwrap();
        assert_eq!(chs.len(), 3);
        assert!(chs.iter().all(|c| c.count == 1));
    }

    #[test]
    fn delete_missing_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let db = IndexDb::open(&tmp.path().join("index.db")).unwrap();
        db.upsert_question("a/question.md", &sample_doc("q1", "题目一", "c1", 1))
            .unwrap();
        db.upsert_question("b/question.md", &sample_doc("q2", "题目二", "c2", 2))
            .unwrap();
        let removed = db.delete_missing(&["a/question.md".to_string()]).unwrap();
        assert_eq!(removed, 1);
        assert_eq!(db.count_questions().unwrap(), 1);
    }

    fn test_cfg() -> LlmConfig {
        LlmConfig {
            base_url: "https://example.com/v1".into(),
            api_key: "test".into(),
            model: "test".into(),
            vision_model: "test".into(),
            embedding_model: Some("embed-test".into()),
            embedding_base_url: None,
            embedding_api_key: None,
            dedup_drop_threshold: None,
            dedup_flag_threshold: None,
            dedup_judge_enabled: None,
        }
    }

    #[test]
    fn embedding_cache_invalidation_is_content_and_model_aware() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("index.db");
        let db = IndexDb::open(&path).unwrap();
        let cfg = test_cfg();
        db.upsert_question("a/q.md", &sample_doc("q", "求 $x$ 的极限", "c", 1))
            .unwrap();
        let store = |db: &IndexDb, cfg: &LlmConfig| {
            let doc = db.get_question("q").unwrap().unwrap();
            let etext = crate::embed::clean_embed_text(&doc.doc.body);
            let sig = crate::embed::clean_sig_text(&doc.doc.body);
            db.set_embedding(
                "q",
                &[1.0, 0.0],
                "embed-test",
                &sig,
                &etext,
                &embedding_content_hash(&doc.doc.body),
                crate::embed::CLEAN_VERSION,
                &embedding_config_key(cfg),
            )
            .unwrap();
        };
        store(&db, &cfg);
        assert!(db.missing_embeddings(&cfg).unwrap().is_empty());
        db.upsert_question("a/q.md", &sample_doc("q", "求 $x$ 的极限", "c", 2))
            .unwrap();
        assert!(
            db.missing_embeddings(&cfg).unwrap().is_empty(),
            "元数据变化不应重算"
        );
        db.upsert_question("a/q.md", &sample_doc("q", "求 $y$ 的极限", "c", 2))
            .unwrap();
        assert_eq!(db.missing_embeddings(&cfg).unwrap(), vec!["q"]);
        assert!(
            db.get_embedding("q", &cfg).unwrap().is_none(),
            "旧向量不得参与比较"
        );
        store(&db, &cfg);
        let mut other = cfg.clone();
        other.embedding_model = Some("other".into());
        assert_eq!(db.missing_embeddings(&other).unwrap(), vec!["q"]);
        store(&db, &cfg);
        db.conn
            .execute("UPDATE embeddings SET dimensions = 3", [])
            .unwrap();
        assert_eq!(
            db.missing_embeddings(&cfg).unwrap(),
            vec!["q"],
            "维度损坏应重算"
        );
        drop(db);
        let db = IndexDb::open(&path).unwrap();
        assert_eq!(
            db.missing_embeddings(&cfg).unwrap(),
            vec!["q"],
            "重启后仍保持校验"
        );
    }

    #[test]
    fn stale_embedding_rows_are_ignored_and_recomputed() {
        let tmp = tempfile::tempdir().unwrap();
        let db = IndexDb::open(&tmp.path().join("index.db")).unwrap();
        let cfg = test_cfg();
        db.upsert_question("a/q.md", &sample_doc("q", "求 $x$ 的极限", "c", 1))
            .unwrap();
        let old_hash = embedding_content_hash("求 $x$ 的极限");
        db.set_embedding(
            "q",
            &[1.0, 0.0],
            "embed-test",
            "求极限",
            "求 $x$ 的极限",
            &old_hash,
            crate::embed::CLEAN_VERSION,
            &embedding_config_key(&cfg),
        )
        .unwrap();
        db.conn
            .execute(
                "UPDATE questions SET content = ?1 WHERE id = 'q'",
                params!["求 $z$ 的极限"],
            )
            .unwrap();
        assert_eq!(db.missing_embeddings(&cfg).unwrap(), vec!["q"]);
        assert!(db.get_embedding("q", &cfg).unwrap().is_none());
        assert!(db.all_embeddings(&cfg).unwrap().is_empty());
        db.set_embedding(
            "q",
            &[0.0, 1.0],
            "embed-test",
            "求极限",
            "求 $x$ 的极限",
            &old_hash,
            crate::embed::CLEAN_VERSION,
            &embedding_config_key(&cfg),
        )
        .unwrap();
        assert!(db.get_embedding("q", &cfg).unwrap().is_none());
    }

    #[test]
    fn embedding_config_key_uses_effective_embedding_settings() {
        let mut cfg = test_cfg();
        cfg.embedding_base_url = Some("https://embedding.example/v1".into());
        cfg.embedding_api_key = Some("embedding-key".into());
        cfg.embedding_model = Some("embedding-model".into());
        let key = embedding_config_key(&cfg);
        cfg.base_url = "https://chat.example/v1".into();
        cfg.api_key = "chat-key".into();
        cfg.model = "chat-model".into();
        assert_eq!(embedding_config_key(&cfg), key);
        cfg.embedding_model = Some("other-embedding-model".into());
        assert_ne!(embedding_config_key(&cfg), key);
    }

    #[test]
    fn embeddings_cosine() {
        let tmp = tempfile::tempdir().unwrap();
        let db = IndexDb::open(&tmp.path().join("index.db")).unwrap();
        db.upsert_question("a/question.md", &sample_doc("q1", "x", "c", 1))
            .unwrap();
        let cfg = test_cfg();
        let hash = embedding_content_hash("x");
        db.set_embedding(
            "q1",
            &[1.0f32, 0.0, 0.0],
            "test",
            "求极限",
            "求 $x$ 的极限",
            &hash,
            crate::embed::CLEAN_VERSION,
            &embedding_config_key(&cfg),
        )
        .unwrap();
        let v = db.get_embedding("q1", &cfg).unwrap().unwrap();
        assert!((v[0] - 1.0).abs() < 1e-6);
    }
}
