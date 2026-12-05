/** 界面外观偏好：Typora 主题 + 主题内配色方案、导航栏紧凑模式。
 * 均存 localStorage（qv.theme / qv.scheme / qv.compactNav），不进题库设置文件。
 * v0.31.0：原 7 套「配色方案」（类 VSCode）全部弃用，改为两级选择：
 * 先选 Typora 主题，再在该主题下选配色。各配色尽量取自 Typora 原主题的真实色板；
 * 同时提供亮/暗两种配色的主题会多出一个「跟随系统」选项。 */

import { isIOS } from "./platform";

export type SchemeKind = "light" | "dark" | "system";

export interface SchemeInfo {
  id: string;
  label: string;
  kind: SchemeKind;
  /** 展示用色板（底色 / 面板 / 点缀色） */
  swatch: [string, string, string];
}

export interface ThemeInfo {
  id: string;
  label: string;
  desc: string;
  schemes: SchemeInfo[];
}

const L = (id: string, label: string, swatch: [string, string, string]): SchemeInfo => ({
  id, label, kind: "light", swatch,
});
const D = (id: string, label: string, swatch: [string, string, string]): SchemeInfo => ({
  id, label, kind: "dark", swatch,
});
/** 同时拥有亮/暗配色的主题追加一个「跟随系统」选项 */
const withSystem = (schemes: SchemeInfo[]): SchemeInfo[] =>
  schemes.some((s) => s.kind === "light") && schemes.some((s) => s.kind === "dark")
    ? [...schemes, { id: "system", label: "跟随系统", kind: "system", swatch: [schemes[0].swatch[0], (schemes.find((s) => s.kind === "dark") ?? schemes[0]).swatch[0], schemes[0].swatch[2]] }]
    : schemes;

export const THEMES: ThemeInfo[] = [
  {
    id: "phycat-neon",
    label: "Phycat-neon",
    desc: "暗夜霓虹 · 物理猫",
    schemes: [
      D("vampire", "吸血鬼", ["#282a36", "#44475a", "#ff5555"]),
      D("radiation", "辐射", ["#1b1d1b", "#333933", "#4cd964"]),
      D("abyss", "深渊", ["#0f111a", "#1f2233", "#00f3ff"]),
    ],
  },
  {
    id: "claudette",
    label: "Claudette",
    desc: "暖纸陶土 · 衬线标题",
    schemes: [L("paper", "纸韵", ["#faf9f5", "#ece9df", "#d97757"])],
  },
  {
    id: "claude-like",
    label: "Claude-Like",
    desc: "克部长文阅读 · Claude 风格",
    schemes: withSystem([
      L("light", "浅色", ["#faf9f5", "#e9e2d8", "#bc6a3a"]),
      L("grey", "莫兰迪灰蓝", ["#e4e7ea", "#d2d7dc", "#b4653a"]),
      D("dark", "深色", ["#26221f", "#3b352f", "#d08a5b"]),
    ]),
  },
  {
    id: "inkwell-blue",
    label: "Inkwell Blue",
    desc: "宽屏技术文档 · 蓝墨",
    schemes: [L("day", "晴蓝", ["#ffffff", "#e2e8f0", "#3b82c4"])],
  },
  {
    id: "sylvan",
    label: "Sylvan",
    desc: "森林绿 · 自然纸感",
    schemes: [L("glade", "林间", ["#f3f6f1", "#dfe8da", "#4a8f5d"])],
  },
  {
    id: "graphite-void",
    label: "Graphite Void",
    desc: "深空石墨 · 冷灰蓝",
    schemes: [D("void", "虚空", ["#17181a", "#2a2d31", "#8fa3b8"])],
  },
  {
    id: "paperglow",
    label: "Paperglow",
    desc: "暖纸赤陶 · 编辑排版",
    schemes: withSystem([
      L("paper", "暖纸", ["#f7f3ec", "#e8e0d3", "#c97b4a"]),
      D("evening", "夜谈", ["#222120", "#3d3936", "#d59567"]),
    ]),
  },
  {
    id: "ivory-flow",
    label: "Ivory Flow",
    desc: "暖白衬线 · 专注长文",
    schemes: [L("ivory", "象牙", ["#F0EDE6", "#E0DACB", "#7393B3"])],
  },
  {
    id: "gruvbox",
    label: "GruvBox",
    desc: "复古暖色 · 经典双模式",
    schemes: withSystem([
      D("dark", "暗色", ["#282828", "#3c3836", "#fabd2f"]),
      L("light", "亮色", ["#fbf1c7", "#ebdbb2", "#b57614"]),
    ]),
  },
  {
    id: "solarized",
    label: "Solarized",
    desc: "精准校准 · 护眼双色",
    schemes: withSystem([
      L("light", "日光", ["#fdf6e3", "#eee8d5", "#268bd2"]),
      D("dark", "夜色", ["#002b36", "#073642", "#268bd2"]),
    ]),
  },
  {
    id: "dropbox",
    label: "Dropbox",
    desc: "Dropbox Paper 风格",
    schemes: [L("paper", "云白", ["#ffffff", "#eef2f8", "#0061ff"])],
  },
  {
    id: "gothic",
    label: "Gothic",
    desc: "Typora 内置 · 暗红点缀",
    schemes: [L("plain", "素白", ["#fcfcfc", "#f0f0f0", "#990000"])],
  },
  {
    id: "whitney",
    label: "Whitney",
    desc: "极简留白 · 灰蓝",
    schemes: [L("clean", "净白", ["#ffffff", "#f0f0f2", "#4a7dbd"])],
  },
  {
    id: "night",
    label: "night",
    desc: "Typora 内置 · 夜间灰蓝",
    schemes: [D("night", "暗夜", ["#363B40", "#474d54", "#6dc1e7"])],
  },
  {
    id: "newsprint",
    label: "newsprint",
    desc: "Typora 内置 · 出版印刷",
    schemes: [L("press", "报纸", ["#f7f4ec", "#e6e0cc", "#a52a2a"])],
  },
  {
    id: "notion",
    label: "Notion",
    desc: "文档工作区 · 紫调（DESIGN.md）",
    schemes: withSystem([
      L("light", "日间", ["#ffffff", "#f6f5f4", "#5645d4"]),
      D("dark", "夜间", ["#0a1530", "#1a2a52", "#6f5fe3"]),
    ]),
  },
];

