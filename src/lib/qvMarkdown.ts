/**
 * 题库 Markdown 渲染的 remark 插件显式清单（v0.46.0，改进方案 P1）。
 *
 * 借鉴 AFFiNE gfm.ts 的做法：渲染与导出两侧对照同一张清单，避免
 * 「能预览但导出 LaTeX 丢结构」的静默降级。改这里 = 改前端渲染能力，
 * 记得同步 core/src/export.rs 顶部的 GFM 导出能力矩阵。
 *
 * 前端清单（remark-gfm 一次全带，逐条列出以便与 Rust 侧对账）：
 * | 语法          | 前端渲染 | 导出 LaTeX（Rust md_to_tex）            |
 * |--------------|---------|----------------------------------------|
 * | 表格 |...|        | ✗ 警告（导出警告.txt，计划中）           |
 * | 删除线 ~~x~~ | ✓      | ✗ 警告（计划中）                        |
 * | 任务列表 - [x] | ✓    | ✗ 警告（计划中，拟映射 $\square$）        |
 * | 脚注 [^1]    | ✓      | ✗ 警告（计划中）                        |
 * | 自动链接 <url> | ✓    | ✗ 警告（计划中）                        |
 */
import remarkGfm from "remark-gfm";
import remarkMath from "remark-math";
import { remarkLoosenArrays, remarkQvMathNormalize } from "./remarkQvMathNormalize";

/** 题库正文渲染的固定 remark 插件链（顺序有意义：GFM → math 解析 → math 内容修复 → mdast 层抢救）。 */
export const QV_REMARK_PLUGINS = [
  remarkGfm,
  remarkMath,
  remarkLoosenArrays,
  remarkQvMathNormalize,
];
