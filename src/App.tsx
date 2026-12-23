import { useCallback, useEffect, useRef, useState } from "react";

import { api, onAnswerDone, onAnswerProgress, onAssistantVaultChanged, onEmbedDone, onEmbedProgress, type ExamSpec, type ImageUpload, type OpenResult, type QuestionDoc, type QuestionSummary, type SyncStatusResult, type VaultStats } from "./lib/api";
import { isIOS } from "./lib/platform";
import { ensureImportJobListener, getImportJob, subscribeImportJob, estimateImport, formatDuration, type ImportJob } from "./lib/importJob";
import { getCompactNav, initTheme } from "./lib/theme";
import VaultPicker from "./components/VaultPicker";
import Sidebar, { defaultFilter, type FilterState } from "./components/Sidebar";
import QuestionList from "./components/QuestionList";
import QuestionView from "./components/QuestionView";
import QuestionEditor from "./components/QuestionEditor";
import { IconCloud, IconCloudAlert, IconCloudCheck, IconEdit, IconGitBranch, IconPause, IconRefresh, IconRefreshCw, IconRefreshCwOff, IconSparkles, IconStop } from "./components/icons";
import { cancelSync, getSyncState, initSyncJob, subscribeSync, type SyncJobState } from "./lib/syncJob";
import ImportView from "./components/ImportView";
import InboxView from "./components/InboxView";
import NavRail, { type ModuleId } from "./components/NavRail";
import ComposeWorkspace from "./components/ComposeWorkspace";
import ExamBoard from "./components/ExamBoard";
import ExportView from "./components/ExportView";
import GitDialog from "./components/GitDialog";
import SyncDialog from "./components/SyncDialog";
import AssistantPanel from "./components/AssistantPanel";
import BatchEditDialog from "./components/BatchEditDialog";
import SettingsModal from "./components/SettingsModal";
import ConfirmDialog from "./components/ConfirmDialog";

function loadModule(): ModuleId {
  const m = localStorage.getItem("qv.module");
  // v0.33.0：旧版可能记忆了已并入导入题目的「inbox」模块，归位到 import
  if (m === "inbox") return "import";
  return m === "import" || m === "exam" ? m : "bank";
}