export const DEFAULT_THEME = "claudette";

const mq = window.matchMedia("(prefers-color-scheme: dark)");

/** 当前主题 id（localStorage 里的旧值如 light/dark/system、旧配色方案 id 一律回退默认主题）。 */
export function getTheme(): string {
  const t = localStorage.getItem("qv.theme");
  return THEMES.some((x) => x.id === t) ? (t as string) : DEFAULT_THEME;
}

export function themeInfo(id?: string): ThemeInfo {
  const t = id ?? getTheme();
  return THEMES.find((x) => x.id === t) ?? THEMES.find((x) => x.id === DEFAULT_THEME)!;
}

/** 当前主题下选中的配色 id（无效值回退到该主题的第一个配色；换主题时由 setTheme 清除）。 */
export function getScheme(): string {
  const th = themeInfo();
  const s = localStorage.getItem("qv.scheme");
  return th.schemes.some((x) => x.id === s) ? (s as string) : th.schemes[0].id;
}

export function schemeInfo(id?: string): SchemeInfo {
  const th = themeInfo();
  const s = id ?? getScheme();
  return th.schemes.find((x) => x.id === s) ?? th.schemes[0];
}

/** 实际生效的配色：「跟随系统」按系统外观解析到主题内的亮/暗配色。 */
export function resolvedScheme(): SchemeInfo {
  const cur = schemeInfo();
  if (cur.kind !== "system") return cur;
  const want: SchemeKind = mq.matches ? "dark" : "light";
  const th = themeInfo();
  return th.schemes.find((x) => x.kind === want) ?? th.schemes[0];
}

/** 当前应实际生效的外观（dark = 暗色配色或「跟随系统」且系统为暗色）。 */
export function resolvedDark(): boolean {
  return resolvedScheme().kind === "dark";
}

export function applyTheme() {
  document.documentElement.dataset.qvPreset = `${getTheme()}-${resolvedScheme().id}`;
  document.documentElement.classList.toggle("dark", resolvedDark());
}

/** 换主题：清除旧配色选择，落到新主题的第一个配色，立即生效。 */
export function setTheme(t: string) {
  localStorage.setItem("qv.theme", t);
  localStorage.removeItem("qv.scheme");
  applyTheme();
  window.dispatchEvent(new Event("qv-appearance"));
}

export function setScheme(s: string) {
  localStorage.setItem("qv.scheme", s);
  applyTheme();
  window.dispatchEvent(new Event("qv-appearance"));
}

export function getCompactNav(): boolean {
  const saved = localStorage.getItem("qv.compactNav");
  // iPad 默认紧凑（只显示图标），省出内容宽度；用户显式关过后尊重 "0"。
  if (saved === null) return isIOS();
  return saved === "1";
}

export function setCompactNav(v: boolean) {
  localStorage.setItem("qv.compactNav", v ? "1" : "0");
  window.dispatchEvent(new Event("qv-appearance"));
}

/** 启动时调用一次：应用主题 + 监听系统外观变化（「跟随系统」配色实时切换）。 */
export function initTheme() {
  applyTheme();
  mq.addEventListener("change", () => {
    if (schemeInfo().kind === "system") applyTheme();
  });
}
