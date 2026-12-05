import type { QuestionDoc } from "./api";

/**
 * 轻量解析 question.md 文本（`---\n<yaml>\n---\n\n<body>`）。
 * 供只读预览用（待入库队列、题库详情 embedded 模式）：支持标量字段与
 * `key:` 后跟 `- 项` 的列表字段（knowledge / keywords；Rust render_question
 * 写出的列表项顶格、无缩进，YAML 两种缩进都合法），
 * 解析不出时降级为「空 meta + 原文正文」，绝不丢内容。
 */
export function parseQuestionDoc(text: string): QuestionDoc {
  const m = text.match(/^---\n([\s\S]*?)\n---\n?\n?([\s\S]*)$/);
  if (!m) {
    return { meta: { id: "" }, body: text };
  }
  const yaml = m[1];
  const body = m[2];

  const scalars: Record<string, string> = {};
  const lists: Record<string, string[]> = {};
  const lines = yaml.split("\n");
  let curList: string | null = null;
  for (const line of lines) {
    const lm = line.match(/^(\s*)-\s+(.*)$/);
    if (lm && curList) {
      lists[curList].push(lm[2].trim().replace(/^["']|["']$/g, ""));
      continue;
    }
    const km = line.match(/^([A-Za-z_0-9]+):\s*(.*)$/);
    if (km) {
      const key = km[1];
      const val = km[2].trim();
      if (val === "") {
        curList = key;
        lists[key] = [];
      } else {
        curList = null;
        scalars[key] = val.replace(/^["']|["']$/g, "");
      }
    } else if (line.trim() !== "") {
      curList = null;
    }
  }

  const num = (k: string): number | null => {
    const v = scalars[k];
    return v != null && v !== "" && !Number.isNaN(Number(v)) ? Number(v) : null;
  };
  const bool = (k: string): boolean | undefined => {
    const v = scalars[k];
    return v == null ? undefined : v === "true";
  };
  const str = (k: string): string | null => scalars[k] ?? null;

  return {
    meta: {
      id: str("id") ?? "",
      type: str("type"),
      source: str("source"),
      source_detail: str("source_detail"),
      chapter: str("chapter"),
      knowledge: lists.knowledge ?? [],
      keywords: lists.keywords ?? [],
      difficulty: num("difficulty"),
      score: num("score"),
      has_images: bool("has_images"),
      has_tikz: bool("has_tikz"),
      answer_ai_generated: bool("answer_ai_generated"),
      created: str("created") ?? undefined,
      updated: str("updated") ?? undefined,
    },
    body,
  };
}

/** 把正文切成题干 / 答案两段（`## 答案` 之前为题干）。 */
export function splitStemAnswer(body: string): { stem: string; answer: string | null } {
  const i = body.search(/^##\s*答案\s*$/m);
  return i >= 0
    ? { stem: body.slice(0, i).replace(/\s+$/, ""), answer: body.slice(i) }
    : { stem: body, answer: null };
}

/**
 * v0.30.0 分值字符串求和："6+4"、"5、5"、"8" → 总分；空串/解析不出返回 null。
 * 与 core/src/export.rs 的 score_total 保持一致（导出题头与前端总分显示用）。
 */
export function scoreTotal(s: string | null | undefined): number | null {
  const t = (s ?? "").trim();
  if (!t) return null;
  let sum = 0;
  let any = false;
  for (const part of t.split(/[+，,、／/\s]+/)) {
    const p = part.trim();
    if (!p) continue;
    const n = Number(p);
    if (!Number.isFinite(n)) return null;
    sum += n;
    any = true;
  }
  return any ? sum : null;
}

/** 试卷总分：所有已设定分值求和；一题都没设返回 null。 */
export function examTotal(scores: (string | null | undefined)[] | undefined): number | null {
  if (!scores) return null;
  let sum = 0;
  let any = false;
  for (const s of scores) {
    const v = scoreTotal(s);
    if (v != null) {
      sum += v;
      any = true;
    }
  }
  return any ? sum : null;
}
