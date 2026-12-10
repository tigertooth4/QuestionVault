import type katex from "katex";

/**
 * KaTeX 宏表（v0.46.0 从 Markdown.tsx 的 rehypeKatexQv 配置里抽出）。
 *
 * 背景（v0.24.4 教训）：教材常用的 \diver/\rot/\grad/\bm 不是 KaTeX 内置命令，
 * 缺宏时整段公式渲染成红色 katex-error 源码。这里集中维护映射，渲染器只引用本表。
 *
 * 运维纪律（README 也留了同样说明）：
 * 1. 遇到红色公式，先怀疑「KaTeX 不支持该命令」——用探针验证：
 *      node -e "require('katex').renderToString('\\\\bm{x}')"
 *    （项目 ESM：node --input-type=module -e "import katex from 'katex';
 *      console.log(katex.renderToString('\\\\bm{x}'))"）
 *    探针能渲染 → 不是宏问题，去查公式结构（fixTexFormula）；
 *    探针报 ParseError/undefined control sequence → 在本表加宏映射。
 * 2. 新增宏必须先用上面探针验证「映射后的命令 KaTeX 内置支持」，再合入。
 * 3. 宏的值可以是字符串（展开为另一串命令），不要引用未定义宏。
 */
export const QV_KATEX_MACROS: katex.KatexOptions["macros"] = {
  "\\diver": "\\operatorname{div}",
  "\\rot": "\\operatorname{rot}",
  "\\grad": "\\operatorname{grad}",
  "\\bm": "\\boldsymbol",
};
