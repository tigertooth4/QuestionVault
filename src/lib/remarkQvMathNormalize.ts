/**
 * remarkQvMathNormalize（v0.46.0，Markdown 渲染改进方案 P0）
 *
 * 原先散在两处的公式补丁收敛后的 mdast 层插件（在 remarkMath 之后运行）：
 *
 * $ 兜底抢救（原 remarkRescueDollarMath 并入）：remark-math 的 $ 配对规则很
 * 严格（定界符 $ 后不能紧跟空格、内部不能有空行等），AI 转写/OCR 的公式踩
 * 一条就整段退回纯文本；这里在纯文本节点里二次扫描：成对单行 `$...$` 且内容
 * 含 LaTeX 命令（\command）的就地提升为 inlineMath；纯价格类文本（$5..$10，
 * 无反斜杠）不碰。
 *
 * 提升时对公式内容套用与 remarkLoosenArrays 相同的内容修复管线
 * （mapTexEnvironments → fixMathNodeValue → loosenArrayRows → fixOcrMathOps），
 * rescued 节点不再遗漏环境映射/内容修复（原 remarkRescueDollarMath 的缺口）。
 *
 * 为什么 \(...\)/\[...\] 不在这里做节点级配平：remark-parse 会把 \( \[ 当
 * 字符转义吞掉反斜杠，mdast 文本节点里根本看不到 `\(`（AFFiNE 能做节点级
 * 判定是因为它的 adapter 直接消费自家文档模型的原始文本）。这两个定界符的
 * 转换留在解析前（qvMath.ts 的 convertParenDelimiters/convertBracketDelimiters，
 * 行级 + 表格单元格边界 / 连续非空行块配平，即改进方案「跨表格单元格不粘合」
 * 要求的等价实现）。
 */
import { visit } from "unist-util-visit";
import { fixMathNodeValue, fixOcrMathOps, loosenArrayRows, mapTexEnvironments } from "./qvMath";

type Part = { type: "text" | "inlineMath"; value: string };

const INLINE_MATH_DATA = { hName: "code", hProperties: { className: ["language-math", "math-inline"] } };

/** 提升的公式内容套用内容修复管线（与 remarkLoosenArrays 一致，trim 掉 OCR 首尾空白）。 */
function normalizeMathValue(inner: string): string {
  return fixOcrMathOps(loosenArrayRows(fixMathNodeValue(mapTexEnvironments(inner)))).trim();
}

/** $ 抢救：单行配对的 $...$ 且含 \command 才提升。 */
function rescueDollar(value: string): Part[] | null {
  const re = /\$([^$\n]+?)\$/g;
  if (!re.test(value)) return null;
  re.lastIndex = 0;
  const parts: Part[] = [];
  let last = 0;
  let any = false;
  let m: RegExpExecArray | null;
  while ((m = re.exec(value)) !== null) {
    const inner = m[1];
    if (!/\\[a-zA-Z]/.test(inner)) continue; // 无 LaTeX 命令：疑似金额，跳过
    if (m.index > last) parts.push({ type: "text", value: value.slice(last, m.index) });
    parts.push({ type: "inlineMath", value: normalizeMathValue(inner) });
    last = m.index + m[0].length;
    any = true;
  }
  if (!any) return null;
  if (last < value.length) parts.push({ type: "text", value: value.slice(last) });
  return parts;
}

export function remarkQvMathNormalize() {
  return (tree: Parameters<typeof visit>[0]) => {
    // 节点级：text 节点内的 $...$ 抢救
    visit(tree, "text", (node, index, parent) => {
      const n = node as { value?: string };
      const p = parent as { children?: unknown[] } | undefined;
      if (typeof n.value !== "string" || !n.value.includes("$") || !p?.children || index == null) return;
      const parts = rescueDollar(n.value);
      if (!parts || parts.length === 0) return;
      p.children.splice(
        index,
        1,
        ...(parts.map((part) => ({
          type: part.type,
          value: part.value,
          ...(part.type === "inlineMath" ? { data: INLINE_MATH_DATA } : {}),
        })) as never[]),
      );
      return index; // 重扫 splice 进来的节点
    });
  };
}

/** remark 插件：对每个 math/inlineMath 节点做内容规范化（须在 remarkMath 之后）。 */
export function remarkLoosenArrays() {
  return (tree: Parameters<typeof visit>[0]) => {
    visit(tree, ["math", "inlineMath"], (node) => {
      const n = node as { value?: string };
      if (typeof n.value === "string") {
        // 先映射不支持的显示环境，再内容修复（段内 $ 拆分、裸命令合并包裹），最后既有规范化
        n.value = fixOcrMathOps(loosenArrayRows(fixMathNodeValue(mapTexEnvironments(n.value))));
      }
    });
  };
}
