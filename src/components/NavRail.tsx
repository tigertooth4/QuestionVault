import { IconExam, IconImport, IconLibrary, IconPause, IconSettings, IconSwitch } from "./icons";

// v0.33.0：待入库并入导入题目（第二标签页），导航栏只剩三个模块
export type ModuleId = "bank" | "import" | "exam";

export const MODULES: { id: ModuleId; label: string; title: string }[] = [
  { id: "bank", label: "题库管理", title: "浏览 / 维护题库：目录、题目、编辑、Git" },
  { id: "import", label: "导入题目", title: "从 PDF / 图片 / LaTeX 导入新题目（AI 管线），含待入库确认" },
  { id: "exam", label: "智能组卷", title: "组卷工作台 / 试卷管理 / 导出" },
];

/**
 * 左侧功能导航栏：永远不消失，随时切换模块。
 * 紧凑模式（设置中开启）只显示图标；选中模块高亮。
 */
export default function NavRail({
  active,
  onSelect,
  compact,
  importRunning,
  importPaused,
  onOpenSettings,
  onSwitchVault,
}: {
  active: ModuleId;
  onSelect: (m: ModuleId) => void;
  compact: boolean;
  /** 有导入任务在后台运行（显示转圈/暂停标记） */
  importRunning: boolean;
  importPaused: boolean;
  onOpenSettings: () => void;
  onSwitchVault: () => void;
}) {
  return (
    <nav
      className="shrink-0 h-full bg-stone-50/80 border-r border-stone-200/80 flex flex-col py-3 gap-1 overflow-y-auto qv-nosel"
      style={{ width: compact ? 60 : 156 }}
    >
      {MODULES.map((m) => {
        const isActive = active === m.id;
        return (
          <button
            key={m.id}
            onClick={() => onSelect(m.id)}
            title={compact ? `${m.title}（${m.label}）` : m.title}
            className={`relative mx-2 flex items-center gap-2.5 rounded-xl text-sm transition-all ${
              compact ? "justify-center px-0 py-2.5" : "px-3 py-2"
            } ${
              isActive
                ? "bg-stone-800 text-white font-medium shadow-[0_2px_8px_-2px_rgba(0,0,0,0.25)]"
                : "text-stone-500 hover:bg-stone-100 hover:text-stone-800"
            }`}
          >
            <span className="relative shrink-0">
              {m.id === "bank" && <IconLibrary className="w-4.5 h-4.5" />}
              {m.id === "import" && <IconImport className="w-4.5 h-4.5" />}
              {m.id === "exam" && <IconExam className="w-4.5 h-4.5" />}
              {m.id === "import" && importRunning && (
                <span className="absolute -top-1 -right-1">
                  {importPaused ? (
                    <IconPause className="w-3 h-3 text-blue-500" />
                  ) : (
                    <span className="block w-2.5 h-2.5 border-2 border-blue-500 border-t-transparent rounded-full animate-spin" />
                  )}
                </span>
              )}
            </span>
            {!compact && <span className="truncate">{m.label}</span>}
          </button>
        );
      })}
      {/* v0.32.4 题库助手开关移至窗口右缘手柄；v0.33.0 再移到各模块页顶行最右端（App.tsx），导航栏不再放置 */}
      <div className="flex-1" />
      {/* v0.38.4 设置 / 切换题库 从顶栏移到底部，样式与模块项一致；紧凑模式只显示图标 */}
      <div className="mx-2 my-1 border-t border-stone-200/80" />
      <button
        onClick={onOpenSettings}
        title={compact ? "设置（偏好、外观、AI 配置、索引）" : "偏好、外观、AI 配置、索引"}
        className={`mx-2 flex items-center gap-2.5 rounded-xl text-sm text-stone-500 hover:bg-stone-100 hover:text-stone-800 transition-all ${
          compact ? "justify-center px-0 py-2.5" : "px-3 py-2"
        }`}
      >
        <IconSettings className="w-4.5 h-4.5 shrink-0" />
        {!compact && <span className="truncate">设置</span>}
      </button>
      <button
        onClick={onSwitchVault}
        title={compact ? "切换题库（关闭当前题库，打开另一个）" : "关闭当前题库，打开另一个"}
        className={`mx-2 flex items-center gap-2.5 rounded-xl text-sm text-stone-500 hover:bg-stone-100 hover:text-stone-800 transition-all ${
          compact ? "justify-center px-0 py-2.5" : "px-3 py-2"
        }`}
      >
        <IconSwitch className="w-4.5 h-4.5 shrink-0" />
        {!compact && <span className="truncate">切换题库</span>}
      </button>
    </nav>
  );
}
