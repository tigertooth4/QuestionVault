/**
 * 应用图标库。v0.37.9 起全部统一为 lucide 图标（与 TinyTalk 文件树同款风格，
 * 路径取自 lucide-static v1.70.0，ISC 许可 https://lucide.dev ），
 * 组件名保持不变，drop-in 替换。
 */
const SVG_PROPS = {
  viewBox: "0 0 24 24",
  fill: "none",
  stroke: "currentColor",
  strokeWidth: 2,
  strokeLinecap: "round" as const,
  strokeLinejoin: "round" as const,
};

type IconProps = { className?: string };


/** lucide: library */
export function IconLibrary({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="m16 6 4 14" />
      <path d="M12 6v14" />
      <path d="M8 8v12" />
      <path d="M4 4v16" />
    </svg>
  );
}

/** lucide: import */
export function IconImport({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="M12 3v12" />
      <path d="m8 11 4 4 4-4" />
      <path d="M8 5H4a2 2 0 0 0-2 2v10a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2V7a2 2 0 0 0-2-2h-4" />
    </svg>
  );
}

/** lucide: inbox */
export function IconInbox({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <polyline points="22 12 16 12 14 15 10 15 8 12 2 12" />
      <path d="M5.45 5.11 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.45-6.89A2 2 0 0 0 16.76 4H7.24a2 2 0 0 0-1.79 1.11z" />
    </svg>
  );
}

/** lucide: clipboard-list */
export function IconExam({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <rect width="8" height="4" x="8" y="2" rx="1" ry="1" />
      <path d="M16 4h2a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2h2" />
      <path d="M12 11h4" />
      <path d="M12 16h4" />
      <path d="M8 11h.01" />
      <path d="M8 16h.01" />
    </svg>
  );
}

/** lucide: refresh-cw */
export function IconRefresh({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="M3 12a9 9 0 0 1 9-9 9.75 9.75 0 0 1 6.74 2.74L21 8" />
      <path d="M21 3v5h-5" />
      <path d="M21 12a9 9 0 0 1-9 9 9.75 9.75 0 0 1-6.74-2.74L3 16" />
      <path d="M8 16H3v5" />
    </svg>
  );
}

/** lucide: sparkles */
export function IconSparkles({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="M11.017 2.814a1 1 0 0 1 1.966 0l1.051 5.558a2 2 0 0 0 1.594 1.594l5.558 1.051a1 1 0 0 1 0 1.966l-5.558 1.051a2 2 0 0 0-1.594 1.594l-1.051 5.558a1 1 0 0 1-1.966 0l-1.051-5.558a2 2 0 0 0-1.594-1.594l-5.558-1.051a1 1 0 0 1 0-1.966l5.558-1.051a2 2 0 0 0 1.594-1.594z" />
      <path d="M20 2v4" />
      <path d="M22 4h-4" />
      <circle cx="4" cy="20" r="2" />
    </svg>
  );
}

/** lucide: settings */
export function IconSettings({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="M9.671 4.136a2.34 2.34 0 0 1 4.659 0 2.34 2.34 0 0 0 3.319 1.915 2.34 2.34 0 0 1 2.33 4.033 2.34 2.34 0 0 0 0 3.831 2.34 2.34 0 0 1-2.33 4.033 2.34 2.34 0 0 0-3.319 1.915 2.34 2.34 0 0 1-4.659 0 2.34 2.34 0 0 0-3.32-1.915 2.34 2.34 0 0 1-2.33-4.033 2.34 2.34 0 0 0 0-3.831A2.34 2.34 0 0 1 6.35 6.051a2.34 2.34 0 0 0 3.319-1.915" />
      <circle cx="12" cy="12" r="3" />
    </svg>
  );
}

/** lucide: pencil */
export function IconEdit({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497z" />
      <path d="m15 5 4 4" />
    </svg>
  );
}

/** lucide: picture-in-picture-2 */
export function IconBackground({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="M21 9V6a2 2 0 0 0-2-2H4a2 2 0 0 0-2 2v10c0 1.1.9 2 2 2h4" />
      <rect width="10" height="7" x="12" y="13" rx="2" />
    </svg>
  );
}

/** lucide: pause */
export function IconPause({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <rect x="14" y="3" width="5" height="18" rx="1" />
      <rect x="5" y="3" width="5" height="18" rx="1" />
    </svg>
  );
}

