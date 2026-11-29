import { useRef, useState } from "react";
import { copyTextToSystem } from "../lib/clipboard";

/**
 * v0.38.9 可点击复制的题号（id 前 8 位常显，悬停看完整 id）：
 * 点中即复制完整编号到系统剪贴板，原地短暂显示「已复制」反馈。
 * 点击会 stopPropagation，不会触发所在行的展开/打开等点击行为。
 * v0.42.2 新增 label 前缀（如「#」）与 chip 深色底样式（选中行深色背景上也可读）。
 */
export default function Qid({
  id,
  className = "",
  label,
  chip = false,
}: {
  id: string;
  className?: string;
  /** 前缀文本，如「编号」→ 显示「编号01a1ef49」 */
  label?: string;
  /** 深色底胶囊（浅字深底，浅/深主题与选中行上都清晰） */
  chip?: boolean;
}) {
  const [copied, setCopied] = useState(false);
  const timer = useRef<number | undefined>(undefined);
  const onCopy = async (e: React.MouseEvent) => {
    e.stopPropagation();
    e.preventDefault();
    if (await copyTextToSystem(id)) {
      setCopied(true);
      window.clearTimeout(timer.current);
      timer.current = window.setTimeout(() => setCopied(false), 1200);
    }
  };
  const base = chip
    ? "px-1.5 py-0.5 rounded bg-stone-500 text-stone-100 hover:bg-stone-600 hover:text-white"
    : "hover:text-blue-500";
  return (
    <span
      onClick={onCopy}
      title={`题号 ${id}（点击复制完整编号）`}
      className={`font-mono cursor-pointer transition-colors ${base} ${className}`}
    >
      {copied ? "已复制" : `${label ?? ""}${id.slice(0, 8)}`}
    </span>
  );
}
