import { useCallback, useEffect, useRef, useState } from "react";
import { api, onAssistantEvent } from "../lib/api";
import Markdown from "./Markdown";
import { IconRefresh, IconSend, IconSparkles, IconStop, IconX } from "./icons";

interface ChatMsg {
  role: "user" | "assistant";
  /** 流式累积的正文 */
  text: string;
  /** 本轮调用过的工具（名称列表，按调用顺序） */
  tools: string[];
  /** 本轮是否已结束（false = 正在流式接收） */
  done: boolean;
}

const TOOL_LABELS: Record<string, string> = {
  vault_overview: "题库概览",
  list_chapters: "列出章节",
  search_questions: "搜索题目",
  get_question: "读取题目",
  list_question_images: "列出题目图片",
  update_question_meta: "修改元数据",
  update_question_body: "改写正文",
  rename_question: "重命名题目",
  move_questions: "移动题目",
  delete_questions: "删除题目",
  move_question_image: "移动图片",
  run_python: "运行 Python 脚本",
};

/** v0.34.0 写权限模式（设置页「助手」标签可配） */
type WriteMode = "ask" | "yolo" | "readonly";

const MODE_BADGE: Record<WriteMode, { label: string; cls: string }> = {
  ask: { label: "读写 · 超量确认", cls: "text-blue-600 border-blue-200 bg-blue-50" },
  yolo: { label: "读写 · 全自动", cls: "text-amber-600 border-amber-200 bg-amber-50" },
  readonly: { label: "只读模式", cls: "text-stone-400 border-stone-200 bg-stone-50" },
};

/** v0.42.0 输入框右侧的三档权限分级（最严/适中/宽松），改档即写回设置 */
const PERM_TIERS: { mode: WriteMode; label: string; title: string }[] = [
  { mode: "readonly", label: "最严", title: "只读：助手只能检索与建议，不能修改题库" },
  { mode: "ask", label: "适中", title: "写操作需确认：影响题数超阈值，或删除类操作前弹窗确认" },
  { mode: "yolo", label: "YOLO", title: "宽松：写操作全部自动执行，只在日志里留痕" },
];

/** 待用户答复的审批 / git 询问（同一时刻至多一个） */
interface PendingAsk {
  kind: "approval" | "git-ask";
  id: number;
  summary: string;
  affected?: number | null;
  sampleIds?: string[];
  /** v0.35.0 审批详情（如待执行的 Python 脚本全文） */
  detail?: string | null;
}

/**
 * 题库智能助手（v0.32.0 一期：只读）。
 * 常驻 DOM（App.tsx 用 hidden 切换），切走再切回对话保留。
 * 事件协议：assistant-event { kind: delta|tool|done|error }。
 */