/** lucide: play */
export function IconPlay({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="M5 5a2 2 0 0 1 3.008-1.728l11.997 6.998a2 2 0 0 1 .003 3.458l-12 7A2 2 0 0 1 5 19z" />
    </svg>
  );
}

/** lucide: square */
export function IconStop({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <rect width="18" height="18" x="3" y="3" rx="2" />
    </svg>
  );
}

/** lucide: send */
export function IconSend({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="M14.536 21.686a.5.5 0 0 0 .937-.024l6.5-19a.496.496 0 0 0-.635-.635l-19 6.5a.5.5 0 0 0-.024.937l7.93 3.18a2 2 0 0 1 1.112 1.11z" />
      <path d="m21.854 2.147-10.94 10.939" />
    </svg>
  );
}

/** lucide: arrow-up-a-z */
export function IconSortNameAsc({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="m3 8 4-4 4 4" />
      <path d="M7 4v16" />
      <path d="M20 8h-5" />
      <path d="M15 10V6.5a2.5 2.5 0 0 1 5 0V10" />
      <path d="M15 14h5l-5 6h5" />
    </svg>
  );
}

/** lucide: arrow-down-z-a */
export function IconSortNameDesc({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="m3 16 4 4 4-4" />
      <path d="M7 4v16" />
      <path d="M15 4h5l-5 6h5" />
      <path d="M15 20v-3.5a2.5 2.5 0 0 1 5 0V20" />
      <path d="M20 18h-5" />
    </svg>
  );
}

/** lucide: clock-arrow-up */
export function IconClockAsc({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="M12 6v6l1.56.78" />
      <path d="M13.227 21.925a10 10 0 1 1 8.767-9.588" />
      <path d="m14 18 4-4 4 4" />
      <path d="M18 22v-8" />
    </svg>
  );
}

/** lucide: clock-arrow-down */
export function IconClockDesc({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="M12 6v6l2 1" />
      <path d="M12.337 21.994a10 10 0 1 1 9.588-8.767" />
      <path d="m14 18 4 4 4-4" />
      <path d="M18 14v8" />
    </svg>
  );
}

/** lucide: calendar-arrow-up */
export function IconCalendarAsc({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="m14 17 4-4 4 4" />
      <path d="M16 2v3" />
      <path d="M18 21v-8" />
      <path d="M21 10.343V5a2 2 0 00-2-2H5a2 2 0 00-2 2v14a2 2 0 002 2h9" />
      <path d="M3 9h18" />
      <path d="M8 2v3" />
    </svg>
  );
}

/** lucide: calendar-arrow-down */
export function IconCalendarDesc({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="m14 17 4 4 4-4" />
      <path d="M16 2v3" />
      <path d="M18 13v8" />
      <path d="M21 10.354V5a2 2 0 00-2-2H5a2 2 0 00-2 2v14a2 2 0 002 2h7.343" />
      <path d="M3 9h18" />
      <path d="M8 2v3" />
    </svg>
  );
}

/** lucide: arrow-up-0-1 */
export function IconStarAsc({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="m3 8 4-4 4 4" />
      <path d="M7 4v16" />
      <rect x="15" y="4" width="4" height="6" ry="2" />
      <path d="M17 20v-6h-2" />
      <path d="M15 20h4" />
    </svg>
  );
}

/** lucide: arrow-down-1-0 */
export function IconStarDesc({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="m3 16 4 4 4-4" />
      <path d="M7 20V4" />
      <path d="M17 10V4h-2" />
      <path d="M15 10h4" />
      <rect x="15" y="14" width="4" height="6" ry="2" />
    </svg>
  );
}

/** lucide: arrow-up-a-z */
export function IconSourceAsc({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="m3 8 4-4 4 4" />
      <path d="M7 4v16" />
      <path d="M20 8h-5" />
      <path d="M15 10V6.5a2.5 2.5 0 0 1 5 0V10" />
      <path d="M15 14h5l-5 6h5" />
    </svg>
  );
}

/** lucide: arrow-down-z-a */
export function IconSourceDesc({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="m3 16 4 4 4-4" />
      <path d="M7 4v16" />
      <path d="M15 4h5l-5 6h5" />
      <path d="M15 20v-3.5a2.5 2.5 0 0 1 5 0V20" />
      <path d="M20 18h-5" />
    </svg>
  );
}

/** lucide: arrow-right-left */
export function IconSwitch({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="m16 3 4 4-4 4" />
      <path d="M20 7H4" />
      <path d="m8 21-4-4 4-4" />
      <path d="M4 17h16" />
    </svg>
  );
}