export default function App() {
  const [open, setOpen] = useState<OpenResult | null>(null);
  const [stats, setStats] = useState<VaultStats | null>(null);
  const [filter, setFilter] = useState<FilterState>(defaultFilter);
  const [results, setResults] = useState<QuestionSummary[]>([]);
  /** v0.42.8 真实命中总数（COUNT 不受 LIMIT 影响）；null = 尚未取回 */
  const [resultTotal, setResultTotal] = useState<number | null>(null);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [checked, setChecked] = useState<Set<string>>(new Set());
  /** v0.41.2 待入库列表当前勾选（"batch/question_id" 键），题库助手抽屉发送时快照 */
  const [inboxSel, setInboxSel] = useState<string[]>([]);
  /** v0.41.3 助手写操作后待入库队列刷新令牌（assistant-vault-changed 事件 +1） */
  const [inboxToken, setInboxToken] = useState(0);
  /** 当前模块（左栏导航选中项，记忆在 localStorage） */
  const [module, setModule] = useState<ModuleId>(loadModule);
  const [dialog, setDialog] = useState<null | "settings" | "git" | "sync">(null);
  /** v0.28.0 组卷栏目内标签页：工作台（默认）/ 试卷管理 / 导出（v0.30.6） */
  const [examTab, setExamTab] = useState<"workspace" | "manage" | "export">("workspace");
  /** v0.33.0 导入栏目内标签页：导入（默认）/ 待入库（原独立模块并入） */
  const [importTab, setImportTab] = useState<"import" | "inbox">("import");
  /** v0.30.6 「继续加题」目标卷：带进组卷工作台编辑 */
  const [workspaceTarget, setWorkspaceTarget] = useState<{ exam: ExamSpec; token: number } | null>(null);
  /** v0.30.6 「导出…」目标卷：带进导出页 */
  const [exportTarget, setExportTarget] = useState<{ examId: string; token: number } | null>(null);
  /** 批量修改对话框（作用于勾选题，独立于 dialog 状态以免与内嵌面板互斥） */
  const [batchEditOpen, setBatchEditOpen] = useState(false);
  /** 题目编辑器：新建（可带默认章节）或编辑（携带现有文档） */
  const [editor, setEditor] = useState<
    null | { mode: "create"; chapter: string } | { mode: "edit"; id: string; doc: QuestionDoc }
  >(null);
  const [saving, setSaving] = useState(false);
  const [scanning, setScanning] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  /** 相似题索引进度（embed-progress 事件推送，null = 未在计算） */
  const [embedProg, setEmbedProg] = useState<{ done: number; total: number } | null>(null);
  const [confirmEmbedReset, setConfirmEmbedReset] = useState(false);
  /** 批量生成答案进度（answer-progress 事件推送，null = 未在生成） */
  const [ansProg, setAnsProg] = useState<{ done: number; total: number; message: string } | null>(null);
  /** 批量生成答案完成信号：刷新右侧题目详情（v0.24.2，原先要切换题目才刷新） */
  const [ansToken, setAnsToken] = useState(0);
  /** 试卷变更信号：刷新智能组卷栏目（v0.24.2，原先要切走再切回才刷新） */
  const [examToken, setExamToken] = useState(0);
  const [job, setJob] = useState<ImportJob>(() => getImportJob());
  const [doneDismissed, setDoneDismissed] = useState(false);
  /** 导航栏紧凑模式（设置中切换，经 qv-appearance 事件通知） */
  const [compactNav, setCompactNav] = useState(getCompactNav);
  /** v0.45.0 iPad 版：触屏检测（pointer: coarse）。
   *  触屏下：章节栏常驻分栏、分隔条加宽并常驻可见，
   *  字号整体放大（index.css @media coarse 调 html font-size）。 */
  const [isCoarse, setIsCoarse] = useState(
    () => typeof window !== "undefined" && window.matchMedia?.("(pointer: coarse)").matches === true,
  );
  useEffect(() => {
    const mq = window.matchMedia("(pointer: coarse)");
    const fn = () => setIsCoarse(mq.matches);
    mq.addEventListener?.("change", fn);
    return () => mq.removeEventListener?.("change", fn);
  }, []);
  /** iPad：用户主动点「切换题库」后停在选择页，不被默认题库自动打开逻辑弹回 */
  const [iosPickerForced, setIosPickerForced] = useState(false);
  /** v0.32.2 题库助手抽屉：右侧滑出，不占模块页；开状态记忆在 localStorage */
  const [assistantOpen, setAssistantOpen] = useState(() => localStorage.getItem("qv.assistantOpen") === "1");
  const toggleAssistant = () => {
    setAssistantOpen((prev) => {
      localStorage.setItem("qv.assistantOpen", prev ? "0" : "1");
      return !prev;
    });
  };
  /** v0.48.8 收回助手（悬浮抽屉左缘把手 / 面板头部 X 共用） */
  const closeAssistant = () => {
    localStorage.setItem("qv.assistantOpen", "0");
    setAssistantOpen(false);
  };
  /** v0.33.2 题库助手开关：固定在窗口右缘的独立列（布局最右一列），抽屉开/关都不动，
   * 抽屉从按钮左侧滑出；垂直方向与模块页顶行（标签行 / 工具条）对齐。
   * v0.33.0 曾放在各模块页顶行内、v0.33.1 加负边距贴边——但抽屉一开模块变窄按钮就左移，
   * 用户要求「永远待在右边」，故挪到窗口级固定列。 */
  const assistantBtn = (
    <button
      onClick={toggleAssistant}
      title={assistantOpen ? "收起题库助手（对话保留）" : "题库助手（对话式智能助手，只读模式）"}
      className={`shrink-0 h-[26px] flex items-center gap-1.5 px-2.5 rounded-lg text-xs transition-colors ${
        assistantOpen
          ? "bg-white shadow-sm text-blue-600 font-medium border border-blue-300"
          : "text-stone-500 border border-stone-200/80 hover:text-stone-800 hover:bg-stone-50"
      }`}
    >
      <IconSparkles className="w-3.5 h-3.5" />
      题库助手
    </button>
  );
  const debounce = useRef<ReturnType<typeof setTimeout> | null>(null);
  // 导入中每秒走一次表：迷你进度条的「预计还需」实时刷新
  const [nowTick, setNowTick] = useState(() => Date.now());
  useEffect(() => {
    if (!job.running || job.paused) return;
    const t = setInterval(() => setNowTick(Date.now()), 1000);
    return () => clearInterval(t);
  }, [job.running, job.paused]);
  const jobEta = estimateImport(job, nowTick);

  // 主题（亮色/暗色/跟随系统）初始化：挂 dark class + 监听系统外观变化
  useEffect(() => {
    initTheme();
    const onAppearance = () => setCompactNav(getCompactNav());
    window.addEventListener("qv-appearance", onAppearance);
    return () => window.removeEventListener("qv-appearance", onAppearance);
  }, []);

  // v0.44.3 WebDAV 同步：全局 store（事件只注册一次）+ 顶栏同步按钮状态
  const [sync, setSync] = useState<SyncJobState>(getSyncState);
  /** 同步按钮可用性：服务器/用户名/应用密码都填了才算配置好 */
  const [davReady, setDavReady] = useState(false);
  /** v0.44.5 当前题库与远端的同步状态（打开题库时检查；同步完成后复检） */
  const [syncSt, setSyncSt] = useState<SyncStatusResult | null>(null);
  const refreshDavReady = useCallback(() => {
    api.getSettings()
      .then((s) => setDavReady(!!(s.webdav && s.webdav.server_url.trim() && s.webdav.username.trim() && s.webdav.password.trim())))
      .catch(() => setDavReady(false));
  }, []);
  const refreshSyncStatus = useCallback(() => {
    api.syncStatus().then(setSyncSt).catch((e) => setSyncSt({ state: "error", uploads: 0, downloads: 0, message: `状态检查失败：${e}` }));
  }, []);
  useEffect(() => {
    initSyncJob();
    const unsub = subscribeSync(setSync);
    refreshDavReady();
    return () => { unsub(); };
  }, [refreshDavReady]);

  // 同步结束后复检状态：成功/取消 → 重新比对（取消后尤其重要——断点指纹已落盘，
  // 复检能立刻显示"还剩 N 个待传"，而不是停留在无信息的"已取消"态）；失败 → 云叹号红色态
  useEffect(() => {
    if (!sync.last) return;
    if (sync.last.ok || sync.last.cancelled) refreshSyncStatus();
    else setSyncSt({ state: "error", uploads: 0, downloads: 0, message: `上次同步失败：${sync.last.error ?? ""}` });
  }, [sync.last, refreshSyncStatus]);

  // v0.44.16：「已同步但未确认」= 计划为空但仍有信任指纹（上次同步未完成/取消，
  // 文件靠本地指纹判为已传，远端清单尚未核实）——不得显示实心绿「与远端一致」
  const unverified =
    !sync.running && syncSt?.state === "synced" && (syncSt.trusted ?? 0) > 0;

  /** 顶栏同步按钮：先弹方向选择框，再由对话框启动同步。 */
  const headerSyncStart = () => {
    if (!davReady || sync.running) return;
    setDialog("sync");
  };

  const selectModule = (m: ModuleId) => {
    setModule(m);
    localStorage.setItem("qv.module", m);
  };

  // 三栏宽度（章节侧栏 / 题目列表），可拖拽分隔条调整，记忆在 localStorage
  const loadWidth = (key: string, def: number, min: number, max: number) => {
    const v = Number(localStorage.getItem(key));
    return v >= min && v <= max ? v : def;
  };
  const sideMinW = isCoarse ? 160 : 180;
  const sideMaxW = isCoarse ? 320 : 400;
  const listMinW = isCoarse ? 180 : 240;
  const [sideW, setSideW] = useState(() => loadWidth("qv.sideWidth", isCoarse ? 220 : 240, sideMinW, sideMaxW));
  /** v0.42.7 题库管理三栏中间「题目列表」栏宽。上限不再固定 600：
   * 详情栏最小宽 = 原先有效最小宽（列表拉满 600 时详情所剩宽度）的 50%，
   * 宽屏下右分割线可以继续右移，列表栏更宽。行宽来自 listRowRef 实测。 */
  const listRowRef = useRef<HTMLDivElement>(null);
  /** v0.47.4：栏宽拖拽期间直写对应栏根节点；React 状态只在抬起时提交一次。 */
  const sidePaneRef = useRef<HTMLDivElement | null>(null);
  const listPaneRef = useRef<HTMLDivElement | null>(null);
  const detailMinW = (rowW: number) => Math.max(isCoarse ? 240 : 320, Math.round((rowW - sideW - 600) / 2));
  const listMaxW = (rowW: number) => Math.max(listMinW, rowW - sideW - detailMinW(rowW));
  const [listW, setListW] = useState(() => loadWidth("qv.listWidth", isCoarse ? 320 : 380, listMinW, listMaxW(window.innerWidth)));
  /** v0.32.6 题库助手抽屉宽度（左缘分条拖拽调整）；v0.33.5 最小宽 320 → 224（减 30%） */
  const [asstW, setAsstW] = useState(() => loadWidth("qv.assistantWidth", 400, 224, 760));
  /** v0.48.9 悬浮抽屉高度/上缘偏移记忆：收起再滑出按上次尺寸；null 高度 = 撑满可用区 */
  const [asstOffTop, setAsstOffTop] = useState(() => {
    const v = Number(localStorage.getItem("qv.assistantOffTop"));
    return Number.isFinite(v) ? v : 0;
  });
  const [asstH, setAsstH] = useState<number | null>(() => {
    const v = Number(localStorage.getItem("qv.assistantHeight"));
    return v >= 200 ? v : null;
  });
  const [rowH, setRowH] = useState(() => window.innerHeight);
  /** v0.32.8 抽屉上缘：运行时测量当前模块第一个圆角卡片顶到内容行顶的距离，
   * 让抽屉上缘与左侧圆角矩形齐平（硬编码 px 会随平台字体度量偏差 1–2px） */
  const [asstTop, setAsstTop] = useState(0);
  const contentRowRef = useRef<HTMLDivElement>(null);
  const btnColRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const row = contentRowRef.current;
    if (!row) return;
    const measure = () => {
      const rowTop = row.getBoundingClientRect().top;
      setRowH(row.clientHeight);
      const cards = row.querySelectorAll(".rounded-2xl");
      for (const c of cards) {
        // hidden 模块（display:none）下的卡片没有布局矩形，跳过
        if (c.getClientRects().length === 0) continue;
        setAsstTop(Math.max(0, Math.round(c.getBoundingClientRect().top - rowTop)));
        return;
      }
      setAsstTop(0);
    };
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(row);
    const t = setTimeout(measure, 300); // 模块切换后等一帧布局稳定再复测
    return () => {
      ro.disconnect();
      clearTimeout(t);
    };
    // examTab / importTab 切换会换可见卡片；editor 开合不影响侧栏卡片位置
  }, [module, examTab, importTab, open]);

  /** v0.42.7 窗口变窄（或导航切紧凑/章节栏拖宽）时，已存列表宽可能超过新的动态上限，
   * 在这里钳回合法区间，避免详情栏被挤没。不落盘（用户拖一次即恢复记忆值）。 */
  useEffect(() => {
    const row = listRowRef.current;
    if (!row) return;
    const clamp = () => {
      const max = listMaxW(row.clientWidth);
      if (listW > max) setListW(max);
      else if (listW < listMinW) setListW(listMinW);
    };
    clamp();
    const ro = new ResizeObserver(clamp);
    ro.observe(row);
    return () => ro.disconnect();
  }, [sideW, listW, isCoarse]);

  /** 竖向分隔条拖拽：Pointer 事件同时支持鼠标与 iPad 触控。
      v0.47.4：拖动过程用 rAF 直改栏根节点宽度，不再每 move 都 setState 重渲染整页；
      抬起时才提交 React 状态并落盘，保证后续布局计算仍基于新宽度。 */
  const startColResize = (which: "side" | "list") => (e: React.PointerEvent) => {
    e.preventDefault();
    const startX = e.clientX;
    const startW = which === "side" ? sideW : listW;
    const [min, max] =
      which === "side"
        ? [sideMinW, sideMaxW]
        : [listMinW, listMaxW(listRowRef.current?.clientWidth ?? window.innerWidth)];
    const key = which === "side" ? "qv.sideWidth" : "qv.listWidth";
    const pane = which === "side" ? sidePaneRef.current : listPaneRef.current;
    let lastW = startW;
    let raf = 0;
    const paint = () => {
      raf = 0;
      if (pane) pane.style.width = `${lastW}px`;
    };
    const onMove = (ev: PointerEvent) => {
      lastW = Math.min(max, Math.max(min, startW + (ev.clientX - startX)));
      if (!raf) raf = requestAnimationFrame(paint);
    };
    const onUp = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onUp);
      if (raf) cancelAnimationFrame(raf);
      if (pane) pane.style.width = `${lastW}px`;
      if (which === "side") setSideW(lastW);
      else setListW(lastW);
      localStorage.setItem(key, String(lastW));
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onUp);
  };

  /** v0.32.6 题库助手抽屉左缘分隔条拖拽：向左拖变宽、向右拖变窄（v0.33.5 最小 224 / 最大 760），抬起落盘。
      v0.48.8 改 Pointer 事件：iPad 悬浮抽屉左缘把手同样可拖宽。 */
  const startAsstResize = (e: React.PointerEvent) => {
    if (!assistantOpen) return;
    e.preventDefault();
    const startX = e.clientX;
    const startW = asstW;
    let lastW = startW;
    const onMove = (ev: PointerEvent) => {
      lastW = Math.min(760, Math.max(224, startW + (startX - ev.clientX)));
      setAsstW(lastW);
    };
    const onUp = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onUp);
      localStorage.setItem("qv.assistantWidth", String(lastW));
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onUp);
  };

  /** v0.48.9 悬浮抽屉几何：上缘绝对位置 / 可用高度 / 生效高度（记忆值钳进可用区） */
  const asstTopAbs = Math.min(Math.max(3, asstTop + 5 + asstOffTop), Math.max(3, rowH - 205));
  const asstAutoH = Math.max(200, rowH - asstTopAbs - 5);
  const asstEffH = Math.min(asstH ?? asstAutoH, asstAutoH);

  /** v0.48.9 上/下缘高度把手：下缘拖改高度；上缘拖同时移上缘与改高度；抬起落盘记忆 */
  const startAsstVertResize = (edge: "top" | "bottom") => (e: React.PointerEvent) => {
    if (!assistantOpen) return;
    e.preventDefault();
    const startY = e.clientY;
    const startTop = asstTopAbs;
    const startH = asstEffH;
    let lastTop = startTop;
    let lastH = startH;
    const onMove = (ev: PointerEvent) => {
      const delta = ev.clientY - startY;
      if (edge === "bottom") {
        lastH = Math.min(Math.max(200, startH + delta), rowH - startTop - 5);
        setAsstH(lastH);
      } else {
        lastTop = Math.min(Math.max(3, startTop + delta), rowH - 205);
        lastH = rowH - lastTop - 5;
        setAsstOffTop(lastTop - (asstTop + 5));
        setAsstH(lastH);
      }
    };
    const onUp = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onUp);
      localStorage.setItem("qv.assistantOffTop", String(lastTop - (asstTop + 5)));
      localStorage.setItem("qv.assistantHeight", String(lastH));
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onUp);
  };

  /** 两栏之间的拖拽条：视觉 1px 发丝线；触控热区按 HIG 扩到 44pt（透明、不占布局），
      并在 iPad 上显示可见抓手胶囊提示可拖（同 iPadOS 分屏分隔把手）。 */
  const colHandle = (which: "side" | "list", title: string) => (
    <div className={`${isCoarse ? "w-2" : "w-[3px]"} shrink-0 relative`}>
      <div
        role="separator"
        aria-orientation="vertical"
        aria-label={title}
        onPointerDown={startColResize(which)}
        title={title}
        style={{ touchAction: "none" }}
        className={`group absolute inset-y-0 cursor-col-resize ${
          isCoarse ? "-inset-x-[18px]" : "-inset-x-1"
        }`}
      >
        <div
          className={`absolute inset-y-0 left-1/2 -translate-x-1/2 w-px transition-colors ${
            isCoarse
              ? "bg-stone-300 group-active:bg-blue-500"
              : "bg-stone-200/90 group-hover:bg-blue-400/80 group-active:bg-blue-500"
          }`}
        />
        {isCoarse && (
          <div className="absolute left-1/2 top-1/2 -translate-x-1/2 -translate-y-1/2 w-1 h-10 rounded-full bg-stone-300 group-active:bg-blue-500" />
        )}
      </div>
    </div>
  );

  // 全局导入任务监听（幂等）：后台导入时底部进度条靠它刷新
  useEffect(() => {
    ensureImportJobListener();
    return subscribeImportJob((s) => {
      setJob(s);
      if (s.running) setDoneDismissed(false);
    });
  }, []);

  // 相似题索引（embedding）进度事件：顶栏提示条显示进度
  useEffect(() => {
    let off: (() => void) | undefined;
    void onEmbedProgress((p) => setEmbedProg(p)).then((fn) => {
      off = fn;
    });
    return () => off?.();
  }, []);

  // 批量生成答案进度（后台任务事件推送）
  useEffect(() => {
    let off: (() => void) | undefined;
    void onAnswerProgress((p) => setAnsProg(p)).then((fn) => {
      off = fn;
    });
    return () => off?.();
  }, []);

  // 批量生成答案结束：提示结果并刷新列表/详情
  useEffect(() => {
    let off: (() => void) | undefined;
    void onAnswerDone((d) => {
      setAnsProg(null);
      setNotice(
        d.ok
          ? `答案生成完成：新生成 ${d.generated ?? 0} 题，跳过已有答案 ${d.skipped ?? 0} 题` +
              (d.errors?.length ? `；失败 ${d.errors.length} 题（${d.errors[0]}）` : "")
          : `答案生成失败：${d.error}`,
      );
      setTimeout(() => setNotice(null), 8000);
      refreshStats();
      doSearch(filter);
      setAnsToken((t) => t + 1); // 当前打开的题目详情立即显示新答案
    }).then((fn) => {
      off = fn;
    });
    return () => off?.();
  }, [filter]);

  // 相似题索引后台计算结束：给出最终提示并清空进度条
  useEffect(() => {
    let off: (() => void) | undefined;
    void onEmbedDone((d) => {
      setEmbedProg(null);
      setNotice(
        d.ok
          ? d.count === 0
            ? "所有题目均已有索引"
            : `已为 ${d.count} 道题建立相似索引`
          : `相似索引失败：${d.error}`,
      );
      setTimeout(() => setNotice(null), 6000);
    }).then((fn) => {
      off = fn;
    });
    return () => off?.();
  }, []);

  const refreshStats = useCallback(() => {
    if (!open) return;
    api.vaultStats().then(setStats).catch(() => {});
  }, [open]);

  const doSearch = useCallback((f: FilterState) => {
    const base = {
      chapters: f.chapters,
      qtype: f.qtype,
      difficulty_min: f.difficultyMin,
      difficulty_max: f.difficultyMax,
      has_answer: f.hasAnswer,
      knowledge: f.knowledge,
      source_sel: f.sourceSel,
      has_images: f.hasImages,
      sort: f.sortKey,
      sort_asc: f.sortDir === "asc",
    };
    // v0.42.8 并行取真实命中总数：列表仍只渲染前 500 条，计数走 COUNT 不受 LIMIT 截断，
    // 头部显示「N 题（显示前 500 道）」（与组卷候选池 v0.42.4 同一模式）
    Promise.all([
      api.search(f.query, { ...base, limit: 500 }),
      api.searchCount(f.query, base),
    ])
      .then(([list, total]) => {
        setResults(list);
        setResultTotal(total);
      })
      .catch(() => {
        setResults([]);
        setResultTotal(null);
      });
  }, []);

  // v0.47.3：后端已在 sync-done 前完成增量重扫；这里刷新所有依赖索引的视图。
  // 不只更新顶栏数字，题目列表、搜索和待入库角标也要与磁盘上的新文件一致。
  useEffect(() => {
    if (!sync.last || (!sync.last.ok && !sync.last.cancelled)) return;
    refreshStats();
    doSearch(filter);
    setInboxToken((t) => t + 1);
    setExamToken((t) => t + 1);
  }, [sync.last, refreshStats, doSearch]);

  // v0.34.0 助手写操作完成：题库文件有变动，刷新统计/列表/打开的题与组卷页
  useEffect(() => {
    let off: (() => void) | undefined;
    void onAssistantVaultChanged(() => {
      refreshStats();
      doSearch(filter);
      setAnsToken((t) => t + 1);
      setExamToken((t) => t + 1);
      // v0.41.3 助手也能改写待入库题：队列随之刷新（前端列表来自目录扫描，非索引）
      setInboxToken((t) => t + 1);
    }).then((fn) => {
      off = fn;
    });
    return () => off?.();
  }, [filter, refreshStats, doSearch]);

  // 过滤条件变化（防抖 250ms）
  useEffect(() => {
    if (!open) return;
    if (debounce.current) clearTimeout(debounce.current);
    debounce.current = setTimeout(() => doSearch(filter), 250);
    return () => {
      if (debounce.current) clearTimeout(debounce.current);
    };
  }, [filter, open, doSearch]);

  const handleOpened = (r: OpenResult) => {
    setIosPickerForced(false);
    setOpen(r);
    setStats(r.stats);
    setFilter(defaultFilter);
    setSelectedId(null);
    setChecked(new Set());
    setSyncSt(null); // v0.44.5 打开题库 → 重新检查与远端的同步状态
    doSearch(defaultFilter);
    refreshSyncStatus();
  };

  // v0.45.0 iPad 版：iOS 没有目录浏览 UI，启动/切回时自动打开应用容器默认题库
  const iosAutoOpenBusy = useRef(false);
  useEffect(() => {
    if (open || !isIOS() || iosPickerForced || iosAutoOpenBusy.current) return;
    iosAutoOpenBusy.current = true;
    api.openLastVault()
      .then((r) => {
        if (r) handleOpened(r);
        else iosAutoOpenBusy.current = false; // 尚无题库：停在选择页
      })
      .catch((e) => {
        iosAutoOpenBusy.current = false; // 失败允许重试（如容器目录被占用）
        setNotice(`打开题库失败：${e}`);
        setTimeout(() => setNotice(null), 8000);
      });
  }, [open, iosPickerForced]);

  const rescan = async () => {
    setScanning(true);
    try {
      setStats(await api.rescan());
      doSearch(filter);
    } catch (e) {
      alert(`扫描失败：${e}`);
    } finally {
      setScanning(false);
    }
  };

  const embedAll = async () => {
    if (embedProg) return; // 已在后台计算中
    setEmbedProg({ done: 0, total: 0 });
    setNotice("正在后台计算相似索引…（不影响其他操作）");
    try {
      await api.embedStart(); // 立即返回，计算在后台线程进行
    } catch (e) {
      setEmbedProg(null);
      setNotice(`失败：${e}`);
      setTimeout(() => setNotice(null), 6000);
    }
  };

  const embedResetAll = async () => {
    if (embedProg) return;
    setEmbedProg({ done: 0, total: 0 });
    setNotice("正在清空旧索引并全量重算…（不影响其他操作）");
    try {
      await api.embedReset();
    } catch (e) {
      setEmbedProg(null);
      setNotice(`失败：${e}`);
      setTimeout(() => setNotice(null), 6000);
    }
  };

  const saveCreate = async (doc: QuestionDoc, images?: ImageUpload[]) => {
    setSaving(true);
    try {
      const newId = await api.createQuestion(doc, images);
      setEditor(null);
      refreshStats();
      doSearch(filter);
      setSelectedId(newId);
    } catch (e) {
      alert(`新建失败：${e}`);
    } finally {
      setSaving(false);
    }
  };

  const saveEdit = async (doc: QuestionDoc, images?: ImageUpload[]) => {
    if (!editor || editor.mode !== "edit") return;
    setSaving(true);
    try {
      await api.updateQuestion(editor.id, doc, images);
      setEditor(null);
      refreshStats();
      doSearch(filter);
    } catch (e) {
      alert(`保存失败：${e}`);
    } finally {
      setSaving(false);
    }
  };

  // useCallback 保持引用稳定，列表行才能按 memo 生效（勾选/点选不整表重渲染）
  const toggleCheck = useCallback((id: string) => {
    setChecked((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  }, []);

  if (!open) {
    return <VaultPicker onOpen={handleOpened} />;
  }

  /** 题库维护工具条：新建 / 扫描 / 相似索引 / Git（按逻辑位置放在题库管理内容区顶部） */
  const bankToolbar = (
    // v0.32.8：工具条底改透明，露出主题底色（原来硬编码 bg-white 在纸色主题下是一条白条）
    <div className="shrink-0 flex items-center gap-0.5 px-3 py-1.5 border-b border-stone-200 bg-transparent qv-nosel">
      <button
        onClick={() =>
          setEditor({
            mode: "create",
            chapter: filter.chapters.length === 1 ? filter.chapters[0] : "",
          })
        }
        title="新建题目（手写 Markdown + LaTeX）"
        className="flex items-center gap-1.5 px-2.5 py-1.5 rounded-lg text-xs text-stone-500 border border-stone-200/80 bg-white shadow-sm hover:text-stone-800 hover:bg-stone-50"
      >
        <IconEdit className="w-4 h-4" />
        新建题目
      </button>
      <button
        onClick={rescan}
        disabled={scanning}
        title="重新扫描题库文件夹"
        className="flex items-center gap-1.5 px-2.5 py-1.5 rounded-lg text-xs text-stone-500 border border-stone-200/80 bg-white shadow-sm hover:text-stone-800 hover:bg-stone-50 disabled:opacity-40"
      >
        <IconRefresh className={`w-4 h-4 ${scanning ? "animate-spin" : ""}`} />
        重新扫描
      </button>
      <button
        onClick={embedAll}
        disabled={!!embedProg}
        title="相似题索引（为全部题目计算 embedding，后台运行）"
        className="flex items-center gap-1.5 px-2.5 py-1.5 rounded-lg text-xs text-stone-500 border border-stone-200/80 bg-white shadow-sm hover:text-stone-800 hover:bg-stone-50 disabled:opacity-40"
      >
        <IconSparkles className={`w-4 h-4 ${embedProg ? "animate-pulse" : ""}`} />
        相似题索引
      </button>
      <button
        onClick={() => setConfirmEmbedReset(true)}
        disabled={!!embedProg}
        title="清空全部旧向量并重新计算（更新版本后嵌入规则变化时用一次；全量重算按题量消耗 embedding 调用）"
        className="flex items-center gap-1.5 px-2.5 py-1.5 rounded-lg text-xs text-stone-500 border border-stone-200/80 bg-white shadow-sm hover:text-stone-800 hover:bg-stone-50 disabled:opacity-40"
      >
        <IconRefresh className={`w-4 h-4 ${embedProg ? "animate-spin" : ""}`} />
        重算索引
      </button>
      {confirmEmbedReset && (
        <ConfirmDialog
          title="重算相似索引"
          message="将清空全部旧向量并逐题重新计算嵌入（消耗 embedding API 调用，题目多的话需要一些时间）。确定继续？"
          confirmText="重算"
          onCancel={() => setConfirmEmbedReset(false)}
          onConfirm={() => {
            setConfirmEmbedReset(false);
            embedResetAll();
          }}
        />
      )}
      <button
        onClick={() => setDialog("git")}
        title="版本历史（本地 git：确认入库自动提交、恢复、fork、合并）"
        className="flex items-center gap-1.5 px-2.5 py-1.5 rounded-lg text-xs text-stone-500 border border-stone-200/80 bg-white shadow-sm hover:text-stone-800 hover:bg-stone-50"
      >
        <IconGitBranch className="w-4 h-4" />
        版本历史
      </button>
    </div>
  );

  return (
    <div className="h-full flex flex-col">
      {/* 顶栏：左 = 名称 + 图标；右 = 题库路径、设置、切换题库（毛玻璃质感） */}
      <header className="h-11 shrink-0 bg-white flex items-center px-3 gap-3 border-b border-stone-200/80 shadow-[0_1px_6px_-2px_rgba(0,0,0,0.05)] relative z-10">
        <span className="flex items-center gap-2 shrink-0">
          <span className="w-6 h-6 rounded-lg bg-blue-600 text-white flex items-center justify-center text-[11px] font-bold tracking-tight">
            Qv
          </span>
          <span className="font-medium text-sm">QuestionVault 集题</span>
        </span>
        {isIOS() ? (
          <span className="text-xs text-stone-400 truncate">{open.name}</span>
        ) : (
          <span className="text-xs text-stone-400 truncate" title={open.path}>{open.path}</span>
        )}
        {notice && (
          <span className="text-xs text-amber-500 ml-2 flex items-center gap-2 min-w-0">
            <span className="truncate">{notice}</span>
            {embedProg && embedProg.total > 0 && (
              <span className="flex items-center gap-1.5 shrink-0">
                <span className="w-24 h-1.5 rounded bg-stone-200 overflow-hidden inline-block">
                  <span
                    className="block h-1.5 bg-amber-400 transition-all duration-300"
                    style={{ width: `${Math.min(100, Math.round((embedProg.done / embedProg.total) * 100))}%` }}
                  />
                </span>
                <span>
                  {embedProg.done}/{embedProg.total}
                </span>
              </span>
            )}
          </span>
        )}
        {/* v0.44.3 顶栏右端：同步进度条 + 停止 + 同步按钮（与设置页共用 syncJob store；
            未配置 WebDAV 时显示 refresh-cw-off 且不可点击） */}
        <span className="ml-auto flex items-center gap-2 shrink-0 pl-3">
          {sync.running && (
            <>
              <span
                className="flex items-center gap-1.5"
                title={sync.progress ? `${sync.progress.phase} ${sync.progress.done}/${sync.progress.total}${sync.progress.path ? `　${sync.progress.path}` : ""}` : "正在同步"}
              >
                <span className="w-24 h-1.5 rounded bg-stone-200 overflow-hidden inline-block">
                  <span
                    className="block h-1.5 bg-blue-500 transition-all duration-300"
                    style={{
                      width:
                        sync.progress && sync.progress.total > 0
                          ? `${Math.min(100, Math.round((sync.progress.done / sync.progress.total) * 100))}%`
                          : "40%",
                    }}
                  />
                </span>
                {sync.progress && (
                  <span className="text-[11px] text-stone-400 max-w-[300px] truncate">
                    {sync.progress.phase}
                    {sync.progress.total > 0 && (
                      <span className="tabular-nums"> {sync.progress.done}/{sync.progress.total}</span>
                    )}
                    {sync.progress.path && <span className="text-stone-400/80">　{sync.progress.path}</span>}
                  </span>
                )}
              </span>
              <button
                onClick={() => cancelSync()}
                title="停止同步"
                className="w-6 h-6 rounded-md flex items-center justify-center text-stone-400 border border-stone-200/80 hover:text-red-500 hover:border-red-300"
              >
                <IconStop className="w-3 h-3" />
              </button>
            </>
          )}
          {/* v0.44.15：有待同步内容时，按钮旁直接显示剩余数量（无需悬停） */}
          {!sync.running && syncSt?.state === "pending" && (
            <span
              className="text-[11px] text-amber-600/90 tabular-nums"
              title={`${syncSt.message}（断点续传：已同步过的不会重传）`}
            >
              待传 {syncSt.uploads + syncSt.downloads}
            </span>
          )}
          <button
            onClick={headerSyncStart}
            title={
              !davReady
                ? "尚未配置 WebDAV（设置 → 同步）"
                : sync.running
                  ? "同步中…"
                  : syncSt?.state === "error"
                    ? syncSt.message
                    : unverified
                      ? `${sync.last?.cancelled ? "上次同步已取消。" : "上次同步未完成。"}${
                          syncSt.trusted
                        } 个文件凭本地信任指纹判为已传，但远端清单（${
                          syncSt.remote_count ?? "?"
                        } 个）尚未核实——点同步继续，每日自动校验兜底，或勾选「同步前全量校验远端」立即核实`
                      : syncSt?.state === "synced"
                        ? `与远端一致（远端清单 ${syncSt.remote_count ?? "?"} 个文件）`
                        : syncSt?.state === "pending"
                          ? `${syncSt.message}，点击开始同步`
                          : "立即同步（WebDAV）"
            }
            className={`w-7 h-7 rounded-lg flex items-center justify-center border transition-colors ${
              !davReady
                ? "text-stone-300 border-stone-200/60 cursor-not-allowed"
                : sync.running
                  ? "text-blue-500 border-blue-200 bg-white shadow-sm"
                  : syncSt?.state === "error"
                    ? "text-red-500 border-red-200 bg-white shadow-sm hover:text-red-600 hover:border-red-300"
                    : unverified
                      ? "text-amber-500 border-amber-200 bg-white shadow-sm hover:text-amber-600 hover:border-amber-300"
                      : syncSt?.state === "synced"
                        ? "text-emerald-500 border-stone-200/80 bg-white shadow-sm hover:text-emerald-600 hover:border-emerald-300"
                        : "text-stone-500 border-stone-200/80 bg-white shadow-sm hover:text-blue-600 hover:border-blue-300"
            }`}
          >
            {!davReady ? (
              <IconRefreshCwOff className="w-4 h-4" />
            ) : sync.running ? (
              /* 逆时针旋转：animate-spin 的 keyframes 不变，反转播放方向 */
              <IconRefreshCw className="w-4 h-4 animate-spin [animation-direction:reverse]" />
            ) : syncSt?.state === "error" ? (
              <IconCloudAlert className="w-4 h-4" />
            ) : unverified ? (
              /* v0.44.16：已传未核实 = 琥珀云（不是实心绿），与取消/未完成语义一致 */
              <IconCloud className="w-4 h-4" />
            ) : syncSt?.state === "synced" ? (
              <IconCloudCheck className="w-4 h-4" />
            ) : (
              /* pending 或尚未检查完：云上传（Lucide 无 cloud-backup，用 cloud-upload 表示有待同步） */
              <IconCloud className="w-4 h-4" />
            )}
          </button>
        </span>
        {/* v0.38.4：设置 / 切换题库 移入左侧导航栏底部（NavRail），顶栏只留名称与路径 */}
      </header>

      <div className="flex-1 flex overflow-hidden relative" ref={contentRowRef}>
        {/* 左栏：功能模块导航（永远不消失，随时切换模块） */}
        <NavRail
          active={module}
          onSelect={selectModule}
          compact={compactNav}
          importRunning={job.running}
          importPaused={job.paused}
          onOpenSettings={() => setDialog("settings")}
          onSwitchVault={() =>
            api.closeVault().then(() => {
              // iPad：主动切换题库时停在选择页；再次选中文库后 handleOpened 会清掉该标记。
              setIosPickerForced(true);
              iosAutoOpenBusy.current = false;
              setOpen(null);
            })
          }
        />

        {/* 右栏：内容区 */}
        {/* v0.47.4：题库管理也常驻 DOM、用 hidden 切换显隐（与导入/组卷一致）。
            之前条件渲染会在切模块时卸载整棵题库树（章节树 + 列表 + 详情 + KaTeX），
            切回时重建造成约半秒延迟；常驻后只改 display，状态和滚动位置也得以保留。 */}
        <div className={`flex-1 flex flex-col min-w-0 min-h-0 ${module === "bank" ? "" : "hidden"}`}>
            {bankToolbar}
            {/* v0.26.2：分栏间距 8px → 3px（缩小约 60%），分割线移除（只留隐形拖拽热区） */}
            <div ref={listRowRef} className="flex-1 flex overflow-hidden gap-0 p-[3px] relative">
              <Sidebar
                width={sideW}
                paneRef={sidePaneRef}
                stats={stats ?? { question_count: 0, inbox_count: 0, exam_count: 0, chapters: [], qtypes: [], sources: [] }}
                filter={filter}
                onChange={setFilter}
                onStats={setStats}
                onQuestionsChanged={() => {
                  refreshStats();
                  doSearch(filter);
                }}
                onQuestionsDropped={() => setChecked(new Set())}
              />
              {colHandle("side", "拖拽调整章节栏宽度")}
              <QuestionList
                width={listW}
                paneRef={listPaneRef}
                items={results}
                total={resultTotal}
                selectedId={selectedId}
                checked={checked}
                filter={filter}
                onChange={setFilter}
                onSelect={setSelectedId}
                onToggleCheck={toggleCheck}
                onCheckAll={() => setChecked(new Set(results.map((q) => q.id)))}
                onCheckNone={() => setChecked(new Set())}
                onBatchEdit={() => setBatchEditOpen(true)}
                answerProg={ansProg}
                onGenerateAnswers={async () => {
                  try {
                    await api.generateAnswersStart([...checked]);
                  } catch (e) {
                    setNotice(String(e));
                    setTimeout(() => setNotice(null), 5000);
                  }
                }}
              />
              {colHandle("list", "拖拽调整题目列表宽度")}
              {editor ? (
                <div className="flex-1 min-w-0 rounded-2xl border border-stone-200/80 bg-white shadow-sm overflow-hidden flex flex-col">
                <QuestionEditor
                  title={editor.mode === "create" ? "新建题目" : "编辑题目"}
                  initial={
                    editor.mode === "create"
                      ? { meta: { id: "", chapter: editor.chapter || null }, body: "" }
                      : editor.doc
                  }
                  chapters={(stats ?? null)?.chapters.map((c) => c.chapter) ?? []}
                  qtypes={stats?.qtypes ?? []}
                  saving={saving}
                  onSave={editor.mode === "create" ? saveCreate : saveEdit}
                  onClose={() => setEditor(null)}
                />
                </div>
              ) : (
                <div className="flex-1 min-w-0 rounded-2xl border border-stone-200/80 bg-white shadow-sm overflow-hidden flex flex-col">
                <QuestionView
                  id={selectedId ?? ""}
                  reloadToken={ansToken}
                  onOpenId={setSelectedId}
                  onChanged={refreshStats}
                  onDeleted={() => {
                    setSelectedId(null);
                    refreshStats();
                    doSearch(filter);
                  }}
                  onRequestEdit={(doc) => selectedId && setEditor({ mode: "edit", id: selectedId, doc })}
                />
                </div>
              )}
            </div>
          </div>
        {/* v0.27.2：导入/待入库/组卷三个栏目常驻 DOM、用 hidden 切换显隐——
            之前条件渲染会在切模块时卸载组件，导入页填了一半的路径/书名/目录
            切去题库管理再切回来就被清空，现在切来切去都保留，直到开始导入 */}
        {/* v0.33.0：待入库并入导入题目，作为第二标签页（参考智能组卷的标签栏样式）。
            两个标签页常驻 DOM、hidden 切换——切来切去导入表单与待入库勾选状态都保留 */}
        <div className={`flex-1 flex flex-col min-w-0 min-h-0 ${module === "import" ? "" : "hidden"}`}>
          <div className="flex items-center gap-1 px-3 pt-2">
            <div className="flex bg-stone-100 rounded-lg p-0.5 gap-0.5">
              {(
                [
                  { id: "import", label: "导入" },
                  { id: "inbox", label: "待入库" },
                ] as const
              ).map((t) => (
                <button
                  key={t.id}
                  onClick={() => setImportTab(t.id)}
                  className={`relative px-3 py-1 rounded-md text-xs transition-all ${
                    importTab === t.id
                      ? "bg-white shadow-sm text-stone-800 font-medium"
                      : "text-stone-500 hover:text-stone-700"
                  }`}
                >
                  {t.label}
                  {/* 待入库题数角标（原导航栏角标挪到标签右上角） */}
                  {t.id === "inbox" && (stats?.inbox_count ?? 0) > 0 && (
                    <span className="absolute -top-1.5 -right-1.5 min-w-4 px-0.5 h-4 rounded-full bg-amber-500 text-stone-900 text-[10px] font-semibold leading-4 text-center">
                      {(stats?.inbox_count ?? 0) > 999 ? "999+" : stats?.inbox_count}
                    </span>
                  )}
                </button>
              ))}
            </div>
          </div>
          <div className={`flex-1 min-h-0 min-w-0 flex flex-col ${importTab === "import" ? "" : "hidden"}`}>
            <ImportView
              active={module === "import" && importTab === "import"}
              onVaultChanged={() => {
                refreshStats();
                doSearch(filter);
              }}
            />
          </div>
          <div className={`flex-1 min-h-0 min-w-0 flex flex-col ${importTab === "inbox" ? "" : "hidden"}`}>
            <InboxView
              chapters={(stats ?? null)?.chapters.map((c) => c.chapter) ?? []}
              qtypes={stats?.qtypes ?? []}
              onVaultChanged={() => {
                refreshStats();
                doSearch(filter);
              }}
              onSelectionChange={setInboxSel}
              assistantToken={inboxToken}
            />
          </div>
        </div>
        <div className={`flex-1 flex flex-col min-w-0 min-h-0 ${module === "exam" ? "" : "hidden"}`}>
          {/* v0.28.0：组卷改为「工作台 + 试卷管理」两个标签页，工作台是默认入口 */}
          <div className="flex items-center gap-1 px-3 pt-2">
            <div className="flex bg-stone-100 rounded-lg p-0.5 gap-0.5">
              {(
                [
                  { id: "workspace", label: "组卷工作台" },
                  { id: "manage", label: "试卷管理" },
                  { id: "export", label: "导出" },
                ] as const
              ).map((t) => (
                <button
                  key={t.id}
                  onClick={() => setExamTab(t.id)}
                  className={`px-3 py-1 rounded-md text-xs transition-all ${
                    examTab === t.id
                      ? "bg-white shadow-sm text-stone-800 font-medium"
                      : "text-stone-500 hover:text-stone-700"
                  }`}
                >
                  {t.label}
                </button>
              ))}
            </div>
          </div>
          {/* v0.28.2：两个标签页常驻 DOM、hidden 切换——切到试卷管理再切回来，
              工作台的已选目录/过滤/排序/试卷全部保留（重置按钮在工作台左栏底部） */}
          <div className={`flex-1 flex flex-col min-w-0 min-h-0 ${examTab === "workspace" ? "" : "hidden"}`}>
            <ComposeWorkspace
              stats={stats ?? { question_count: 0, inbox_count: 0, exam_count: 0, chapters: [], qtypes: [], sources: [] }}
              onChanged={refreshStats}
              /* v0.29.0：工作台保存试卷后刷新试卷管理列表并自动切过去，立刻能看到刚存的卷 */
              onSaved={() => {
                refreshStats();
                setExamToken((t) => t + 1);
                setWorkspaceTarget(null);
                setExamTab("manage");
              }}
              /* v0.30.6：从试卷管理「继续加题」进来时载入该卷 */
              editTarget={workspaceTarget}
            />
          </div>
          <div className={`flex-1 flex flex-col min-w-0 min-h-0 ${examTab === "manage" ? "" : "hidden"}`}>
          <ExamBoard
            refreshToken={examToken}
            /* v0.42.5：试卷管理里的直接改动（重命名/保存列表/题目内嵌编辑即存/删除）也要 bump
               examToken——导出页常驻挂载（hidden），只靠挂载时拉取会显示旧的题数与总分 */
            onChanged={() => {
              refreshStats();
              setExamToken((t) => t + 1);
            }}
            /* v0.30.6：继续加题 → 跳回工作台编辑本卷；导出 → 去导出页 */
            onContinueAdd={(exam) => {
              setWorkspaceTarget((prev) => ({ exam, token: (prev?.token ?? 0) + 1 }));
              setExamTab("workspace");
            }}
            onGoExport={(exam) => {
              setExportTarget((prev) => ({ examId: exam.id, token: (prev?.token ?? 0) + 1 }));
              setExamTab("export");
            }}
          />
          </div>
          <div className={`flex-1 flex flex-col min-w-0 min-h-0 ${examTab === "export" ? "" : "hidden"}`}>
            <ExportView target={exportTarget} refreshToken={examToken} />
          </div>
        </div>

        {/* v0.48.9 题库助手悬浮抽屉（桌面 + iPad 统一）：绝对定位覆盖内容、不挤占各栏；
            常驻 DOM 收起不丢对话；上缘 asstTop 与内容卡片顶对齐、底缘留 3px；
            宽度 asstW（上限 78vw）由左缘中部把手拖调；阴影 + 左圆角营造浮起质感 */}
        <div
          // v0.48.9 桌面与 iPad 统一悬浮抽屉：绝对定位覆盖在内容之上，不挤占各栏；
          // 收起时整体平移出右缘（父容器 overflow-hidden 裁掉），对话常驻不丢
          // 外层不能 overflow-hidden：会把内层圆角阴影裁掉（v0.48.9 阴影不圆角的根因）
          className={`absolute right-[4px] z-30 transition-transform duration-300 ease-in-out ${
            assistantOpen ? "translate-x-0" : "translate-x-[calc(100%+10px)] pointer-events-none"
          }`}
          style={{
            // 四缘内缩：右缘离 app 边 4px；上/下缘与高度可拖调并记忆
            top: asstTopAbs,
            height: asstEffH,
            width: `min(${asstW}px, 78vw)`,
          }}
        >
          <div
            className={`relative h-full rounded-2xl border border-stone-200/80 dark:border-stone-700/60 bg-white dark:bg-stone-900 overflow-hidden ${
              // 收起时去掉阴影：否则平移出屏后 48px 模糊仍会在右缘漏出一条影
              assistantOpen
                ? "shadow-[0_0_0_1px_rgba(0,0,0,0.10),0_16px_48px_rgba(0,0,0,0.45)]"
                : "shadow-none"
            }`}
          >
            {/* 左缘中部宽度把手：向左拖变宽、向右拖变窄（Pointer 鼠标/触控通用）；
                收回走面板头部 X / 顶栏开关 */}
            {assistantOpen && (
              <div
                onPointerDown={startAsstResize}
                title="拖拽调整题库助手宽度"
                style={{ touchAction: "none" }}
                className="absolute left-0 top-1/2 -translate-y-1/2 z-10 w-6 h-20 cursor-col-resize flex items-center justify-center"
              >
                <div className="w-1.5 h-16 rounded-full bg-stone-300 dark:bg-stone-600 active:bg-blue-500" />
              </div>
            )}
            {/* v0.48.9 上/下缘中部高度把手：拖拽改高度（上缘同时移位置），尺寸落盘记忆 */}
            {assistantOpen && (
              <div
                onPointerDown={startAsstVertResize("top")}
                title="拖拽调整助手高度 / 上缘位置"
                style={{ touchAction: "none" }}
                className="absolute top-0 left-1/2 -translate-x-1/2 z-10 h-5 w-24 cursor-row-resize flex items-center justify-center"
              >
                <div className="h-1.5 w-16 rounded-full bg-stone-300 dark:bg-stone-600 active:bg-blue-500" />
              </div>
            )}
            {assistantOpen && (
              <div
                onPointerDown={startAsstVertResize("bottom")}
                title="拖拽调整助手高度"
                style={{ touchAction: "none" }}
                className="absolute bottom-0 left-1/2 -translate-x-1/2 z-10 h-5 w-24 cursor-row-resize flex items-center justify-center"
              >
                <div className="h-1.5 w-16 rounded-full bg-stone-300 dark:bg-stone-600 active:bg-blue-500" />
              </div>
            )}
            {/* v0.39.2：把题库管理当前勾选（checked）传给助手，发送时快照可见 */}
            {/* v0.41.2：待入库勾选（inboxSel）同样带给助手 */}
            <AssistantPanel onClose={closeAssistant} selected={[...checked]} inboxSelected={inboxSel} />
          </div>
        </div>

        {/* v0.33.2 题库助手开关列：固定在窗口右缘，抽屉开/关都不动。
            v0.33.4：改为绝对定位浮在布局之上（不占流式位置）——流式 flex 兄弟元素
            永不重叠，v0.33.3 给抽屉加宽只会挤窄内容栏，开关列下方的留白原地不动；
            绝对定位后抽屉（最后一列）才能真正钻到按钮列下方，按钮以下区域全部归抽屉。
            top-[7px] 让按钮与模块页顶行（标签行 / 工具条）纵向对齐，
            right-[3px] 让按钮右缘距窗口右边线 3px；抽屉收起时内容栏用满全宽 */}
        <div ref={btnColRef} className="absolute right-[3px] top-[7px]">
          {assistantBtn}
        </div>
      </div>

      {dialog === "settings" && (
        <SettingsModal
          onClose={() => {
            setDialog(null);
            refreshDavReady(); // v0.44.3 用户可能刚配置/改动了 WebDAV
            refreshSyncStatus(); // v0.44.5 远程目录/凭据变化 → 重新检查同步状态
          }}
          onSaved={(embReset) => {
            // v0.41.0：embedding 配置变化 → 旧向量已被后端清空，提示重算相似索引
            if (embReset) {
              setNotice("已切换 embedding 配置：旧相似索引已自动清空，请点题库管理页工具条的「重算相似索引」重建");
              setTimeout(() => setNotice(null), 10000);
            }
          }}
          currentVaultPath={open?.path ?? null}
          onOpenVault={(result) => {
            handleOpened(result);
            setDialog(null);
          }}
        />
      )}
      {batchEditOpen && (
        <BatchEditDialog
          ids={[...checked]}
          qtypes={stats?.qtypes ?? []}
          onClose={() => setBatchEditOpen(false)}
          onDone={() => {
            refreshStats();
            doSearch(filter);
          }}
        />
      )}
      {dialog === "git" && (
        <GitDialog
          currentPath={open?.path ?? null}
          onClose={() => setDialog(null)}
          onVaultChanged={() => {
            refreshStats();
            doSearch(filter);
          }}
        />
      )}
      {dialog === "sync" && <SyncDialog onClose={() => setDialog(null)} />}

      {/* 后台导入的迷你进度条：不在导入模块时显示在底部，点击调回导入模块 */}
      {(job.running || (job.done && !doneDismissed)) && module !== "import" && (
        <button
          onClick={() => selectModule("import")}
          className="fixed bottom-3 left-1/2 -translate-x-1/2 z-40 flex items-center gap-2 pl-3 pr-2 py-1.5 rounded-full bg-stone-800 text-stone-100 text-xs shadow-md hover:bg-stone-700"
          title="点击切回导入模块"
        >
          {job.running ? (
            <>
              {!job.paused && (
                <span className="inline-block w-2.5 h-2.5 border-2 border-blue-400 border-t-transparent rounded-full animate-spin" />
              )}
              {job.paused && <IconPause className="w-3 h-3 text-blue-300" />}
              <span>
                {job.paused ? "导入已暂停" : `导入中 · ${job.phase}`}
                {!job.paused && job.total > 0 ? ` ${job.current}/${job.total}` : ""}
                {!job.paused && jobEta.remainingSec != null && (
                  <> · 预计还需 {formatDuration(jobEta.remainingSec)}</>
                )}
              </span>
              <span className="w-24 h-1 rounded bg-stone-600 overflow-hidden">
                <span
                  className="block h-1 bg-blue-400 transition-all duration-300"
                  style={{
                    width: `${job.total > 0 ? Math.min(100, Math.round((job.current / job.total) * 100)) : 0}%`,
                  }}
                />
              </span>
            </>
          ) : (
            <>
              <span className={job.cancelled ? "text-amber-400" : job.error ? "text-red-400" : "text-emerald-400"}>
                {job.cancelled ? "⚠" : job.error ? "✕" : "✓"}
              </span>
              <span>
                {job.cancelled
                  ? "导入已中断"
                  : job.error
                    ? "导入失败"
                    : `导入完成：${job.report?.questions ?? 0} 题待确认`}
              </span>
              <span
                className="px-1 rounded-full hover:bg-stone-600"
                onClick={(e) => {
                  e.stopPropagation();
                  setDoneDismissed(true);
                }}
                title="不再提示"
              >
                ✕
              </span>
            </>
          )}
        </button>
      )}
    </div>
  );
}
