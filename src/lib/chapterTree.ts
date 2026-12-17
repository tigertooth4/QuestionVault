/**
 * 章节树共享工具：题库管理侧栏与组卷工作台共用。
 * 从 Sidebar.tsx 抽出（v0.28.0），行为保持不变。
 */

/** 章节树节点。章节名以 "/" 分层，如 多元函数微分学/偏导数。 */
export interface ChapterNode {
  name: string;
  /** 完整路径（= 筛选/范围里的值） */
  full: string;
  /** 含全部子孙的题目数 */
  count: number;
  children: ChapterNode[];
}

/**
 * 解析名称开头的"数值"：阿拉伯数字（123）或中文数字（一~亿，支持 十/百/千 组合，
 * 如 十二、二十、一百零五）。没有数值前缀返回 null。
 * v0.48.7：先剥掉开头的「§/第/章/节」序数标记再解析（与 iPhone 端 QvChapter.swift
 * qvLeadingNumber 规则一致）——否则 localeCompare 按拼音排，"一"(yi) 会落到"五"(wu) 后面。
 */
export function leadingNumber(s: string): number | null {
  let t = s.trim();
  // 剥掉开头 §/第/章/节（Swift 版同款循环）
  while (t.length > 0 && "§第章节".includes(t[0])) t = t.slice(1);
  // 允许 "第N章 / 第N节" 这类前缀；用 [0-9] 而非 \d（与 Swift 版一致，语义明确不含其他数字字符）
  const digits = t.match(/^(?:第)?[0-9]+/);
  if (digits) return parseInt(digits[0].replace(/^第/, ""), 10);
  const zh: Record<string, number> = { 零: 0, 一: 1, 二: 2, 两: 2, 三: 3, 四: 4, 五: 5, 六: 6, 七: 7, 八: 8, 九: 9 };
  const rest = t.startsWith("第") ? t.slice(1) : t;
  let total = 0;
  let section = 0;
  let saw = false;
  for (const ch of rest) {
    if (ch in zh) {
      section += zh[ch];
      saw = true;
    } else if (ch === "十") {
      section = (section || 1) * 10;
      saw = true;
    } else if (ch === "百") {
      section = (section || 1) * 100;
      saw = true;
    } else if (ch === "千") {
      section = (section || 1) * 1000;
      saw = true;
    } else if (ch === "万" || ch === "亿") {
      total = (total + section) * (ch === "万" ? 10000 : 100000000);
      section = 0;
      saw = true;
    } else {
      break;
    }
  }
  return saw ? total + section : null;
}

/**
 * 名称比较：都有数值前缀先比数值（一<二<…<十<十二）；只有一个有数值时有序数的排前面；
 * 都没有数值时按 Unicode 码位序（部首笔画序），不按拼音（v0.48.7，与 iPhone 端 qvCompareName 一致）。
 */
export function compareName(a: string, b: string): number {
  const na = leadingNumber(a);
  const nb = leadingNumber(b);
  if (na !== null && nb !== null && na !== nb) return na - nb;
  if ((na === null) !== (nb === null)) return na !== null ? -1 : 1;
  return a < b ? -1 : a > b ? 1 : 0;
}

export function buildChapterTree(stats: { chapter: string; count: number }[], sortAsc: boolean): ChapterNode[] {
  const roots: ChapterNode[] = [];
  for (const { chapter, count } of stats) {
    const parts = chapter.split("/").filter((p) => p.trim());
    let list = roots;
    let full = "";
    for (const part of parts) {
      full = full ? `${full}/${part}` : part;
      let node = list.find((n) => n.name === part);
      if (!node) {
        node = { name: part, full, count: 0, children: [] };
        list.push(node);
      }
      node.count += count;
      list = node.children;
    }
  }
  const sortTree = (nodes: ChapterNode[]) => {
    nodes.sort((a, b) => {
      const c = compareName(a.name, b.name);
      return sortAsc ? c : -c;
    });
    nodes.forEach((n) => sortTree(n.children));
  };
  sortTree(roots);
  return roots;
}

/** 勾选某节点对应的子树路径（本身 + 全部下级）。 */
export function collectSubtreePaths(node: ChapterNode): string[] {
  const out: string[] = [];
  const walk = (n: ChapterNode) => {
    out.push(n.full);
    n.children.forEach(walk);
  };
  walk(node);
  return out;
}
