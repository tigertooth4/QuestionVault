import { useEffect, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import type { UnlistenFn } from "@tauri-apps/api/event";
import { api, type AppSettingsSyncOutcome, type AssistantConfig, type DavTestResult, type LlmConfig, type OcrConfig, type OcrStatus, type OpenResult, type SyncDirection, type WebDavConfig } from "../lib/api";
import { cancelSync, getSyncState, startSync, subscribeSync, type SyncJobState } from "../lib/syncJob";
import { APP_VERSION } from "../lib/version";
import {
  getCompactNav,
  getScheme,
  getTheme,
  setCompactNav,
  setScheme,
  setTheme,
  THEMES,
  themeInfo,
} from "../lib/theme";
import DraggableModal from "./DraggableModal";
import TemplateManagerTab from "./TemplateManagerTab";
import VaultManagerTab from "./VaultManagerTab";
import { IconBackground, IconCloud, IconFolder, IconSearch, IconSend, IconSparkles } from "./icons";

const emptyLlm: LlmConfig = {
  base_url: "https://api.openai.com/v1",
  api_key: "",
  model: "gpt-4o-mini",
  vision_model: "gpt-4o-mini",
  embedding_model: "text-embedding-3-small",
  embedding_base_url: "",
  embedding_api_key: "",
  dedup_drop_threshold: 0.98,
  dedup_flag_threshold: 0.8,
};

/** v0.32.0 智能助手：全部留空 = 沿用「大模型」标签页的配置 */
const emptyAssistant: AssistantConfig = { base_url: "", api_key: "", model: "" };

const emptyWebdav: WebDavConfig = {
  server_url: "https://dav.jianguoyun.com/dav",
  username: "",
  password: "",
  remote_dir: "/QuestionVault",
  sync_git_dir: false,
};

const emptyOcr: OcrConfig = {
  mode: "paddle_cloud",
  cloud_api_url: "",
  cloud_token: "",
  pipeline: "PP-StructureV3",
  python_path: "",
  server_url: "",
  startup_timeout_secs: 600,
};

const OCR_MODES = [
  { value: "paddle_cloud", label: "PaddleOCR 云服务（默认，按页计费 / 限时免费）" },
  { value: "paddle", label: "本地 PaddleOCR（约 3GB 磁盘、纯 CPU、数据不出机）" },
  { value: "vision_llm", label: "视觉大模型" },
];

type TabId = "appearance" | "llm" | "assistant" | "ocr" | "sync" | "vaults" | "templates";

/** v0.40.10 改为 macOS 系统设置式竖排侧栏（图标 + 标签，选中高亮） */
const TABS: { id: TabId; label: string; icon: typeof IconBackground }[] = [
  { id: "appearance", label: "外观", icon: IconBackground },
  { id: "llm", label: "大模型", icon: IconSparkles },
  { id: "assistant", label: "助手", icon: IconSend },
  { id: "ocr", label: "OCR", icon: IconSearch },
  { id: "sync", label: "同步", icon: IconCloud },
  { id: "vaults", label: "题库", icon: IconFolder },
  { id: "templates", label: "模版", icon: IconFolder },
];

export default function SettingsModal({
  onClose,
  onSaved,
  currentVaultPath,
  onOpenVault,
}: {
  onClose: () => void;
  /** embReset = true 表示 embedding 配置变了、旧相似索引已自动清空，需要重算 */
  onSaved: (embReset: boolean) => void;
  currentVaultPath: string | null;
  onOpenVault: (result: OpenResult) => void;
}) {
  const [tab, setTab] = useState<TabId>("appearance");
  const [llm, setLlm] = useState<LlmConfig>(emptyLlm);
  const [assistant, setAssistant] = useState<AssistantConfig>(emptyAssistant);
  const [ocr, setOcr] = useState<OcrConfig>(emptyOcr);
  /** v0.44.0 WebDAV 同步配置 */
  const [webdav, setWebdav] = useState<WebDavConfig>(emptyWebdav);
  /** v0.44.3 运行状态/进度/结果改由全局 syncJob store 共享（顶栏同步按钮同源） */
  const [sync, setSync] = useState<SyncJobState>(getSyncState);
  const [syncMsg, setSyncMsg] = useState<string | null>(null);
  /** settings.json 显式拉取/上传（与题库同步分开） */
  const [settingsSyncBusy, setSettingsSyncBusy] = useState<"pull" | "push" | null>(null);
  const [settingsSyncMsg, setSettingsSyncMsg] = useState<{ ok: boolean; text: string } | null>(null);
  /** v0.44.1 测试连接 + 全量校验 */
  const [testBusy, setTestBusy] = useState(false);
  const [testRes, setTestRes] = useState<DavTestResult | null>(null);
  const [fullCheck, setFullCheck] = useState(false);
  /** 同步方向：merge 双向合并（默认）/ push 以本地为准 / pull 以远端为准 */
  const [direction, setDirection] = useState<SyncDirection>("merge");
  const [previewBusy, setPreviewBusy] = useState(false);
  /** v0.35.1 保存时必须带回，否则会被清空（serde default [] 覆盖） */
  const [customSources, setCustomSources] = useState<string[]>([]);
  /** Python 开关即时保存的反馈提示 */
  const [pythonSaved, setPythonSaved] = useState(false);
  const [testing, setTesting] = useState(false);
  const [testResult, setTestResult] = useState<string | null>(null);
  const [ocrStatus, setOcrStatus] = useState<OcrStatus | null>(null);
  const [ocrBusy, setOcrBusy] = useState(false);
  const [ocrMsg, setOcrMsg] = useState<string | null>(null);
  // 外观：Typora 主题 + 主题内配色、导航栏紧凑模式，均为界面偏好存 localStorage
  const [themeId, setThemeIdState] = useState(getTheme);
  const [schemeId, setSchemeIdState] = useState(getScheme);
  const [compact, setCompact] = useState(getCompactNav);

  const theme = themeInfo(themeId);
  const schemes = theme.schemes;

  useEffect(() => {
    api.getSettings().then((s) => {
      if (s.llm) setLlm({ ...emptyLlm, ...s.llm });
      if (s.assistant) setAssistant({ ...emptyAssistant, ...s.assistant });
      if (s.ocr) setOcr({ ...emptyOcr, ...s.ocr });
      if (s.webdav) setWebdav({ ...emptyWebdav, ...s.webdav });
      if (s.custom_sources) setCustomSources(s.custom_sources);
    }).catch(() => {});
    api.ocrStatus().then(setOcrStatus).catch(() => {});
    // v0.44.3 订阅全局同步状态（事件注册在 App 启动时统一做）
    const unsub = subscribeSync(setSync);
    return () => { unsub(); };
  }, []);

  const save = async () => {
    const embReset = await api.saveSettings({ llm, assistant, ocr, custom_sources: customSources, webdav });
    onSaved(embReset);
    onClose();
  };

  /** 立即同步：先把当前表单里的同步配置落盘，再启动后台同步。
   *  镜像方向（以本地/远端为准）会删除对侧多余文件——先预览数量并让用户确认。 */
  const doSync = async () => {
    setSyncMsg(null);
    try {
      await api.saveSettings({ llm, assistant, ocr, custom_sources: customSources, webdav });
      if (direction !== "merge") {
        setPreviewBusy(true);
        let p;
        try {
          p = await api.syncPreview(direction);
        } finally {
          setPreviewBusy(false);
        }
        const push = direction === "push";
        const del = push ? p.deletes_remote : p.deletes_local;
        const total = push ? p.remote_count : p.local_count;
        if (p.blocked) {
          window.alert(
            `防误删保护：本次将删除 ${del} 个文件，超过${push ? "远端" : "本地"}总数 ${total} 的一半，已阻止。\n请先核对两侧内容（或勾选「同步前全量校验远端」重试），确认无误再改用双向合并。`,
          );
          return;
        }
        const est = fullCheck ? "" : "（按远端清单预估）";
        const lines = push
          ? [
              "以本地为准（镜像上传）：远端将变得与本地完全一致。",
              `上传 ${p.uploads} 个 · 删除远端 ${p.deletes_remote} 个（远端共 ${p.remote_count} 个）· 无变化 ${p.unchanged} 个${est}`,
              "远端多出的文件会被删除，本地不受影响。继续？",
            ]
          : [
              "以远端为准（镜像拉取）：本地将变得与远端完全一致。",
              `下载 ${p.downloads} 个 · 删除本地 ${p.deletes_local} 个（本地共 ${p.local_count} 个）· 无变化 ${p.unchanged} 个${est}`,
              "本地多出的文件会移入 .qb/trash/（可手动恢复），未同步的本地改动会丢失。继续？",
            ];
        if (!window.confirm(lines.join("\n"))) return;
      }
      await startSync(fullCheck, direction);
    } catch (e) {
      setSyncMsg(`同步启动失败：${e}`);
    }
  };

  /** v0.44.1 用当前表单里的同步配置测试连接（不保存、不改远端） */
  const doTest = async () => {
    setTestRes(null);
    setTestBusy(true);
    try {
      setTestRes(await api.syncTest(webdav));
    } catch (e) {
      setTestRes({ ok: false, message: `测试出错：${e}` });
    } finally {
      setTestBusy(false);
    }
  };

  const applyPulledSettings = (next: AppSettingsSyncOutcome["settings"]) => {
    if (next.llm) setLlm({ ...emptyLlm, ...next.llm });
    if (next.assistant) setAssistant({ ...emptyAssistant, ...next.assistant });
    if (next.ocr) setOcr({ ...emptyOcr, ...next.ocr });
    if (next.webdav) setWebdav({ ...emptyWebdav, ...next.webdav });
    setCustomSources(next.custom_sources ?? []);
  };

  /** 从 WebDAV 拉取 settings.json，覆盖本机（设备专属字段由后端保留） */
  const doPullSettings = async () => {
    if (
      !window.confirm(
        "从 WebDAV 拉取设置会覆盖本机当前的大模型、助手、OCR 云端配置和自定义来源，继续？",
      )
    ) {
      return;
    }
    setSettingsSyncBusy("pull");
    setSettingsSyncMsg(null);
    try {
      const r = await api.appSettingsPull(webdav);
      applyPulledSettings(r.settings);
      setSettingsSyncMsg({ ok: true, text: `已从 ${r.remote_path} 拉取并应用设置。` });
      onSaved(r.emb_reset);
    } catch (e) {
      setSettingsSyncMsg({ ok: false, text: `拉取失败：${e}` });
    } finally {
      setSettingsSyncBusy(null);
    }
  };

  /** 用当前表单设置覆盖 WebDAV 上的 settings.json */
  const doPushSettings = async () => {
    if (!window.confirm("上传会用当前设置覆盖 WebDAV 上现有的设置文件，继续？")) return;
    setSettingsSyncBusy("push");
    setSettingsSyncMsg(null);
    try {
      const r = await api.appSettingsPush({ llm, assistant, ocr, custom_sources: customSources, webdav });
      setSettingsSyncMsg({ ok: true, text: `已上传到 ${r.remote_path}。` });
      onSaved(r.emb_reset);
    } catch (e) {
      setSettingsSyncMsg({ ok: false, text: `上传失败：${e}` });
    } finally {
      setSettingsSyncBusy(null);
    }
  };

  const webdavReady = !!webdav.server_url.trim() && !!webdav.username.trim() && !!webdav.password.trim();
  const settingsSyncDisabled = !webdavReady || sync.running || settingsSyncBusy !== null;

  const test = async () => {
    setTesting(true);
    setTestResult(null);
    try {
      const r = await api.testLlm(llm);
      setTestResult(`连接成功：${r}`);
    } catch (e) {
      setTestResult(`连接失败：${e}`);
    } finally {
      setTesting(false);
    }
  };

  const ocrStart = async () => {
    setOcrBusy(true);
    setOcrMsg("正在启动 OCR 服务（首次运行需下载模型，可能需要数分钟）…");
    try {
      const st = await api.ocrStart();
      setOcrStatus(st);
      setOcrMsg(st.error ? `启动失败：${st.error}` : `服务就绪：${st.url}（${st.pipeline ?? ""}）`);
    } catch (e) {
      setOcrMsg(`启动失败：${e}`);
    } finally {
      setOcrBusy(false);
    }
  };

  const ocrTest = async () => {
    const f = await open({ title: "选择测试图片", filters: [{ name: "图片", extensions: ["png", "jpg", "jpeg", "webp"] }] });
    if (!f) return;
    setOcrBusy(true);
    setOcrMsg("正在进行 OCR 测试…");
    try {
      const md = await api.ocrTest(String(f));
      setOcrMsg(`测试成功，转写结果：${md.slice(0, 120)}${md.length > 120 ? "…" : ""}`);
    } catch (e) {
      setOcrMsg(`测试失败：${e}`);
    } finally {
      setOcrBusy(false);
    }
  };

  const input = (
    label: string,
    value: string | null | undefined,
    onChange: (v: string) => void,
    placeholder = "",
    password = false,
  ) => (
    <label className="block">
      <span className="text-xs text-stone-500">{label}</span>
      <input
        type={password ? "password" : "text"}
        value={value ?? ""}
        placeholder={placeholder}
        onChange={(e) => onChange(e.target.value)}
        className="w-full px-3 py-2 border border-stone-300 rounded text-sm font-mono"
      />
    </label>
  );

  return (
    <DraggableModal
      title="设置"
      subtitle={`v${APP_VERSION}`}
      onClose={onClose}
      width={660}
      maxHeight="88vh"
    >
      {/* v0.40.10 macOS 系统设置式构型：左侧竖排标签栏 + 右侧内容区。
          主体固定高度（shrink-0：flex-basis 0% 会覆盖内联 height，不能用 flex-1）
          → 切换标签页对话框总大小不变；内容区各自上下滚屏 */}
      <div className="shrink-0 min-h-0 flex h-[540px]">
        {/* 侧栏 */}
        <nav className="w-40 shrink-0 border-r border-stone-200/80 p-2 space-y-0.5 overflow-y-auto">
          {TABS.map((t) => {
            const Icon = t.icon;
            const active = tab === t.id;
            return (
              <button
                key={t.id}
                onClick={() => setTab(t.id)}
                className={`w-full flex items-center gap-2.5 px-2.5 py-2 rounded-lg text-sm transition-colors ${
                  active
                    ? "bg-stone-800 text-white font-medium"
                    : "text-stone-500 hover:bg-stone-100 hover:text-stone-800"
                }`}
              >
                <Icon className="w-4 h-4 shrink-0" />
                {t.label}
              </button>
            );
          })}
        </nav>

        {/* 内容区：显示不下时上下滚动 */}
        <div className="flex-1 min-w-0 overflow-y-auto px-4 py-4">
        {/* ================= 外观 ================= */}
        {tab === "appearance" && (
          <div className="space-y-5">
            <section className="space-y-2">
              <h3 className="text-sm text-stone-600 font-medium">主题</h3>
              <div className="grid grid-cols-2 gap-2">
                {THEMES.map((t) => {
                  const active = themeId === t.id;
                  const [c1, c2, c3] = t.schemes[0].swatch;
                  return (
                    <button
                      key={t.id}
                      onClick={() => {
                        setThemeIdState(t.id);
                        setSchemeIdState(t.schemes[0].id);
                        setTheme(t.id); // 立即生效（配色落到该主题第一个）
                      }}
                      className={`flex items-center gap-2.5 px-3 py-2 rounded-lg border text-left transition-colors ${
                        active
                          ? "border-blue-500 bg-blue-50/70 ring-1 ring-blue-500"
                          : "border-stone-200 hover:border-stone-300 hover:bg-stone-50"
                      }`}
                    >
                      <span className="flex -space-x-1.5 shrink-0">
                        {[c1, c2, c3].map((c, i) => (
                          <span
                            key={i}
                            className="w-4 h-4 rounded-full border border-white shadow-sm"
                            style={{ backgroundColor: c, zIndex: 3 - i }}
                          />
                        ))}
                      </span>
                      <span className="min-w-0">
                        <span className="block text-sm font-medium truncate">{t.label}</span>
                        <span className="block text-[11px] text-stone-400 truncate">
                          {t.desc} · {t.schemes.length} 款配色
                        </span>
                      </span>
                      {active && <span className="ml-auto text-blue-500 text-xs shrink-0">✓</span>}
                    </button>
                  );
                })}
              </div>
            </section>

            <section className="space-y-2">
              <h3 className="text-sm text-stone-600 font-medium">
                配色 <span className="text-stone-400 font-normal">「{theme.label}」</span>
              </h3>
              <div className="flex items-center gap-2 flex-wrap">
                {schemes.map((s) => {
                  const active = schemeId === s.id;
                  const [c1, c2, c3] = s.swatch;
                  return (
                    <button
                      key={s.id}
                      onClick={() => {
                        setSchemeIdState(s.id);
                        setScheme(s.id); // 立即生效
                      }}
                      className={`flex items-center gap-1.5 pl-1.5 pr-2.5 py-1.5 rounded-full border text-xs transition-colors ${
                        active
                          ? "border-blue-500 bg-blue-50/70 ring-1 ring-blue-500"
                          : "border-stone-200 hover:border-stone-300 hover:bg-stone-50"
                      }`}
                    >
                      <span className="flex -space-x-1 shrink-0">
                        {[c1, c2, c3].map((c, i) => (
                          <span
                            key={i}
                            className="w-3.5 h-3.5 rounded-full border border-white shadow-sm"
                            style={{ backgroundColor: c, zIndex: 3 - i }}
                          />
                        ))}
                      </span>
                      {s.label}
                      <span className="text-stone-400">
                        {s.kind === "light" ? "亮" : s.kind === "dark" ? "暗" : "自动"}
                      </span>
                    </button>
                  );
                })}
              </div>
              <p className="text-[11px] text-stone-400">
                同时提供亮/暗配色的主题可选「跟随系统」，随 macOS 外观实时切换。
              </p>
            </section>

            <section className="space-y-2">
              <h3 className="text-sm text-stone-600 font-medium">布局</h3>
              <label className="flex items-center gap-1.5 text-xs cursor-pointer" title="左栏功能导航只显示图标，不显示文字（悬停可看提示）">
                <input
                  type="checkbox"
                  checked={compact}
                  onChange={(e) => {
                    setCompact(e.target.checked);
                    setCompactNav(e.target.checked);
                  }}
                />
                紧凑模式（左栏只显示图标）
              </label>
            </section>
          </div>
        )}

        {/* ================= 大模型 ================= */}
        {tab === "llm" && (
          <div className="space-y-2">
            <h3 className="text-sm text-stone-600 font-medium">大模型（OpenAI 兼容接口）</h3>
            <p className="text-xs text-stone-400">
              用于题目分段、结构化（知识点/难度/答案）、embedding；「视觉大模型」OCR 模式时还用于图片转写。
            </p>
            {input("Base URL", llm.base_url, (v) => setLlm({ ...llm, base_url: v }), "https://api.openai.com/v1")}
            {input("API Key", llm.api_key, (v) => setLlm({ ...llm, api_key: v }), "sk-...", true)}
            {input("结构化模型", llm.model, (v) => setLlm({ ...llm, model: v }), "如 gpt-4o-mini / deepseek-chat")}
            {input("视觉转写模型", llm.vision_model, (v) => setLlm({ ...llm, vision_model: v }), "需支持图片输入")}
            {input("Embedding 模型", llm.embedding_model, (v) => setLlm({ ...llm, embedding_model: v }), "如 text-embedding-3-small")}
            {input(
              "Embedding 接口地址（可留空）",
              llm.embedding_base_url,
              (v) => setLlm({ ...llm, embedding_base_url: v }),
              "留空 = 用上面的 Base URL；DeepSeek 无 embedding 接口，需另配（如 OpenAI / SiliconFlow）",
            )}
            {input(
              "Embedding API Key（可留空）",
              llm.embedding_api_key,
              (v) => setLlm({ ...llm, embedding_api_key: v }),
              "留空 = 用上面的 API Key",
              true,
            )}
            {/* v0.41.0：换 embedding 配置的后续动作 + 本地免费方案 */}
            <p className="text-xs text-stone-400 leading-relaxed">
              更换 embedding 模型/接口后，旧相似索引会<b>自动清空</b>，保存后按提示点题库管理页的「重算相似索引」重建即可。
              本地免费方案：用 Ollama 跑 <span className="font-mono">bge-m3</span> 后，Embedding 接口地址填{" "}
              <span className="font-mono">http://localhost:11434/v1</span>、Embedding 模型填{" "}
              <span className="font-mono">bge-m3</span>、API Key 随便填。
            </p>
            <div className="grid grid-cols-2 gap-2">
              <label className="block">
                <span className="text-xs text-stone-500">查重·自动丢弃阈值</span>
                <input
                  type="number" min={0.5} max={1} step={0.01}
                  value={llm.dedup_drop_threshold ?? 0.98}
                  onChange={(e) =>
                    setLlm({ ...llm, dedup_drop_threshold: e.target.value === "" ? null : Number(e.target.value) })
                  }
                  className="w-full px-3 py-2 border border-stone-300 rounded text-sm font-mono"
                />
              </label>
              <label className="block">
                <span className="text-xs text-stone-500">查重·疑似标记阈值</span>
                <input
                  type="number" min={0.5} max={1} step={0.01}
                  value={llm.dedup_flag_threshold ?? 0.8}
                  onChange={(e) =>
                    setLlm({ ...llm, dedup_flag_threshold: e.target.value === "" ? null : Number(e.target.value) })
                  }
                  className="w-full px-3 py-2 border border-stone-300 rounded text-sm font-mono"
                />
              </label>
            </div>
            <p className="text-xs text-stone-400">
              导入语义查重：相似度 ≥"自动丢弃"阈值的题直接去除；"疑似标记"~ 丢弃之间进待确认队列标黄签，由人工确认。默认 0.98 / 0.80。
            </p>
            {/* v0.41.1：查重 LLM 终审（LLM-as-a-judge）开关 */}
            <label className="flex items-center gap-2 cursor-pointer">
              <input
                type="checkbox"
                checked={llm.dedup_judge_enabled ?? false}
                onChange={(e) => setLlm({ ...llm, dedup_judge_enabled: e.target.checked })}
              />
              <span className="text-xs text-stone-600">查重 LLM 终审（推荐）</span>
            </label>
            <p className="text-xs text-stone-400 leading-relaxed">
              开启后，导入查重对疑似/丢弃带的候选对请大模型三分类（同题/变体/不同题）：确认同题自动去重、确认不同题摘除标记，变体与低置信照旧留人工；调用失败自动回落阈值判定，不阻断导入。
            </p>
            <div className="flex items-center gap-2">
              <button
                onClick={test}
                disabled={testing || !llm.api_key}
                className="px-3 py-1.5 rounded border border-stone-300 text-xs hover:bg-stone-50 disabled:opacity-50"
              >
                {testing ? "测试中…" : "测试连接"}
              </button>
              {testResult && (
                <span className={`text-xs ${testResult.startsWith("连接成功") ? "text-emerald-600" : "text-red-500"}`}>
                  {testResult}
                </span>
              )}
            </div>
          </div>
        )}

        {/* ================= 智能助手（v0.32.0） ================= */}
        {tab === "assistant" && (
          <div className="space-y-2">
            <h3 className="text-sm text-stone-600 font-medium">题库助手（对话模型）</h3>
            <p className="text-xs text-stone-400">
              左栏「题库助手」的对话模型。全部留空 = 沿用「大模型」标签页的配置；也可单独指定更强的模型（批量改写等复杂任务更稳）。
            </p>
            {input("Base URL（可留空）", assistant.base_url, (v) => setAssistant({ ...assistant, base_url: v }), "留空 = 用大模型配置的 Base URL")}
            {input("API Key（可留空）", assistant.api_key, (v) => setAssistant({ ...assistant, api_key: v }), "留空 = 用大模型配置的 API Key", true)}
            {input("助手模型（可留空）", assistant.model, (v) => setAssistant({ ...assistant, model: v }), "如 deepseek-chat / gpt-4o-mini")}

            <h3 className="text-sm text-stone-600 font-medium pt-2">写权限（v0.34.0）</h3>
            <p className="text-xs text-stone-400">
              助手可修改题库文件（改元数据/正文、移动、重命名、删除、整理图片）。删除类操作永远需要确认。
            </p>
            {/* 权限模式 */}
            <div className="flex items-center gap-2">
              <label className="text-xs text-stone-500 shrink-0 w-24">权限模式</label>
              <select
                value={assistant.write_mode ?? "ask"}
                onChange={(e) => setAssistant({ ...assistant, write_mode: e.target.value })}
                className="flex-1 px-2 py-1.5 rounded border border-stone-300 text-sm bg-white"
              >
                <option value="ask">超量确认（推荐）：小批量直接执行，大批量弹窗确认</option>
                <option value="yolo">全自动（YOLO）：写操作全部直接执行</option>
                <option value="readonly">只读：不开放写工具</option>
              </select>
            </div>
            {/* 免确认阈值（仅 ask 模式） */}
            {(assistant.write_mode ?? "ask") === "ask" && (
              <div className="flex items-center gap-2">
                <label className="text-xs text-stone-500 shrink-0 w-24">免确认上限</label>
                <input
                  type="number"
                  min={1}
                  max={100}
                  value={assistant.write_threshold ?? 5}
                  onChange={(e) => {
                    const n = Math.max(1, Math.min(100, Number(e.target.value) || 5));
                    setAssistant({ ...assistant, write_threshold: n });
                  }}
                  className="w-20 px-2 py-1.5 rounded border border-stone-300 text-sm"
                />
                <span className="text-xs text-stone-400">题：一次写操作影响不超过该题数直接执行</span>
              </div>
            )}
            {/* v0.35.0 Python 脚本执行开关；v0.35.1 改为切换即保存（免确认步「保存」，避免勾了没存） */}
            <label className="flex items-start gap-2 pt-1 cursor-pointer">
              <input
                type="checkbox"
                checked={assistant.python_enabled ?? false}
                onChange={(e) => {
                  const next = { ...assistant, python_enabled: e.target.checked };
                  setAssistant(next);
                  void api
                    .saveSettings({ llm, assistant: next, ocr, custom_sources: customSources, webdav })
                    .then((embReset) => {
                      setPythonSaved(true);
                      setTimeout(() => setPythonSaved(false), 2500);
                      if (embReset) onSaved(true);
                    })
                    .catch(() => {});
                }}
                className="mt-0.5"
              />
              <span className="text-xs text-stone-600 leading-relaxed">
                允许助手生成并执行 <span className="font-mono">run_python</span> 脚本
                <span className="block text-stone-400">
                  脚本在题库根目录下运行（可用 VAULT_ROOT 环境变量），最长 60 秒。ask 模式下执行前会展示脚本全文供你审查；
                  YOLO 模式下自动执行。脚本可任意读写题库文件，请只在信任的模型配置下开启。此项<b>切换即保存生效</b>。
                  {pythonSaved && <b className="text-emerald-600">　✓ 已保存</b>}
                </span>
              </span>
            </label>

            {/* git 记录方式 */}
            <div className="flex items-center gap-2">
              <label className="text-xs text-stone-500 shrink-0 w-24">版本记录</label>
              <select
                value={assistant.git_auto_commit ? "auto" : "ask"}
                onChange={(e) => setAssistant({ ...assistant, git_auto_commit: e.target.value === "auto" })}
                className="flex-1 px-2 py-1.5 rounded border border-stone-300 text-sm bg-white"
              >
                <option value="ask">每次批量操作后询问是否提交（推荐）</option>
                <option value="auto">自动提交：每次写操作后记入 git 历史</option>
              </select>
            </div>
            <div className="flex items-center gap-2">
              <button
                onClick={async () => {
                  setTesting(true);
                  setTestResult(null);
                  const eff: LlmConfig =
                    assistant.base_url.trim() && assistant.api_key.trim() && assistant.model.trim()
                      ? { ...llm, base_url: assistant.base_url, api_key: assistant.api_key, model: assistant.model, vision_model: assistant.model }
                      : llm;
                  try {
                    const r = await api.testLlm(eff);
                    setTestResult(`连接成功：${r}`);
                  } catch (e) {
                    setTestResult(`连接失败：${e}`);
                  } finally {
                    setTesting(false);
                  }
                }}
                disabled={testing || !(assistant.api_key.trim() ? true : llm.api_key)}
                className="px-3 py-1.5 rounded border border-stone-300 text-xs hover:bg-stone-50 disabled:opacity-50"
              >
                {testing ? "测试中…" : "测试连接"}
              </button>
              {testResult && (
                <span className={`text-xs ${testResult.startsWith("连接成功") ? "text-emerald-600" : "text-red-500"}`}>
                  {testResult}
                </span>
              )}
            </div>
            <p className="text-xs text-stone-400">
              写操作完成后可记入 git 版本历史（信息带「助手：」前缀），随时可在「版本历史」里回溯恢复。
            </p>
          </div>
        )}

        {/* ================= OCR ================= */}
        {tab === "ocr" && (
          <div className="space-y-2">
            <h3 className="text-sm text-stone-600 font-medium">OCR 转写</h3>
            <div className="flex gap-2">
              {OCR_MODES.map((m) => (
                <label key={m.value} className="flex items-center gap-1 text-xs cursor-pointer">
                  <input
                    type="radio"
                    name="ocr-mode"
                    checked={ocr.mode === m.value}
                    onChange={() => setOcr({ ...ocr, mode: m.value })}
                  />
                  {m.label}
                </label>
              ))}
            </div>

            {ocr.mode === "paddle_cloud" && (
              <>
                {input("API_URL", ocr.cloud_api_url, (v) => setOcr({ ...ocr, cloud_api_url: v }), "留空即可（自动用官方任务制端点）；自建/企业端点才填，形如 …/api/v2/ocr/jobs")}
                {input("TOKEN", ocr.cloud_token, (v) => setOcr({ ...ocr, cloud_token: v }), "access token", true)}
                <p className="text-xs text-stone-400">
                  官方云服务：整页转写直接输出含公式的 Markdown。按页计费，适合中小批量；大批量可换本地模式。
                </p>
              </>
            )}

            {ocr.mode === "paddle" && (
              <>
                <label className="block">
                  <span className="text-xs text-stone-500">流水线</span>
                  <select
                    value={ocr.pipeline ?? "PP-StructureV3"}
                    onChange={(e) => setOcr({ ...ocr, pipeline: e.target.value })}
                    className="w-full px-3 py-2 border border-stone-300 rounded text-sm"
                  >
                    <option value="PP-StructureV3">PP-StructureV3（版面 + 公式 + 表格）</option>
                    <option value="PaddleOCR-VL">PaddleOCR-VL（多模态大模型，质量更高）</option>
                    <option value="PP-OCRv5">PP-OCRv5（纯文本，最快）</option>
                  </select>
                </label>
                {input("Python 路径（留空用 python3）", ocr.python_path, (v) => setOcr({ ...ocr, python_path: v }), "/usr/bin/python3")}
                {input("外部服务地址（可选，留空自动启动）", ocr.server_url, (v) => setOcr({ ...ocr, server_url: v }), "http://127.0.0.1:端口")}
                <p className="text-xs text-stone-400">
                  本地模式需先在 ocr-server/ 目录执行 <code className="bg-stone-100 px-1">pip install -r requirements.txt</code>。
                  模型首次运行自动下载，之后离线可用。
                </p>
                <div className="flex items-center gap-2 flex-wrap">
                  <button
                    onClick={ocrStart}
                    disabled={ocrBusy}
                    className="px-3 py-1.5 rounded bg-blue-600 text-white text-xs hover:bg-blue-500 disabled:opacity-50"
                  >
                    {ocrBusy ? "处理中…" : "启动服务"}
                  </button>
                  <button
                    onClick={async () => { await api.ocrStop(); setOcrStatus(await api.ocrStatus().catch(() => null)); setOcrMsg("服务已停止"); }}
                    className="px-3 py-1.5 rounded border border-stone-300 text-xs hover:bg-stone-50"
                  >
                    停止
                  </button>
                  <button
                    onClick={ocrTest}
                    disabled={ocrBusy}
                    className="px-3 py-1.5 rounded border border-stone-300 text-xs hover:bg-stone-50 disabled:opacity-50"
                  >
                    测试（选图片）
                  </button>
                  {ocrStatus?.ready && (
                    <span className="text-xs text-emerald-600">运行中：{ocrStatus.url}</span>
                  )}
                </div>
                {ocrMsg && <p className="text-xs text-stone-500 bg-stone-50 rounded p-2">{ocrMsg}</p>}
              </>
            )}

            {ocr.mode === "vision_llm" && (
              <p className="text-xs text-stone-400">
                使用「大模型」标签页配置的视觉大模型逐页转写。简单但按图片计费，大批量导入建议用 PaddleOCR。
              </p>
            )}
          </div>
        )}

        {/* ================= 同步（v0.44.0 WebDAV，桌面与 iPad 共用引擎） ================= */}
        {tab === "sync" && (
          <div className="space-y-2">
            <h3 className="text-sm text-stone-600 font-medium">WebDAV 同步（坚果云等）</h3>
            {input("服务器地址", webdav.server_url, (v) => setWebdav({ ...webdav, server_url: v }), "https://dav.jianguoyun.com/dav")}
            {input("用户名", webdav.username, (v) => setWebdav({ ...webdav, username: v }), "坚果云账号邮箱")}
            {input("密码（应用密码）", webdav.password, (v) => setWebdav({ ...webdav, password: v }), "网页版 → 账号 → 安全选项 → 应用密码", true)}
            {input("远程目录", webdav.remote_dir, (v) => setWebdav({ ...webdav, remote_dir: v }), "/QuestionVault")}
            <div className="flex items-center gap-2">
              <button
                onClick={doTest}
                disabled={testBusy || sync.running || !webdav.server_url.trim()}
                className="px-3 py-1.5 rounded border border-stone-300 text-xs hover:bg-stone-50 disabled:opacity-50"
              >
                {testBusy ? "测试中…" : "测试连接"}
              </button>
              {testRes && (
                <span className={`text-xs ${testRes.ok ? "text-emerald-600" : "text-red-500"}`}>
                  {testRes.message}
                </span>
              )}
            </div>

            <div className="space-y-1">
              <span className="text-xs text-stone-600">同步方向</span>
              <div className="flex items-center gap-1 flex-wrap">
                {([
                  ["merge", "双向合并"],
                  ["push", "以本地为准"],
                  ["pull", "以远端为准"],
                ] as [SyncDirection, string][]).map(([d, label]) => (
                  <button
                    key={d}
                    onClick={() => setDirection(d)}
                    disabled={sync.running}
                    className={`px-2.5 py-1 rounded border text-xs disabled:opacity-50 ${
                      direction === d
                        ? "border-blue-600 bg-blue-50 text-blue-700"
                        : "border-stone-300 hover:bg-stone-50"
                    }`}
                  >
                    {label}
                  </button>
                ))}
              </div>
              <p className="text-xs text-stone-400">
                {direction === "merge" &&
                  "双向合并（默认）：按修改时间新者胜，两端都改过的文件双份保留；删除不传播——本地删掉的题目下次同步仍会被拉回。想让删除生效请用下面两个镜像方向。"}
                {direction === "push" &&
                  "以本地为准：把本地改动全部上传，并删除远端多出的文件（本地删过的题目由此在云端消失）。适合「本地是权威版本」的场景。"}
                {direction === "pull" &&
                  "以远端为准：把远端内容全部拉下，并删除本地多出的文件（移入 .qb/trash/ 可恢复）。适合「回退本地改动」或「新设备对齐云端」。"}
                {direction !== "merge" &&
                  " 镜像方向会先预览删除数量并请你确认；删除超过对侧文件总数 50% 时自动中止。"}
              </p>
            </div>

            <label className="flex items-center gap-2 text-xs cursor-pointer">
              <input
                type="checkbox"
                checked={fullCheck}
                onChange={(e) => setFullCheck(e.target.checked)}
              />
              同步前全量校验远端（慢、请求量大；平时用远端清单快速同步即可）
            </label>
            <label className="flex items-center gap-2 text-xs cursor-pointer">
              <input
                type="checkbox"
                checked={!!webdav.sync_git_dir}
                onChange={(e) => setWebdav({ ...webdav, sync_git_dir: e.target.checked })}
              />
              同步 .git 目录（默认关闭：git 历史体积大，iPad 版无版本历史）
            </label>
            <p className="text-xs text-stone-400">
              首次全量上传可能较大（题库含图片时几百 MB，注意服务商流量限制）。同步期间请勿同时编辑题目。
              双向合并时两端都改过的文件双份保留（远端副本存为 *.qvconflict-时间戳，本地副本在 .qb/conflicts/ 下）。
              `.qb/` 索引与锁文件不参与同步。每个题库同步为「远程目录」下的同名子文件夹（如 /QuestionVault/Test）；远程目录不要包含地址里的 /dav。
              题库同步只处理题目文件，不会读取或改动 settings.json；应用设置请用下方「拉取/上传」按钮单独同步。
            </p>
            <div className="flex items-center gap-2 flex-wrap">
              <button
                onClick={doSync}
                disabled={sync.running || previewBusy}
                className="px-3 py-1.5 rounded bg-blue-600 text-white text-xs hover:bg-blue-500 disabled:opacity-50"
              >
                {sync.running ? "同步中…" : previewBusy ? "预览中…" : "立即同步"}
              </button>
              {sync.running && (
                <button
                  onClick={() => cancelSync()}
                  className="px-3 py-1.5 rounded border border-stone-300 text-xs hover:bg-stone-50"
                >
                  取消
                </button>
              )}
            </div>
            {sync.progress && (
              <p className="text-xs text-stone-500 bg-stone-50 rounded p-2">
                {sync.progress.phase} {sync.progress.done}/{sync.progress.total}
                {sync.progress.path && <>　{sync.progress.path}</>}
              </p>
            )}
            {sync.last && (
              <div className="text-xs bg-stone-50 rounded p-2 space-y-1">
                {sync.last.ok ? (
                  <p className="text-emerald-600">
                    同步完成{sync.last.auto_check ? "（含每日自动校验）" : ""}：上传 {sync.last.uploaded ?? 0} · 下载 {sync.last.downloaded ?? 0} · 无变化 {sync.last.unchanged ?? 0}
                    {!!sync.last.deleted_remote && <> · 删除远端 {sync.last.deleted_remote}</>}
                    {!!sync.last.deleted_local && <> · 删除本地 {sync.last.deleted_local}（在 .qb/trash/）</>}
                  </p>
                ) : (
                  <p className="text-red-600">{sync.last.cancelled ? "已取消" : `同步失败：${sync.last.error}`}</p>
                )}
                {!!sync.last.conflicts?.length && (
                  <p className="text-amber-600">
                    {sync.last.conflicts.length} 个冲突已双份保留：{sync.last.conflicts.slice(0, 5).join("、")}
                    {sync.last.conflicts.length > 5 && " …"}
                  </p>
                )}
                {/* v0.44.17：标记已传却远端缺失的告警与补传上限说明 */}
                {!!sync.last.trusted_reuploaded && (
                  <p className="text-amber-600">
                    ⚠ {sync.last.trusted_reuploaded} 个此前标记为已传的文件在远端缺失（历史遗留，可能来自早期配置错误时期），已重新上传。
                    {sync.last.heal_capped
                      ? `本次自动校验只补了 ${sync.last.uploaded ?? 0} 个，剩 ${sync.last.heal_remaining} 个——勾选下方「同步前全量校验远端」再点同步即可继续补齐。`
                      : "本地文件内容不受影响。"}
                  </p>
                )}
                {sync.last.index_error && (
                  <p className="text-red-500">{sync.last.index_error}；请关闭后重新打开题库。</p>
                )}
                {!!sync.last.errors?.length && (
                  <p className="text-red-500">
                    {sync.last.errors.length} 个文件失败：{sync.last.errors.slice(0, 3).join("；")}
                    {sync.last.errors.length > 3 && " …"}
                  </p>
                )}
              </div>
            )}
            {syncMsg && <p className="text-xs text-red-500">{syncMsg}</p>}

            <div className="border-t border-stone-200 mt-3 pt-3 space-y-2">
              <h4 className="text-sm text-stone-600 font-medium">应用设置同步（settings.json）</h4>
              <p className="text-xs text-stone-400">
                只同步大模型、助手、OCR 云端端点和 token、自定义来源。上传会把 API Key 与 OCR token
                以明文写入 WebDAV；WebDAV 密码和本机 OCR 路径不会同步。题库同步不会自动改动设置。
              </p>
              <div className="flex items-center gap-2 flex-wrap">
                <button
                  onClick={doPullSettings}
                  disabled={settingsSyncDisabled}
                  className="px-3 py-1.5 rounded bg-blue-600 text-white text-xs hover:bg-blue-500 disabled:opacity-50"
                >
                  {settingsSyncBusy === "pull" ? "拉取中…" : "从 WebDAV 拉取设置"}
                </button>
                <button
                  onClick={doPushSettings}
                  disabled={settingsSyncDisabled}
                  className="px-3 py-1.5 rounded border border-stone-300 text-xs hover:bg-stone-50 disabled:opacity-50"
                >
                  {settingsSyncBusy === "push" ? "上传中…" : "上传设置到 WebDAV"}
                </button>
              </div>
              {settingsSyncMsg && (
                <p className={`text-xs ${settingsSyncMsg.ok ? "text-emerald-600" : "text-red-500"}`}>
                  {settingsSyncMsg.text}
                </p>
              )}
            </div>
          </div>
        )}

        {/* ================= 题库管理 ================= */}
        {tab === "vaults" && (
          <VaultManagerTab currentPath={currentVaultPath} onOpenVault={onOpenVault} />
        )}

        {/* ================= 模版（v0.30.4 从试卷管理迁入） ================= */}
        {tab === "templates" && <TemplateManagerTab />}
        </div>
      </div>

      <div className="flex gap-2 px-4 py-3 border-t border-stone-200 shrink-0">
        {tab === "vaults" ? (
          <button onClick={onClose} className="px-4 py-2 rounded bg-blue-600 text-white text-sm hover:bg-blue-500">
            完成
          </button>
        ) : (
          <>
            <button onClick={save} className="px-4 py-2 rounded bg-blue-600 text-white text-sm hover:bg-blue-500">
              保存
            </button>
            <button onClick={onClose} className="px-4 py-2 rounded border border-stone-300 text-sm hover:bg-stone-50">
              取消
            </button>
          </>
        )}
      </div>
    </DraggableModal>
  );
}