/** lucide: git-branch */
export function IconGitBranch({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="M15 6a9 9 0 0 0-9 9V3" />
      <circle cx="18" cy="6" r="3" />
      <circle cx="6" cy="18" r="3" />
    </svg>
  );
}

/** lucide: cloud-upload（WebDAV 同步） */
export function IconCloud({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="M12 13v8" />
      <path d="M4 14.899A7 7 0 1 1 15.71 8h1.79a4.5 4.5 0 0 1 2.5 8.242" />
      <path d="m8 17 4-4 4 4" />
    </svg>
  );
}

/** lucide: cloud-check（顶栏同步按钮：与远端一致状态） */
export function IconCloudCheck({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="M17.5 19H9a7 7 0 1 1 6.71-9h1.79a4.5 4.5 0 1 1 0 9Z" />
      <path d="m9 14 2 2 4-4" />
    </svg>
  );
}

/** lucide 风格: cloud-alert（顶栏同步按钮：上次同步出错状态，红色显示） */
export function IconCloudAlert({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="M17.5 19H9a7 7 0 1 1 6.71-9h1.79a4.5 4.5 0 1 1 0 9Z" />
      <path d="M12 8v4" />
      <path d="M12 15.5h.01" />
    </svg>
  );
}

/** lucide: refresh-cw（顶栏同步按钮；旋转动画用 Tailwind animate-spin） */
export function IconRefreshCw({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="M21 12a9 9 0 0 0-9-9 9.75 9.75 0 0 0-6.74 2.74L3 8" />
      <path d="M3 3v5h5" />
      <path d="M3 12a9 9 0 0 0 9 9 9.75 9.75 0 0 0 6.74-2.74L21 16" />
      <path d="M16 16h5v5" />
    </svg>
  );
}

/** lucide: refresh-cw-off（未配置 WebDAV 时的同步按钮：refresh-cw + 斜杠） */
export function IconRefreshCwOff({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="M21 12a9 9 0 0 0-9-9 9.75 9.75 0 0 0-6.74 2.74L3 8" />
      <path d="M3 3v5h5" />
      <path d="M3 12a9 9 0 0 0 9 9 9.75 9.75 0 0 0 6.74-2.74L21 16" />
      <path d="M16 16h5v5" />
      <path d="m2 2 20 20" />
    </svg>
  );
}

/** lucide: chevrons-down-up */
export function IconExpandAll({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="m7 20 5-5 5 5" />
      <path d="m7 4 5 5 5-5" />
    </svg>
  );
}

/** lucide: chevrons-up-down */
export function IconCollapseAll({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="m7 15 5 5 5-5" />
      <path d="m7 9 5-5 5 5" />
    </svg>
  );
}

/** lucide: folder-plus */
export function IconFolderPlus({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="M12 10v6" />
      <path d="M9 13h6" />
      <path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z" />
    </svg>
  );
}

/** lucide: check */
export function IconCheck({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="M20 6 9 17l-5-5" />
    </svg>
  );
}

/** lucide: eye */
export function IconEye({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="M2.062 12.348a1 1 0 0 1 0-.696 10.75 10.75 0 0 1 19.876 0 1 1 0 0 1 0 .696 10.75 10.75 0 0 1-19.876 0" />
      <circle cx="12" cy="12" r="3" />
    </svg>
  );
}

/** lucide: trash-2 */
export function IconTrash({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="M10 11v6" />
      <path d="M14 11v6" />
      <path d="M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6" />
      <path d="M3 6h18" />
      <path d="M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2" />
    </svg>
  );
}

/** lucide: x */
export function IconX({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="M18 6 6 18" />
      <path d="m6 6 12 12" />
    </svg>
  );
}

/** lucide: download */
export function IconDownload({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="M12 15V3" />
      <path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4" />
      <path d="m7 10 5 5 5-5" />
    </svg>
  );
}

/** lucide: folder */
export function IconFolder({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z" />
    </svg>
  );
}

/** lucide: save */
export function IconSave({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="M15.2 3a2 2 0 0 1 1.4.6l3.8 3.8a2 2 0 0 1 .6 1.4V19a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z" />
      <path d="M17 21v-7a1 1 0 0 0-1-1H8a1 1 0 0 0-1 1v7" />
      <path d="M7 3v4a1 1 0 0 0 1 1h7" />
    </svg>
  );
}