export default function AssistantPanel({
  onClose,
  selected,
  inboxSelected = [],
}: {
  onClose: () => void;
  /** v0.39.2 题库管理界面当前勾选的题目 id（App.tsx 的 checked），发送时随消息快照给助手 */
  selected: string[];
  /** v0.41.2 待入库列表当前勾选的键（"batch/question_id"），发送时随消息快照给助手 */
  inboxSelected?: string[];
}) {
  const [messages, setMessages] = useState<ChatMsg[]>([]);
  const [input, setInput] = useState("");
  /** v0.39.2 选中列表展开查看 */
  const [showSel, setShowSel] = useState(false);
  /** v0.32.6 输入框高度可拖调（默认 64px，56–280） */
  const [inputH, setInputH] = useState(64);
  const [running, setRunning] = useState(false);
  const [busyCancel, setBusyCancel] = useState(false);
  const [writeMode, setWriteMode] = useState<WriteMode>("ask");
  /** v0.34.0 待答复的写操作审批 / git 提交询问 */
  const [pending, setPending] = useState<PendingAsk | null>(null);
  const scrollRef = useRef<HTMLDivElement>(null);

  // v0.38.1：在抽屉内开始的选择（鼠标拖选 / 双击 / Shift+点击）不允许把选区端点
  // 拖出抽屉——focus 逃出抽屉时把端点钳回抽屉内最后一个文本位置，避免高亮溢出
  // 染到主界面其它元素。输入框里的选词是控件内部选区，不经过这条路径。
  const rootRef = useRef<HTMLDivElement>(null);
  const selStartIn = useRef(false);
  useEffect(() => {
    const root = rootRef.current;
    if (!root) return;
    const onDown = (e: MouseEvent) => {
      selStartIn.current =
        e.target instanceof Node &&
        root.contains(e.target) &&
        !(e.target instanceof HTMLTextAreaElement);
    };
    const onSel = () => {
      if (!selStartIn.current) return;
      const sel = document.getSelection();
      if (!sel || sel.isCollapsed || sel.rangeCount === 0) return;
      const foc = sel.focusNode;
      if (foc && root.contains(foc)) return;
      const anc = sel.anchorNode;
      if (!anc || !root.contains(anc)) {
        // 锚点也不在抽屉内（理论上不会发生）：放弃整个选区
        selStartIn.current = false;
        sel.removeAllRanges();
        return;
      }
      const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
      let last: Node | null = null;
      let n: Node | null;
      while ((n = walker.nextNode())) last = n;
      if (last) sel.setBaseAndExtent(anc, sel.anchorOffset, last, last.textContent?.length ?? 0);
    };
    const onUp = () => {
      // 同 TexEditor：抬手后浏览器还会补发一次 selectionchange 落定选区，
      // 同步再钳一次，标志延后复位，盖住迟到的事件
      onSel();
      window.setTimeout(() => {
        selStartIn.current = false;
      }, 150);
    };
    document.addEventListener("mousedown", onDown, true);
    document.addEventListener("mouseup", onUp, true);
    document.addEventListener("selectionchange", onSel);
    return () => {
      document.removeEventListener("mousedown", onDown, true);
      document.removeEventListener("mouseup", onUp, true);
      document.removeEventListener("selectionchange", onSel);
    };
  }, []);

  // 写权限模式（进入面板时读一次；设置页改动后重开抽屉即生效）
  useEffect(() => {
    void api.getSettings().then((s) => {
      const m = (s.assistant?.write_mode ?? "ask") as WriteMode;
      setWriteMode(m === "yolo" || m === "readonly" ? m : "ask");
    });
  }, []);

  // v0.42.0：三档权限分级改档即生效并写回设置（下次启动保持）
  const setPerm = useCallback(
    (m: WriteMode) => {
      setWriteMode(m);
      void api
        .getSettings()
        .then((s) => {
          const a = s.assistant;
          return api.saveSettings({
            ...s,
            assistant: {
              base_url: a?.base_url ?? "",
              api_key: a?.api_key ?? "",
              model: a?.model ?? "",
              write_mode: m,
              write_threshold: a?.write_threshold ?? null,
              git_auto_commit: a?.git_auto_commit ?? null,
              python_enabled: a?.python_enabled ?? null,
            },
          });
        })
        .catch(() => {});
    },
    [],
  );

  // 事件监听：把增量/工具/完成/错误归并到消息列表
  useEffect(() => {
    let off: (() => void) | undefined;
    void onAssistantEvent((e) => {
      if (e.kind === "delta" && e.text) {
        setMessages((prev) => {
          const next = [...prev];
          const last = next[next.length - 1];
          if (last && last.role === "assistant" && !last.done) {
            next[next.length - 1] = { ...last, text: last.text + (e.text ?? "") };
          } else {
            next.push({ role: "assistant", text: e.text ?? "", tools: [], done: false });
          }
          return next;
        });
      } else if (e.kind === "tool" && e.tool) {
        setMessages((prev) => {
          const next = [...prev];
          const last = next[next.length - 1];
          if (last && last.role === "assistant" && !last.done) {
            next[next.length - 1] = { ...last, tools: [...last.tools, e.tool!] };
          } else {
            // 工具事件可能先于正文增量到达：新建一条占位的助手消息
            next.push({ role: "assistant", text: "", tools: [e.tool!], done: false });
          }
          return next;
        });
      } else if (e.kind === "approval" || e.kind === "git-ask") {
        // v0.34.0 写操作审批 / git 提交询问：弹确认卡片等待用户答复
        setPending({
          kind: e.kind,
          id: e.approval_id ?? 0, // 后端 git-ask 用哨兵 id 0（u64 不能回传 -1）
          summary: e.summary ?? e.text ?? "",
          affected: e.affected,
          sampleIds: e.sample_ids ?? [],
          detail: e.detail ?? null,
        });
      } else if (e.kind === "done") {
        setPending(null);
        setMessages((prev) => {
          const next = [...prev];
          const last = next[next.length - 1];
          if (last && last.role === "assistant") next[next.length - 1] = { ...last, done: true };
          return next;
        });
        setRunning(false);
      } else if (e.kind === "error") {
        setPending(null);
        setMessages((prev) => [
          ...prev,
          {
            role: "assistant",
            text: `⚠️ ${e.error ?? "未知错误"}`,
            tools: [],
            done: true,
          },
        ]);
        setRunning(false);
      }
    }).then((fn) => {
      off = fn;
    });
    return () => off?.();
  }, []);

  // 新内容自动滚到底
  useEffect(() => {
    const el = scrollRef.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, [messages]);

  const send = async () => {
    const text = input.trim();
    if (!text || running) return;
    setMessages((prev) => [...prev, { role: "user", text, tools: [], done: true }]);
    setInput("");
    setRunning(true);
    try {
      // v0.39.2/v0.41.2：发送时携带当前勾选快照（后端拼【界面选中】/【待入库选中】上下文块）
      await api.assistantSend(text, selected, inboxSelected);
    } catch (err) {
      setMessages((prev) => [
        ...prev,
        { role: "assistant", text: `⚠️ ${err}`, tools: [], done: true },
      ]);
      setRunning(false);
    }
  };

  const stop = async () => {
    setBusyCancel(true);
    try {
      await api.assistantCancel();
    } finally {
      setBusyCancel(false);
    }
  };

  const clear = async () => {
    if (running) return;
    await api.assistantClear().catch(() => {});
    setMessages([]);
  };

  /** v0.34.0 答复审批 / git 询问 */
  const answerPending = async (allow: boolean) => {
    if (!pending) return;
    const id = pending.id;
    setPending(null);
    try {
      await api.assistantApprove(id, allow);
    } catch (err) {
      setMessages((prev) => [
        ...prev,
        { role: "assistant", text: `⚠️ 答复失败：${err}`, tools: [], done: true },
      ]);
    }
  };

  return (
    // v0.38.1：抽屉默认 select-none（头部/按钮/卡片不入选），
    // 只有消息列表 select-text；选区溢出由上面的 selectionchange 钳制
    <div ref={rootRef} className="h-full flex flex-col min-w-0 min-h-0 bg-inherit @container select-none">
      {/* 头部工具条 */}
      <div className="shrink-0 flex items-center gap-2 px-3 py-1.5 border-b border-stone-200 bg-white">
        <IconSparkles className="w-4 h-4 text-blue-500" />
        <span className="text-sm font-medium">题库助手</span>
        {/* v0.34.0：权限模式徽标（v0.33.5 极窄隐藏不变） */}
        <span
          className={`text-[11px] px-1.5 py-0.5 rounded-full border @max-[300px]:hidden ${MODE_BADGE[writeMode].cls}`}
        >
          {MODE_BADGE[writeMode].label}
        </span>
        <div className="ml-auto flex items-center gap-1.5">
          {running && (
            <button
              onClick={stop}
              disabled={busyCancel}
              title="停止本轮回复（在工具调用之间生效）"
              className="flex items-center gap-1 px-2 py-1 rounded-lg text-xs text-stone-500 border border-stone-200/80 hover:text-stone-800 hover:bg-stone-50"
            >
              <IconStop className="w-3.5 h-3.5" />
              停止
            </button>
          )}
          <button
            onClick={clear}
            disabled={running || messages.length === 0}
            className="px-2 py-1 rounded-lg text-xs text-stone-500 border border-stone-200/80 hover:text-stone-800 hover:bg-stone-50 disabled:opacity-40"
          >
            清空对话
          </button>
          <button
            onClick={onClose}
            title="收起助手（对话保留）"
            className="p-1.5 rounded-lg text-stone-400 hover:text-stone-700 hover:bg-stone-100"
          >
            <IconX className="w-3.5 h-3.5" />
          </button>
        </div>
      </div>

      {/* 消息列表 */}
      <div ref={scrollRef} className="flex-1 min-h-0 overflow-y-auto px-4 py-4 space-y-4 select-text">
        {messages.length === 0 && (
          <div className="h-full flex flex-col items-center justify-center text-stone-400 gap-2">
            <IconSparkles className="w-8 h-8 text-stone-300" />
            <p className="text-sm">向助手提问，例如：</p>
            <div className="flex flex-col gap-1.5 text-xs text-stone-500">
              {[
                "帮我统计每个章节各有多少道题",
                "找出所有题干里带 W9 的题目",
                "题库里有图片的题大概有多少？",
              ].map((s) => (
                <button
                  key={s}
                  onClick={() => setInput(s)}
                  className="px-3 py-1.5 rounded-full border border-stone-200 hover:border-blue-300 hover:text-blue-600 transition-colors"
                >
                  {s}
                </button>
              ))}
            </div>
          </div>
        )}
        {messages.map((m, i) => (
          <div key={i} className={`flex ${m.role === "user" ? "justify-end" : "justify-start"}`}>
            <div
              className={`${
                // v0.32.7：回答泡泡加宽约 20%（78% → 94%），用户泡泡不变
                m.role === "user" ? "max-w-[78%]" : "max-w-[94%]"
              } rounded-2xl px-3.5 py-2.5 text-sm leading-relaxed ${
                m.role === "user"
                  ? "bg-blue-600 text-white"
                  : "bg-white border border-stone-200/80 shadow-sm"
              }`}
            >
              {m.tools.length > 0 && (
                <div className="flex flex-wrap gap-1 mb-1.5">
                  {m.tools.map((t, j) => (
                    <span
                      key={j}
                      className="inline-flex items-center gap-1 text-[10px] px-1.5 py-0.5 rounded-full bg-blue-50 text-blue-600 border border-blue-100"
                    >
                      🔧 {TOOL_LABELS[t] ?? t}
                    </span>
                  ))}
                </div>
              )}
              {m.role === "user" ? (
                <span className="whitespace-pre-wrap break-words">{m.text}</span>
              ) : (
                <div className="qv-md-lite text-stone-800 [&_.katex]:text-[1.05em]">
                  <Markdown body={m.text || (m.done ? "" : "…")} lite />
                  {!m.done && (
                    <span className="inline-block w-1.5 h-3.5 bg-blue-500/70 animate-pulse ml-0.5 align-[-2px]" />
                  )}
                </div>
              )}
            </div>
          </div>
        ))}
      </div>

      {/* v0.34.0 审批 / git 询问卡片：固定在消息列表底部、输入区上方 */}
      {pending && (
        <div className="shrink-0 border-t border-amber-200 bg-amber-50 px-3 py-2.5 select-text">
          <div className="text-xs font-medium text-amber-800">
            {pending.kind === "approval" ? "⚠️ 助手请求写操作权限" : "📝 记入版本历史？"}
          </div>
          <div className="text-xs text-amber-700 mt-1 leading-relaxed">
            {pending.summary}
            {pending.affected != null && pending.kind === "approval" && (
              <span className="ml-1">（影响 {pending.affected} 题）</span>
            )}
          </div>
          {pending.kind === "approval" && pending.sampleIds && pending.sampleIds.length > 0 && (
            <div className="text-[10px] text-amber-600/80 mt-1 font-mono break-all">
              {pending.sampleIds.join(", ")}
              {pending.affected != null && pending.affected > pending.sampleIds.length && " …"}
            </div>
          )}
          {/* v0.35.0：待执行 Python 脚本全文，审查后才决定允许/拒绝 */}
          {pending.detail && (
            <pre className="mt-1.5 max-h-40 overflow-auto rounded bg-white/80 border border-amber-200 px-2 py-1.5 text-[11px] leading-relaxed text-stone-700 font-mono whitespace-pre-wrap break-all">
              {pending.detail}
            </pre>
          )}
          <div className="flex gap-2 mt-2">
            <button
              onClick={() => void answerPending(true)}
              className="px-3 py-1 rounded-lg text-xs bg-amber-600 text-white hover:bg-amber-500"
            >
              {pending.kind === "approval" ? "允许执行" : "提交到 git 历史"}
            </button>
            <button
              onClick={() => void answerPending(false)}
              className="px-3 py-1 rounded-lg text-xs border border-amber-300 text-amber-700 hover:bg-amber-100"
            >
              {pending.kind === "approval" ? "拒绝" : "暂不提交"}
            </button>
          </div>
        </div>
      )}

      {/* 输入区。v0.32.6：上缘拖拽条可调整输入框高度 */}
      <div className="shrink-0 border-t border-stone-200 bg-white px-3 pt-0 pb-2.5">
        {/* v0.39.2 界面选中提示条：有勾选时显示，发送时快照对助手可见 */}
        {(selected.length > 0 || inboxSelected.length > 0) && (
          <div className="pt-1.5">
            <button
              onClick={() => setShowSel((v) => !v)}
              title="查看勾选的题目"
              className="flex items-center gap-1 text-[11px] px-2 py-1 rounded-full bg-blue-50 text-blue-600 border border-blue-100 hover:bg-blue-100 transition-colors"
            >
              <IconSparkles className="w-3 h-3" />
              已选中 {selected.length + inboxSelected.length} 题
              {inboxSelected.length > 0 && `（含待入库 ${inboxSelected.length}）`}
              ，发送时助手可见
              <span className="text-[9px]">{showSel ? "▲" : "▼"}</span>
            </button>
            {showSel && (
              <pre className="mt-1 max-h-24 overflow-auto rounded-lg bg-stone-50 border border-stone-200 px-2 py-1 text-[10px] leading-relaxed font-mono text-stone-500 whitespace-pre-wrap break-all select-text">
                {[...selected, ...inboxSelected].join(", ")}
              </pre>
            )}
          </div>
        )}
        <div
          onMouseDown={(e) => {
            e.preventDefault();
            const startY = e.clientY;
            const startH = inputH;
            let lastH = startH;
            const onMove = (ev: MouseEvent) => {
              lastH = Math.min(280, Math.max(56, startH + (startY - ev.clientY)));
              setInputH(lastH);
            };
            const onUp = () => {
              window.removeEventListener("mousemove", onMove);
              window.removeEventListener("mouseup", onUp);
            };
            window.addEventListener("mousemove", onMove);
            window.addEventListener("mouseup", onUp);
          }}
          title="拖拽调整输入框高度"
          className="mx-[-12px] h-2.5 cursor-row-resize group relative flex items-center justify-center"
        >
          <div className="w-10 h-1 rounded-full bg-stone-300/70 group-hover:bg-blue-400 group-active:bg-blue-500 transition-colors" />
        </div>
        <div className="flex items-end gap-2">
          <textarea
            value={input}
            onChange={(e) => setInput(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !e.shiftKey) {
                e.preventDefault();
                void send();
              }
            }}
            style={{ height: inputH }}
            placeholder="问点什么…（Enter 发送，Shift+Enter 换行）"
            className="flex-1 resize-none overflow-y-auto px-3 py-2 border border-stone-300 rounded-xl text-sm focus:outline-none focus:border-blue-400 focus:ring-2 focus:ring-blue-100 select-text"
          />
          {/* v0.42.0：发送按钮上方对齐放三档权限分级（最严/适中/宽松），改档即写回设置；
              v0.32.8 起文字「发送」为纸飞机图标；回复中用旋转刷新图标表示忙碌 */}
          <div className="shrink-0 flex flex-col items-stretch gap-1">
            <div className="flex rounded-lg border border-stone-200 overflow-hidden text-[10px] leading-none">
              {PERM_TIERS.map((t) => (
                <button
                  key={t.mode}
                  onClick={() => setPerm(t.mode)}
                  title={t.title}
                  className={`px-1.5 py-1 transition-colors ${
                    writeMode === t.mode
                      ? "bg-blue-600 text-white"
                      : "bg-white text-stone-500 hover:bg-stone-100"
                  }`}
                >
                  {t.label}
                </button>
              ))}
            </div>
            <button
              onClick={send}
              disabled={running || !input.trim()}
              title={running ? "回复中…" : "发送（Enter）"}
              className="w-full px-3 py-2 rounded-xl bg-blue-600 text-white hover:bg-blue-500 disabled:opacity-40 flex items-center justify-center"
            >
              {running ? (
                <IconRefresh className="w-4 h-4 animate-spin" />
              ) : (
                <IconSend className="w-4 h-4" />
              )}
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
