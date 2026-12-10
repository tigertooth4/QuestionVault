/**
 * Markdown 渲染改进方案 P0 验收测试：
 * 1. 价格文本不救：$5到$10 无反斜杠命令，保持纯文本；
 * 2. \(...\) 跨表格单元格不粘合（convertParenDelimiters 单元格边界感知），
 *    单元格内正常转换；
 * 3. $ 后空格 + 含命令的公式提升：$ \frac{1}{2} $ → inlineMath；
 * 补充：\[...\] 段落块内配对、跨空行不配对；rescue 公式套用环境映射。
 */
import { describe, it, expect } from "vitest";
import { unified } from "unified";
import remarkParse from "remark-parse";
import remarkGfm from "remark-gfm";
import remarkMath from "remark-math";
import { remarkQvMathNormalize, remarkLoosenArrays } from "./remarkQvMathNormalize";
import { convertParenDelimiters, convertBracketDelimiters } from "./qvMath";

interface MdastNode {
  type: string;
  value?: string;
  children?: MdastNode[];
}

function run(md: string): MdastNode {
  const proc = unified()
    .use(remarkParse)
    .use(remarkGfm)
    .use(remarkMath)
    .use(remarkLoosenArrays)
    .use(remarkQvMathNormalize);
  return proc.runSync(proc.parse(md)) as never as MdastNode;
}

/** 收集树里指定类型的所有节点。 */
function collect(node: MdastNode, type: string, out: MdastNode[] = []): MdastNode[] {
  if (node.type === type) out.push(node);
  for (const c of node.children ?? []) collect(c, type, out);
  return out;
}

/** 收集所有文本内容（text 节点拼接）。 */
function allText(node: MdastNode): string {
  let s = node.type === "text" ? (node.value ?? "") : "";
  for (const c of node.children ?? []) s += allText(c);
  return s;
}

describe("remarkQvMathNormalize（mdast 层 $ 抢救）", () => {
  // 价格防护的直接测试要绕过 remark-math：它能配对的一行内 $...$ 都会被它自己先收走
  // （连 `$ 5 $` 这种带空格的也收，v6 会 trim），rescue 层实际处理的是它吃不下的残留。
  // 这里用合成 mdast 直接验证 rescue 的「无 \command 不提升」规则（v0.10.9 价格防护）。
  it("价格文本不救（合成节点：成对 $...$ 无命令 → 保持文本）", () => {
    const tree = {
      type: "root",
      children: [
        { type: "paragraph", children: [{ type: "text", value: "价格 $5 到 $10 元，不买" }] },
      ],
    };
    remarkQvMathNormalize()(tree as never);
    expect(collect(tree as never, "inlineMath")).toHaveLength(0);
    expect(allText(tree as never)).toContain("$5 到 $10");
  });

  it("合成节点：成对 $...$ 含命令 → 提升为 inlineMath", () => {
    const tree = {
      type: "root",
      children: [
        { type: "paragraph", children: [{ type: "text", value: "设 $ \\frac{1}{2} $ 则" }] },
      ],
    };
    remarkQvMathNormalize()(tree as never);
    const maths = collect(tree as never, "inlineMath");
    expect(maths).toHaveLength(1);
  });

  it("$ 后空格 + 含命令的公式提升", () => {
    const tree = run("设 $ \\frac{1}{2} $ 则成立");
    const maths = collect(tree, "inlineMath");
    expect(maths).toHaveLength(1);
    expect(maths[0].value).toBe("\\frac{1}{2}");
  });

  it("rescue 的公式同样套用环境映射（eqnarray → aligned）", () => {
    const tree = run("方程 $ \\begin{eqnarray} a&=&b \\\\ c&=&d \\end{eqnarray} $ 成立");
    const maths = collect(tree, "inlineMath");
    expect(maths).toHaveLength(1);
    expect(maths[0].value).toContain("aligned");
    expect(maths[0].value).not.toContain("eqnarray");
  });

  it("remark-math 正常解析的公式不受影响（inlineMath 数量不重复）", () => {
    const tree = run("设 $\\alpha$ 与 $\\beta$ 为根");
    expect(collect(tree, "inlineMath")).toHaveLength(2);
  });
});

describe("convertParenDelimiters（行级 + 单元格边界配平）", () => {
  it("同行 \\(...\\) 转换为 $...$", () => {
    expect(convertParenDelimiters("质量 \\( m \\) 单位")).toBe("质量 $ m $ 单位");
  });

  it("跨表格单元格不粘合：各按落单原样保留", () => {
    const row = "| \\(a+b | c\\) |";
    expect(convertParenDelimiters(row)).toBe(row);
  });

  it("同一单元格内跨段落的 \\( \\) 正常转换", () => {
    const row = "| \\(a+b\\) | c |";
    expect(convertParenDelimiters(row)).toBe("| $a+b$ | c |");
  });

  it("行内多处配对全部转换", () => {
    expect(convertParenDelimiters("\\(a\\) 与 \\(b\\)")).toBe("$a$ 与 $b$");
  });
});

describe("convertBracketDelimiters（连续非空行块配平）", () => {
  it("块内 \\[...\\] 转换为 $$ 块", () => {
    const out = convertBracketDelimiters("前\n\\[ x^2 \\]\n后");
    expect(out).toBe("前\n\n$$\nx^2\n$$\n\n后");
  });

  it("跨空行（段落边界）不粘合", () => {
    const md = "\\[ 第一段的\n\n\\] 第二段的";
    expect(convertBracketDelimiters(md)).toBe(md);
  });

  it("同一行两个 \\[...\\] 都转换", () => {
    const out = convertBracketDelimiters("\\[a\\] 与 \\[b\\]");
    expect(out).toContain("$$\na\n$$");
    expect(out).toContain("$$\nb\n$$");
  });
});