/** lucide: save-all */
export function IconSaveAs({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="M10 2v3a1 1 0 0 0 1 1h5" />
      <path d="M18 18v-6a1 1 0 0 0-1-1h-6a1 1 0 0 0-1 1v6" />
      <path d="M18 22H4a2 2 0 0 1-2-2V6" />
      <path d="M8 18a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9.172a2 2 0 0 1 1.414.586l2.828 2.828A2 2 0 0 1 22 6.828V16a2 2 0 0 1-2.01 2z" />
    </svg>
  );
}

/** lucide: copy */
export function IconCopy({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <rect width="14" height="14" x="8" y="8" rx="2" ry="2" />
      <path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2" />
    </svg>
  );
}

/** lucide: scissors */
export function IconCut({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <circle cx="6" cy="6" r="3" />
      <path d="M8.12 8.12 12 12" />
      <path d="M20 4 8.12 15.88" />
      <circle cx="6" cy="18" r="3" />
      <path d="M14.8 14.8 20 20" />
    </svg>
  );
}

/** lucide: clipboard-paste */
export function IconPaste({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="M11 14h10" />
      <path d="M16 4h2a2 2 0 0 1 2 2v1.344" />
      <path d="m17 18 4-4-4-4" />
      <path d="M8 4H6a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h12a2 2 0 0 0 1.793-1.113" />
      <rect x="8" y="2" width="8" height="4" rx="1" />
    </svg>
  );
}

/** lucide: text-select */
export function IconSelectAll({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="M14 21h1" />
      <path d="M14 3h1" />
      <path d="M19 3a2 2 0 0 1 2 2" />
      <path d="M21 14v1" />
      <path d="M21 19a2 2 0 0 1-2 2" />
      <path d="M21 9v1" />
      <path d="M3 14v1" />
      <path d="M3 9v1" />
      <path d="M5 21a2 2 0 0 1-2-2" />
      <path d="M5 3a2 2 0 0 0-2 2" />
      <path d="M7 12h10" />
      <path d="M7 16h6" />
      <path d="M7 8h8" />
      <path d="M9 21h1" />
      <path d="M9 3h1" />
    </svg>
  );
}

/** lucide: search */
export function IconSearch({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="m21 21-4.34-4.34" />
      <circle cx="11" cy="11" r="8" />
    </svg>
  );
}

/** lucide: replace */
export function IconReplace({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="M14 4a1 1 0 0 1 1-1" />
      <path d="M15 10a1 1 0 0 1-1-1" />
      <path d="M21 4a1 1 0 0 0-1-1" />
      <path d="M21 9a1 1 0 0 1-1 1" />
      <path d="m3 7 3 3 3-3" />
      <path d="M6 10V5a2 2 0 0 1 2-2h2" />
      <rect x="3" y="14" width="7" height="7" rx="1" />
    </svg>
  );
}

/** lucide: chevron-up */
export function IconChevronUp({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="m18 15-6-6-6 6" />
    </svg>
  );
}

/** lucide: chevron-down */
export function IconChevronDown({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="m6 9 6 6 6-6" />
    </svg>
  );
}

/** lucide: wand-sparkles */
export function IconWand({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="m21.64 3.64-1.28-1.28a1.21 1.21 0 0 0-1.72 0L2.36 18.64a1.21 1.21 0 0 0 0 1.72l1.28 1.28a1.2 1.2 0 0 0 1.72 0L21.64 5.36a1.2 1.2 0 0 0 0-1.72" />
      <path d="m14 7 3 3" />
      <path d="M5 6v4" />
      <path d="M19 14v4" />
      <path d="M10 2v2" />
      <path d="M7 8H3" />
      <path d="M21 16h-4" />
      <path d="M11 3H9" />
    </svg>
  );
}

/** lucide: hammer（编译） */
export function IconHammer({ className }: IconProps) {
  return (
    <svg className={className} aria-hidden {...SVG_PROPS}>
      <path d="M15 12 6.6 20.4a2 2 0 1 1-3-3L12 9" />
      <path d="m18 15 4-4" />
      <path d="m21.5 11.5-1.914-1.914A2 2 0 0 1 19 8.172V7l-2.26-2.26a6 6 0 0 0-4.202-1.756L9 2.96l.92.82A6.18 6.18 0 0 1 12 8.4v1.56l2 2h2.47a2 2 0 0 1 1.414.586L18.5 14.5" />
    </svg>
  );
}
