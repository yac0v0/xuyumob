import { Sheet } from "../components/Sheet";
import { SegmentedThumb } from "../components/SegmentedThumb";
// P08 新建/导入页（G1A/G2A/G3A/G4A/G5B/G6B）：模板创建 / 空白创建 / 导入。
// 导入 V2 JSON/PNG 与人设文件 md/txt（1.0.15 B 组，本地解析零 Token）
// 均先预览再确认；解析失败给明确原因、不产生半成品；
// 导入内容不带任何 API Key / 模型服务信息。打开页面零 Token。
import { useEffect, useMemo, useRef, useState } from "react";
import { Icon } from "../components/Icon";
import { hideBrokenImg } from "../lib/img-fallback";
import { PageHeader } from "../components/ShellParts";
import { FRIEND_TEMPLATES } from "../data/friendTemplates";
import {
  api,
  type CharaCard,
  type FriendInput,
  type FriendListItem,
  type LorebookInput,
  type ProviderView,
} from "../lib/api";
import {
  DEEPSEEK_LIMITS,
  materializeDeepSeekPlan,
  parseDeepSeekZip,
  planDeepSeekImport,
  type DeepSeekImportResult,
  type DeepSeekParseResult,
  type DeepSeekTargetMode,
} from "../lib/deepseek-import";
import { ModelSelect } from "../components/ModelSelect";
import { SelectSheet } from "../components/SelectSheet";
import { compressDataUrl } from "../lib/image";
import { FILE_LIMITS, fileTooLarge } from "../lib/file-limit";
import {
  decodePersonaFile,
  extractDocxText,
  isDocxFile,
  parsePersonaFile,
  personaFileSizeError,
} from "../lib/persona-file";
import { logInfo, logWarn } from "../lib/logger";
import { goBack, navigate, replaceRoute, type TabKey } from "../lib/router";
import { takeFriendPageTab } from "../lib/nav-hint";
import { emptyFriendDraft } from "./FriendEditPage";
import { setPendingDraft, type PendingBinding } from "../lib/pendingDraft";

function arrayBufferToBase64(buf: ArrayBuffer): string {
  const bytes = new Uint8Array(buf);
  let binary = "";
  const chunk = 0x8000;
  for (let i = 0; i < bytes.length; i += chunk) {
    binary += String.fromCharCode(...bytes.subarray(i, i + chunk));
  }
  return btoa(binary);
}

/** 读文件字节（File.arrayBuffer 缺失时回退 FileReader，兼容旧 WebView）。 */
function readFileBuffer(file: File): Promise<ArrayBuffer> {
  if (typeof file.arrayBuffer === "function") return file.arrayBuffer();
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(reader.result as ArrayBuffer);
    reader.onerror = () => reject(reader.error);
    reader.readAsArrayBuffer(file);
  });
}

/** 角色卡 → 朋友草稿（白名单映射：名字/描述/性格/场景/开场白/示例对话/世界书）。 */
export function draftFromChara(card: CharaCard): { draft: FriendInput; lorebook: LorebookInput[] } {
  const draft = emptyFriendDraft();
  draft.name = card.name;
  draft.tags = card.tags;
  draft.persona = {
    ...draft.persona,
    mode: "structured",
    fields: {
      ...draft.persona.fields,
      personality: card.personality,
      background: [card.description, card.scenario].filter(Boolean).join("\n"),
    },
    greeting: card.firstMes,
    examples: card.mesExample,
    systemPromptOverride: card.systemPrompt,
  };
  const lorebook: LorebookInput[] = card.worldbook.map((w) => ({
    id: null,
    title: w.title,
    keywords: w.keywords,
    content: w.content,
    enabled: w.enabled,
    constant: w.constant,
  }));
  return { draft, lorebook };
}

/** 导入预览统一状态：角色卡与人设文件同形 {draft, lorebook}，source 区分渲染。 */
interface ImportPreview {
  card: CharaCard | null;
  draft: FriendInput;
  lorebook: LorebookInput[];
  source: "chara" | "persona";
  warnings: string[];
  filename?: string;
}

interface NewFriendPageProps {
  parentTab: TabKey;
}

export function NewFriendPage({ parentTab }: NewFriendPageProps) {
  const fileInput = useRef<HTMLInputElement>(null);
  const personaFileInput = useRef<HTMLInputElement>(null);
  const deepseekFileInput = useRef<HTMLInputElement>(null);
  const personaRowRef = useRef<HTMLButtonElement>(null);
  const [importing, setImporting] = useState(false);
  const [importingLabel, setImportingLabel] = useState("解析角色卡中…");
  const [importError, setImportError] = useState<string | null>(null);
  const [preview, setPreview] = useState<ImportPreview | null>(null);
  // 人设拆世界书降常驻：用户开关选择，默认开（拆）；关=条目并回人设常驻注入
  const [splitLorebook, setSplitLorebook] = useState(true);
  const [dup, setDup] = useState<{ id: string; name: string } | null>(null);
  const [busy, setBusy] = useState(false);
  // 定版 P08 三段：从模板 / 空白新建 / 导入
  const [seg, setSeg] = useState<"template" | "blank" | "import">("template");
  const [templatePreview, setTemplatePreview] = useState<(typeof FRIEND_TEMPLATES)[number] | null>(FRIEND_TEMPLATES[0] ?? null);
  const [blank, setBlank] = useState({ name: "", remark: "", signature: "", groupName: "" });
  const [scanMsg, setScanMsg] = useState<string | null>(null);
  // 创建内含绑定选择（布局屏2）：模板/空白/导入共用一份选择，默认不选
  // （无全局默认模型）；选了服务商带出其已配模型名可改，思考档位默认关。
  const [providers, setProviders] = useState<ProviderView[]>([]);
  const [bindProviderId, setBindProviderId] = useState("");
  const [bindModel, setBindModel] = useState("");
  useEffect(() => {
    let alive = true;
    Promise.resolve()
      .then(() => api.providerList())
      .then((list) => { if (alive) setProviders(Array.isArray(list) ? list.filter((x) => x.enabled !== false) : []); })
      .catch(() => { if (alive) setProviders([]); });
    return () => { alive = false; };
  }, []);
  const bindProvider = providers.find((x) => x.id === bindProviderId) ?? null;
  const pendingBinding = (): PendingBinding | null =>
    bindProvider && bindModel.trim()
      ? { providerId: bindProvider.id, model: bindModel.trim(), contextWindow: bindProvider.contextWindow ?? null }
      : null;
  // DeepSeek 导出 zip 导入：解析预览（勾选会话/选目标角色）确认后才落库
  const [dsParse, setDsParse] = useState<DeepSeekParseResult | null>(null);
  const [dsSelected, setDsSelected] = useState<string[]>([]);
  const [dsMode, setDsMode] = useState<DeepSeekTargetMode>("merge-new");
  const [dsNewName, setDsNewName] = useState("");
  const [dsExistingId, setDsExistingId] = useState("");
  const [dsFriends, setDsFriends] = useState<FriendListItem[]>([]);
  const [dsResult, setDsResult] = useState<DeepSeekImportResult | null>(null);
  const [dsBusy, setDsBusy] = useState(false);
  const [cardImportOpen, setCardImportOpen] = useState(false); // 角色卡/扫码收高级区默认折叠
  const [scanning, setScanning] = useState(false);
  const scanStreamRef = useRef<MediaStream | null>(null);
  const scanCancelRef = useRef(false);
  const scanVideoRef = useRef<HTMLVideoElement>(null);

  const stopScan = () => {
    scanCancelRef.current = true;
    scanStreamRef.current?.getTracks().forEach((t) => t.stop());
    scanStreamRef.current = null;
    setScanning(false);
  };
  // 离开页面停相机，不留后台占用
  useEffect(() => () => {
    scanCancelRef.current = true;
    scanStreamRef.current?.getTracks().forEach((t) => t.stop());
  }, []);

  const startScan = async () => {
    const BD = (window as unknown as { BarcodeDetector?: unknown }).BarcodeDetector;
    if (!BD || !navigator.mediaDevices?.getUserMedia) {
      setScanMsg("当前设备不支持扫码（无条码识别或相机），请改用上方「选择角色卡文件」导入分享包。");
      return;
    }
    scanCancelRef.current = false;
    setScanMsg(null);
    setScanning(true);
    try {
      const stream = await navigator.mediaDevices.getUserMedia({ video: { facingMode: "environment" } });
      if (scanCancelRef.current) { stream.getTracks().forEach((t) => t.stop()); return; }
      scanStreamRef.current = stream;
      // 取景 overlay 可能还没挂载，等一帧再取 video
      for (let i = 0; i < 20 && !scanVideoRef.current && !scanCancelRef.current; i += 1) {
        await new Promise((r) => setTimeout(r, 50));
      }
      const video = scanVideoRef.current;
      if (!video) { stopScan(); return; }
      video.srcObject = stream;
      await video.play();
      const detector = new (BD as new (o: object) => { detect: (v: HTMLVideoElement) => Promise<Array<{ rawValue: string }>> })({ formats: ["qr_code"] });
      const deadline = Date.now() + 30000;
      let raw = "";
      while (Date.now() < deadline && !raw && !scanCancelRef.current) {
        const codes = await detector.detect(video).catch(() => []);
        raw = codes[0]?.rawValue ?? "";
        if (!raw) await new Promise((r) => setTimeout(r, 300));
      }
      const cancelled = scanCancelRef.current;
      stopScan();
      if (cancelled) { setScanMsg("已取消扫码。"); return; }
      if (!raw) { setScanMsg("30 秒内未扫到二维码，已停止。可重试或改用选文件导入。"); return; }
      const b64 = btoa(unescape(encodeURIComponent(raw)));
      const card = await api.charaParse(b64);
      const { draft, lorebook } = draftFromChara(card);
      setScanMsg(null);
      setSplitLorebook(true); setPreview({ card, draft, lorebook, source: "chara", warnings: [] });
    } catch (e) {
      stopScan();
      const name = (e as { name?: string })?.name ?? "";
      if (name === "NotAllowedError" || name === "SecurityError") {
        setScanMsg("相机权限被拒绝，无法扫码。请到系统设置里为絮语开启相机权限后重试，或改用选文件导入。");
      } else if (name === "NotFoundError" || name === "OverconstrainedError") {
        setScanMsg("没找到可用的相机，无法扫码。可改用选文件导入。");
      } else if (name === "NotReadableError") {
        setScanMsg("相机正被其他应用占用，关掉后重试，或改用选文件导入。");
      } else {
        setScanMsg(`扫码失败：${String(e)}。可改用选文件导入。`);
      }
    }
  };

  // 新建抽屉直达对应分段：空白新建 / 从模板 / 导入（导入顺带打开选文件）；
  // 「导入人设文件」项传 navHint="persona"（A 组抽屉）：定位人设行并触发选文件。
  useEffect(() => {
    const tab = takeFriendPageTab();
    if (tab === "blank" || tab === "template") { setSeg(tab); return; }
    if (tab === "import") { setSeg("import"); fileInput.current?.click(); return; }
    if (tab === "persona") {
      setSeg("import");
      requestAnimationFrame(() => {
        personaRowRef.current?.scrollIntoView({ block: "center" });
        personaFileInput.current?.click();
      });
      return;
    }
    try {
      if (localStorage.getItem("xuyu.friendPage.scan") === "1") {
        localStorage.removeItem("xuyu.friendPage.scan");
        setSeg("import");
        void startScan();
      }
    } catch { /* 忽略 */ }
    // eslint-disable-next-line react-hooks/exhaustive-deps -- 挂载时消费一次导航提示/扫码标记，startScan 为当次闭包
  }, []);

  const pickFile = async (file: File) => {
    const tooLarge = fileTooLarge(file, FILE_LIMITS.chara, "角色卡文件");
    if (tooLarge) { setImportError(tooLarge); return; }
    setImporting(true);
    setImportingLabel("解析角色卡中…");
    setImportError(null);
    try {
      const b64 = arrayBufferToBase64(await readFileBuffer(file));
      const card = await api.charaParse(b64);
      const { draft, lorebook } = draftFromChara(card);
      setSplitLorebook(true); setPreview({ card, draft, lorebook, source: "chara", warnings: [] });
    } catch (e) {
      // 解析失败给明确原因（Rust CharaError.message），不产生半成品
      setImportError(String(e));
    } finally {
      setImporting(false);
    }
  };

  // 人设文件 md/txt：本地解析（UTF-8 优先、GBK 回退），零 Token，进同一预览状态。
  const pickPersonaFile = async (file: File) => {
    const tooLarge = personaFileSizeError(file.size);
    if (tooLarge) { setImportError(tooLarge); return; }
    setImporting(true);
    setImportingLabel("解析人设文件中…");
    setImportError(null);
    try {
      const buf = await readFileBuffer(file);
      let text: string; let encoding: string = "utf-8";
      if (isDocxFile(file.name, buf)) { text = await extractDocxText(buf); }
      else { const d = decodePersonaFile(buf); text = d.text; encoding = d.encoding; }
      const { draft, lorebook, warnings } = parsePersonaFile(text, file.name);
      // 导入日志只记形态与计数，不记人设正文/文件名
      logInfo("import", "persona_file_parsed", {
        encoding,
        fileBytes: file.size,
        textChars: text.length,
        lorebookCount: lorebook.length,
        warningCount: warnings.length,
        personaMode: draft.persona.mode,
      });
      if (encoding === "gbk") warnings.unshift("文件不是 UTF-8 编码，已按 GBK 读取，请核对预览有无乱码。");
      setSplitLorebook(true); setPreview({ card: null, draft, lorebook, source: "persona", warnings, filename: file.name });
    } catch (e) {
      logWarn("import", "persona_file_parse_failed", { fileBytes: file.size, error: String(e) });
      setImportError(`人设文件解析失败：${String(e)}`);
    } finally {
      setImporting(false);
    }
  };

  // DeepSeek 导出 zip：本地解析（user.json 不解压），预览勾选后确认落库。
  const pickDeepSeekFile = async (file: File) => {
    if (file.size > DEEPSEEK_LIMITS.zipBytes) {
      setImportError(`导出包过大（上限 ${DEEPSEEK_LIMITS.zipBytes / 1024 / 1024}MB），已取消读取`);
      return;
    }
    setImporting(true);
    setImportingLabel("解析 DeepSeek 导出包中…");
    setImportError(null);
    try {
      const parsed = await parseDeepSeekZip(await readFileBuffer(file));
      // 日志只记计数，不记标题/正文/文件名
      logInfo("import", "deepseek_parsed", {
        fileBytes: file.size,
        sessions: parsed.sessions.length,
        messages: parsed.sessions.reduce((n, x) => n + x.messageCount, 0),
        rows: parsed.sessions.reduce((n, x) => n + x.rows.length, 0),
        mediaSkipped: parsed.sessions.reduce((n, x) => n + x.mediaSkipped, 0),
        branchDropped: parsed.sessions.reduce((n, x) => n + x.branchDropped, 0),
        toolDropped: parsed.sessions.reduce((n, x) => n + x.toolDropped, 0),
        missingSessions: parsed.missingSessions,
      });
      setDsParse(parsed);
      setDsSelected(parsed.sessions.map((x) => x.id));
      setDsMode("merge-new");
      setDsNewName(parsed.sessions[0]?.name ?? "DeepSeek 导入");
      setDsExistingId("");
      setDsResult(null);
      void api.friendList().then((list) => setDsFriends(Array.isArray(list) ? list : []))
        .catch(() => setDsFriends([]));
    } catch (e) {
      logWarn("import", "deepseek_parse_failed", { fileBytes: file.size, error: String(e) });
      setImportError(`DeepSeek 导出包解析失败：${String(e instanceof Error ? e.message : e)}`);
    } finally {
      setImporting(false);
    }
  };

  const dsSelectedSessions = useMemo(
    () => (dsParse?.sessions ?? []).filter((x) => dsSelected.includes(x.id)),
    [dsParse, dsSelected],
  );
  const dsPlan = useMemo(
    () => (dsParse
      ? planDeepSeekImport(dsSelectedSessions, dsMode, {
          newFriendName: dsNewName,
          existingFriendId: dsExistingId || null,
        })
      : null),
    [dsParse, dsSelectedSessions, dsMode, dsNewName, dsExistingId],
  );

  const confirmDeepSeekImport = async () => {
    if (!dsParse || !dsPlan || dsBusy) return;
    if (dsSelectedSessions.length === 0) { setImportError("请至少勾选一个会话。"); return; }
    if (dsMode === "merge-existing" && !dsExistingId) { setImportError("请选择要合并到的已有朋友。"); return; }
    if (dsMode === "merge-new" && !dsNewName.trim()) { setImportError("请填写新朋友名字。"); return; }
    setDsBusy(true);
    try {
      const { payload, mediaSkippedOverTotal } = await materializeDeepSeekPlan(dsPlan);
      const result = await api.deepseekImport(payload);
      if (mediaSkippedOverTotal > 0) {
        logWarn("import", "deepseek_media_over_total", { mediaSkippedOverTotal });
      }
      // 单目标时按所选绑定模型（每会话新建不绑，详情里逐个绑）
      const binding = pendingBinding();
      if (binding && result.friendIds.length === 1) {
        try {
          await api.friendBindModel(result.friendIds[0], JSON.stringify({ ...binding, thinkingEffort: "none" }));
        } catch (e) {
          logWarn("import", "bind_after_deepseek_failed", { error: String(e) });
        }
      }
      setDsResult(result);
    } catch (e) {
      setImportError(String(e instanceof Error ? e.message : e));
    } finally {
      setDsBusy(false);
    }
  };

  // 预览可编辑（人设文件）：改动直接写回 preview.draft，确认导入用编辑后内容。
  const patchPreviewDraft = (patch: Partial<FriendInput>) =>
    setPreview((prev) => (prev ? { ...prev, draft: { ...prev.draft, ...patch } } : prev));
  const patchPreviewPersona = (patch: Partial<FriendInput["persona"]>) =>
    setPreview((prev) =>
      prev ? { ...prev, draft: { ...prev.draft, persona: { ...prev.draft.persona, ...patch } } } : prev);
  const patchPreviewField = (key: keyof FriendInput["persona"]["fields"], value: string) =>
    setPreview((prev) =>
      prev
        ? { ...prev, draft: { ...prev.draft, persona: { ...prev.draft.persona, fields: { ...prev.draft.persona.fields, [key]: value } } } }
        : prev);

  const confirmImport = async (mode: "fresh" | "replace" | "copy") => {
    if (!preview || busy) return; // 连点锁：一次导入只落一次库
    if (!preview.draft.name.trim()) { setImportError("名字不能为空，请在预览里填名字后再导入。"); return; }
    setBusy(true);
    try {
      let target = { ...preview.draft, name: preview.draft.name.trim() };
      // 审计⑪：角色卡头像（PNG 整图 / JSON avatar）经压缩后导入，原图不落库。
      if (!target.avatar && preview.card?.avatar) {
        const { full } = await compressDataUrl(preview.card.avatar);
        if (full) target = { ...target, avatar: full };
      }
      if (mode === "fresh") {
        const dupId = await api.friendNameExists(target.name);
        if (dupId) {
          setDup({ id: dupId, name: target.name });
          return;
        }
      }
      if (mode === "replace" && dup) target = { ...target, id: dup.id };
      if (mode === "copy" && dup) target = { ...target, name: `${dup.name}(副本)` };
      // 世界书开关关：条目并回人设背景常驻注入，不落世界书；开：照常拆。
      let effectiveLorebook = preview.lorebook;
      if (!splitLorebook && preview.lorebook.length > 0) {
        const merged = preview.lorebook
          .map((w) => [w.title, w.content].filter(Boolean).join("："))
          .join("\n\n");
        target = {
          ...target,
          persona: target.persona.mode === "text"
            ? { ...target.persona, text: [target.persona.text, merged].filter(Boolean).join("\n\n") }
            : { ...target.persona, fields: { ...target.persona.fields,
                background: [target.persona.fields.background, merged].filter(Boolean).join("\n\n") } },
        };
        effectiveLorebook = [];
      }
      // 审计⑪：朋友 + 世界书同事务原子落库，失败不留半成品。
      const saved = await api.friendSaveFull(target, effectiveLorebook);
      // 创建内含绑定：导入落库后按所选绑定；失败不回滚朋友，详情未绑定态可见
      const binding = pendingBinding();
      if (binding) {
        try {
          await api.friendBindModel(saved.full.id, JSON.stringify({ ...binding, thinkingEffort: "none" }));
        } catch (e) {
          logWarn("import", "bind_after_import_failed", { error: String(e) });
        }
      }
      // G6B：导入完成落朋友详情
      replaceRoute(`/friend/${saved.full.id}`);
    } catch (e) {
      setImportError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const overLimitCount = (preview?.lorebook ?? []).filter(
    (w) => w.content.length > 500 || w.keywords.some((k) => k.length > 20),
  ).length;
  const personaSummary = [preview?.card?.description, preview?.card?.personality].filter(Boolean).join(" · ");
  // 人设字数（只报字数，不做本地 Token 估算；实际以接口 usage 为准）。
  const personaText = preview
    ? [
        preview.draft.persona.text,
        preview.draft.persona.fields.personality,
        preview.draft.persona.fields.background,
        preview.draft.persona.fields.speaking,
        preview.draft.persona.fields.relation,
        preview.draft.persona.fields.bottomLine,
        preview.draft.persona.greeting,
        preview.draft.persona.examples,
      ].filter(Boolean).join("\n")
    : "";

  const bindingPicker = (
    <div className="p08-binding" data-testid="p08-binding">
      <span className="field__label">绑定模型（可选）</span>
      {providers.length === 0 ? (
        <p className="hint-line p08-binding__empty" data-testid="p08-binding-empty">
          还没有可用的模型服务商，可先创建朋友，之后在详情里绑定。
        </p>
      ) : (
        <>
          <SelectSheet
            title="选择模型服务商"
            ariaLabel="绑定模型服务商"
            testId="p08-bind-provider"
            value={bindProviderId}
            placeholder="暂不绑定，创建后再绑"
            options={[
              { value: "", label: "暂不绑定，创建后再绑" },
              ...providers.map((x) => ({ value: x.id, label: x.name, hint: x.model ?? undefined })),
            ]}
            onChange={(id) => {
              setBindProviderId(id);
              setBindModel(providers.find((x) => x.id === id)?.model ?? "");
            }}
          />
          {bindProvider ? (
            <ModelSelect
              value={bindModel}
              options={bindProvider.model ? [bindProvider.model] : []}
              onChange={setBindModel}
              testId="p08-bind-model"
              placeholder="填写或选择模型名"
            />
          ) : null}
        </>
      )}
    </div>
  );

  return (
    <section className="secondary-page page-push" data-testid="secondary-P08" data-page-id="P08">
      <PageHeader title="新建朋友" onBack={() => goBack(parentTab)} testId="secondary-header-P08" />
      <div className="page-scroll" data-testid="secondary-scroll-P08">
        <div className="segmented" data-testid="p08-tabs">
<SegmentedThumb />
          {([["template", "从模板"], ["blank", "空白新建"], ["import", "导入"]] as const).map(([v, label]) => (
            <button key={v} type="button" className={`segmented__item ${seg === v ? "is-active" : ""}`}
              data-testid={v === "blank" ? "p08-blank" : `p08-tab-${v}`} aria-pressed={seg === v}
              onClick={() => setSeg(v)}>{label}</button>
          ))}
        </div>

        {seg === "template" ? (
          <>
            <div className="template-grid" data-testid="p08-templates">
              {FRIEND_TEMPLATES.map((t) => (
                <button type="button" key={t.id} className={`template-card pressable ${templatePreview?.id === t.id ? "template-card--on" : ""}`}
                  onClick={() => setTemplatePreview(t)}
                  aria-pressed={templatePreview?.id === t.id}
                  aria-label={`预览模板「${t.name}」`} data-testid={`p08-template-${t.id}`}>
                  <span className="template-card__ava" aria-hidden="true">{t.name.slice(0, 1)}</span>
                  <span className="template-card__name">{t.name}</span>
                  <span className="template-card__blurb">{t.blurb}</span>
                </button>
              ))}
            </div>
            {templatePreview ? (() => {
              const d = templatePreview.build();
              return (
                <div className="template-preview-card" data-testid="p08-template-preview">
                  <b>{templatePreview.name}</b>
                  <p className="hint-line">
                    {templatePreview.blurb} · 网名「{d.name}」。性格：{d.persona.fields.personality || "—"}；
                    背景：{d.persona.fields.background || "—"}；说话方式：{d.persona.fields.speaking || "—"}；
                    关系定位：{d.persona.fields.relation || "—"}；开场白：{d.persona.greeting || "—"}；
                    作息：{d.schedule.start} – {d.schedule.end}。创建后可改网名、备注、人设、作息与说话方式，再绑定模型开始聊天。
                  </p>
                </div>
              );
            })() : null}
            {bindingPicker}
            <button type="button" className="primary-button p08-create-button" data-testid="p08-template-use" disabled={!templatePreview}
              onClick={() => { if (!templatePreview) return; setPendingDraft(templatePreview.build(), pendingBinding()); navigate("/friend-edit/new"); }}>
              用这个模板创建
            </button>
            <p className="hint-line p08-create-hint">模板只是起点，人设、作息、说话方式都能改。</p>
          </>
        ) : null}

        {seg === "blank" ? (
          <div data-testid="p08-blank-form">
            <label className="field"><span className="field__label">网名</span>
              <input className="field__input" value={blank.name} data-testid="p08-blank-name" maxLength={12} autoComplete="off"
                onChange={(e) => setBlank({ ...blank, name: e.target.value })} placeholder="他自己的昵称，例如：沈清晏" /></label>
            <label className="field"><span className="field__label">备注（可选）</span>
              <input className="field__input" value={blank.remark} data-testid="p08-blank-remark" maxLength={12} autoComplete="off"
                onChange={(e) => setBlank({ ...blank, remark: e.target.value })} placeholder="各处显示这个，留空显示网名" /></label>
            <label className="field"><span className="field__label">一句话签名</span>
              <input className="field__input" value={blank.signature} data-testid="p08-blank-signature" maxLength={40} autoComplete="off"
                onChange={(e) => setBlank({ ...blank, signature: e.target.value })} placeholder="他是怎样的人" /></label>
            <div className="form-field"><span className="form-label">分组</span>
              <div className="segmented" data-testid="p08-blank-group">
<SegmentedThumb />
                {["", "朋友", "常聊", "家人", "工作"].map((g) => (
                  <button key={g || "none"} type="button" className={`segmented__item ${blank.groupName === g ? "is-active" : ""}`}
                    aria-pressed={blank.groupName === g} onClick={() => setBlank({ ...blank, groupName: g })}>{g || "未分组"}</button>
                ))}
              </div>
            </div>
            {bindingPicker}
            <button type="button" className="primary-button p08-create-button" data-testid="p08-blank-create"
              onClick={() => {
                const d = emptyFriendDraft();
                d.name = blank.name.trim();
                d.remark = blank.remark.trim() || null;
                d.signature = blank.signature.trim() || null;
                d.groupName = blank.groupName || null;
                setPendingDraft(d, pendingBinding());
                navigate("/friend-edit/new");
              }}>创建并编辑人设</button>
            <p className="hint-line p08-create-hint">{pendingBinding() ? "保存这位朋友后，将自动绑定所选模型。" : "也可以先不绑定模型，创建后再绑。"}</p>
          </div>
        ) : null}

        {seg === "import" ? (
          <div className="entry-list">
            <button type="button" className="provider-row pressable" ref={personaRowRef}
              onClick={() => personaFileInput.current?.click()} data-testid="p08-import-persona">
              <Icon name="file" size={20} />
              <span className="provider-row__text">
                <span className="provider-row__name">导入人设文件（docx/md/txt）</span>
                <span className="provider-row__meta">本地解析、不耗 Token，导入前先预览可改；上限 2MB</span>
              </span>
              <Icon name="chevron-right" size={18} className="entry-row__chevron" />
            </button>
            <button type="button" className="provider-row pressable"
              onClick={() => deepseekFileInput.current?.click()} data-testid="p08-import-deepseek">
              <Icon name="download" size={20} />
              <span className="provider-row__text">
                <span className="provider-row__name">导入 DeepSeek 对话（导出 zip）</span>
                <span className="provider-row__meta">勾选会话合并到已有/新建朋友，图片语音视频一并导入；账号信息不读取</span>
              </span>
              <Icon name="chevron-right" size={18} className="entry-row__chevron" />
            </button>
            <div className="accordion" data-testid="p08-accordion-card">
              <button
                type="button"
                className="fold-header pressable"
                aria-expanded={cardImportOpen}
                data-testid="p08-fold-card"
                onClick={() => setCardImportOpen((v) => !v)}
              >
                角色卡 / 扫码导入（高级）<Icon name="chevron-right" size={16} className="fold-header__chevron" />
              </button>
              {cardImportOpen ? (
                <>
                  <button type="button" className="provider-row pressable" onClick={() => fileInput.current?.click()} data-testid="p08-import">
                    <Icon name="folder-open" size={20} />
                    <span className="provider-row__text">
                      <span className="provider-row__name">选择角色卡文件（高级 · V2）</span>
                      <span className="provider-row__meta">JSON / PNG 格式，导入前先预览；密钥与聊天记录不在角色卡里</span>
                    </span>
                    <Icon name="chevron-right" size={18} className="entry-row__chevron" />
                  </button>
            <button type="button" className="provider-row pressable" data-testid="p08-scan" onClick={() => void startScan()}>
              <Icon name="camera" size={20} />
              <span className="provider-row__text">
                <span className="provider-row__name">扫一扫导入分享包</span>
                <span className="provider-row__meta">扫朋友分享的二维码，导入前先预览</span>
              </span>
              <Icon name="chevron-right" size={18} className="entry-row__chevron" />
            </button>
            {scanMsg ? <p className="hint-line" role="status" data-testid="p08-scan-msg">{scanMsg}</p> : null}
            {scanning ? (
              <div className="scan-overlay" data-testid="p08-scan-overlay" role="dialog" aria-label="扫码取景">
                <video ref={scanVideoRef} className="scan-overlay__video" playsInline muted data-testid="p08-scan-video" />
                <div className="scan-overlay__frame" aria-hidden="true">
                  <span className="scan-overlay__corner scan-overlay__corner--tl" />
                  <span className="scan-overlay__corner scan-overlay__corner--tr" />
                  <span className="scan-overlay__corner scan-overlay__corner--bl" />
                  <span className="scan-overlay__corner scan-overlay__corner--br" />
                  <span className="scan-overlay__line" />
                </div>
                <p className="scan-overlay__hint">把分享包二维码放进框内</p>
                <button type="button" className="ghost-button scan-overlay__cancel" data-testid="p08-scan-cancel"
                  onClick={() => { stopScan(); setScanMsg("已取消扫码。"); }}>取消扫码</button>
              </div>
            ) : null}
                </>
              ) : null}
            </div>
          </div>
        ) : null}
        <input ref={fileInput} type="file" accept=".json,.png,application/json,image/png"
          aria-label="选择角色卡文件" hidden data-testid="p08-file-input"
          onChange={(e) => { const f = e.target.files?.[0]; if (f) void pickFile(f); e.target.value = ""; }} />
        <input ref={personaFileInput} type="file" accept=".md,.txt,.docx,text/markdown,text/plain,application/vnd.openxmlformats-officedocument.wordprocessingml.document"
          aria-label="选择人设文件" hidden data-testid="p08-persona-file-input"
          onChange={(e) => { const f = e.target.files?.[0]; if (f) void pickPersonaFile(f); e.target.value = ""; }} />
        <input ref={deepseekFileInput} type="file" accept=".zip,application/zip"
          aria-label="选择 DeepSeek 导出 zip" hidden data-testid="p08-deepseek-file-input"
          onChange={(e) => { const f = e.target.files?.[0]; if (f) void pickDeepSeekFile(f); e.target.value = ""; }} />
      </div>

      {importing ? <div className="saving-tip" data-testid="p08-importing">{importingLabel}</div> : null}

      {preview ? (
        <Sheet onClose={() => setPreview(null)} testId="p08-preview" tall closeOnMask={false} closeDisabled={busy} title={<>导入预览</>}>
            <div className="preview-head">
              <span className="avatar-picker" aria-hidden="true">
                {preview.card?.avatar ? (
                  <img src={preview.card.avatar} alt="" className="preview-avatar" data-testid="p08-preview-avatar" onError={hideBrokenImg} />
                ) : (
                  <span aria-hidden="true">{preview.draft.name.slice(0, 1) || "?"}</span>
                )}
              </span>
              <div>
                <p className="preview-name" data-testid="p08-preview-name">{preview.draft.name || "（未命名）"}</p>
                <p className="hint-line">
                  {preview.source === "persona"
                    ? `人设文件${preview.filename ? `「${preview.filename}」` : ""} · 本地解析不耗 Token`
                    : "角色卡 V2"}
                  {" "}· 含世界书 {preview.lorebook.length} 条 · 开场白 {preview.draft.persona.greeting ? 1 : 0} 条
                </p>
              </div>
            </div>
            <span className="tag-chip">可导入</span>
            {preview.source === "persona" ? (
              <div data-testid="p08-persona-preview-edit">
                <label className="field"><span className="field__label">名字</span>
                  <input className="field__input" value={preview.draft.name} maxLength={40} autoComplete="off"
                    data-testid="p08-persona-name"
                    onChange={(e) => patchPreviewDraft({ name: e.target.value })} /></label>
                <label className="field"><span className="field__label">备注（可选）</span>
                  <input className="field__input" value={preview.draft.remark ?? ""} maxLength={40} autoComplete="off"
                    data-testid="p08-persona-remark"
                    onChange={(e) => patchPreviewDraft({ remark: e.target.value || null })} /></label>
                <label className="field"><span className="field__label">一句话签名（可选）</span>
                  <input className="field__input" value={preview.draft.signature ?? ""} maxLength={60} autoComplete="off"
                    data-testid="p08-persona-signature"
                    onChange={(e) => patchPreviewDraft({ signature: e.target.value || null })} /></label>
                {preview.draft.persona.mode === "text" ? (
                  <label className="field"><span className="field__label">自由文本人设（文件无分段标题，整段注入）</span>
                    <textarea className="field__input field__input--area" rows={8}
                      value={preview.draft.persona.text} data-testid="p08-persona-text"
                      onChange={(e) => patchPreviewPersona({ text: e.target.value })} /></label>
                ) : (
                  ([
                    ["personality", "性格 / 人设"],
                    ["background", "背景 / 经历"],
                    ["speaking", "说话方式"],
                    ["relation", "关系定位"],
                    ["bottomLine", "底线 / 禁忌"],
                  ] as const).map(([key, label]) => (
                    <label className="field" key={key}><span className="field__label">{label}</span>
                      <textarea className="field__input field__input--area" rows={3}
                        value={preview.draft.persona.fields[key]} data-testid={`p08-persona-field-${key}`}
                        onChange={(e) => patchPreviewField(key, e.target.value)} /></label>
                  ))
                )}
                <label className="field"><span className="field__label">开场白</span>
                  <textarea className="field__input field__input--area" rows={2}
                    value={preview.draft.persona.greeting} data-testid="p08-persona-greeting"
                    onChange={(e) => patchPreviewPersona({ greeting: e.target.value })} /></label>
                <label className="field"><span className="field__label">示例对话</span>
                  <textarea className="field__input field__input--area" rows={3}
                    value={preview.draft.persona.examples} data-testid="p08-persona-examples"
                    onChange={(e) => patchPreviewPersona({ examples: e.target.value })} /></label>
                <div className="memory-kv"><span>作息</span><b>{preview.draft.schedule.start} – {preview.draft.schedule.end}</b></div>
                {preview.draft.tags.length > 0 ? (
                  <p data-testid="p08-preview-tags">标签：{preview.draft.tags.join("、")}</p>
                ) : null}
                {preview.draft.groupName ? (
                  <div className="memory-kv"><span>分组</span><b>{preview.draft.groupName}</b></div>
                ) : null}
              </div>
            ) : (
              <>
                <div className="memory-kv"><span>性格</span><b>{preview.card?.personality || "—"}</b></div>
                <div className="memory-kv"><span>说话方式</span><b>{preview.draft.persona.fields.speaking || "—"}</b></div>
                <p data-testid="p08-preview-summary">人设摘要：{personaSummary || "（无）"}</p>
                {preview.card && preview.card.tags.length > 0 ? (
                  <p data-testid="p08-preview-tags">标签：{preview.card.tags.join("、")}</p>
                ) : null}
                <p data-testid="p08-preview-greeting">开场白：{preview.card?.firstMes || "（无）"}</p>
                <div data-testid="p08-preview-examples">
                  示例对话：
                  {preview.card?.mesExample ? (
                    <details className="accordion" data-testid="p08-preview-examples-body">
                      <summary>有（点击查看）</summary>
                      <pre className="preview-examples-text">{preview.card.mesExample}</pre>
                    </details>
                  ) : (
                    "无"
                  )}
                </div>
              </>
            )}
            <p data-testid="p08-preview-tokens">
              人设共 {personaText.length} 字（实际 Token 以接口 usage 为准，不做本地估算）
              {personaText.length > 900 ? <span className="form-error"> 偏长，导入后建议拆到世界书</span> : null}
            </p>
            {preview.lorebook.length > 0 ? (
              <label className="switch-row" data-testid="p08-split-lorebook">
                <span>拆到世界书降低常驻
                  <small>{splitLorebook
                    ? "开：家世/关系等进世界书，关键词触发才注入，每轮更省 Token"
                    : "关：全部并回人设，每轮常驻注入，人设更完整但更耗 Token"}</small>
                </span>
                <input type="checkbox" checked={splitLorebook}
                  aria-label="拆到世界书降低常驻"
                  onChange={(e) => setSplitLorebook(e.target.checked)} />
              </label>
            ) : null}
            <div data-testid="p08-preview-worldbook">
              世界书：{splitLorebook ? preview.lorebook.length : 0} 条{splitLorebook ? "" : `（${preview.lorebook.length} 条已并回人设常驻）`}
              {preview.lorebook.length > 0 ? (
                <details className="accordion" data-testid="p08-preview-worldbook-body">
                  <summary>查看条目</summary>
                  <ul className="preview-list">
                    {preview.lorebook.map((w, i) => (
                      <li key={`wb-${i}-${w.title}-${w.keywords.join(",")}`}>
                        {w.title || "（未命名条目）"}
                        {w.keywords.length > 0 ? ` · 触发词：${w.keywords.join("、")}` : " · 常驻"}
                      </li>
                    ))}
                  </ul>
                </details>
              ) : null}
            </div>
            {overLimitCount > 0 ? (
              <p className="form-error" data-testid="p08-preview-overlimit">
                有 {overLimitCount} 条世界书超过上限（单个触发词 20 字 / 内容 500 字），导入后编辑保存前需缩短。
              </p>
            ) : null}
            {preview.warnings.length > 3 ? (
              // 提醒多时折叠汇总成一条可展开（实机反馈：几十条刷屏盖住预览）
              <details className="accordion" data-testid="p08-preview-warnings">
                <summary data-testid="p08-preview-warnings-summary">
                  提醒 {preview.warnings.length} 条（点击展开）
                </summary>
                <div role="status">
                  {preview.warnings.map((w, i) => (
                    <p className="hint-line" key={`warn-${i}`}>提醒：{w}</p>
                  ))}
                </div>
              </details>
            ) : preview.warnings.length > 0 ? (
              <div data-testid="p08-preview-warnings" role="status">
                {preview.warnings.map((w, i) => (
                  <p className="hint-line" key={`warn-${i}`}>提醒：{w}</p>
                ))}
              </div>
            ) : null}
            {bindingPicker}
            <p className="hint-line">
              {preview.source === "persona"
                ? "本地解析，未调用模型、不耗 Token；确认前可直接改上面各段。导入后需为朋友单独绑定模型。"
                : "导入前先预览；密钥与聊天记录不在角色卡里。导入后需为朋友单独绑定模型。"}
            </p>
            <div className="form-actions">
              <button type="button" className="ghost-button" onClick={() => setPreview(null)} disabled={busy} data-testid="p08-preview-cancel">
                取消
              </button>
              <button type="button" className={`primary-button${busy ? " btn-loading" : ""}`} onClick={() => void confirmImport("fresh")}
                disabled={busy || !preview.draft.name.trim()} data-testid="p08-preview-confirm">
                {busy ? "导入中…" : "确认导入"}
              </button>
            </div>
        </Sheet>
      ) : null}

      {dsParse && dsPlan ? (
        <Sheet onClose={() => { if (!dsBusy) { setDsParse(null); setDsResult(null); } }}
          testId="p08-deepseek-preview" tall closeOnMask={false} closeDisabled={dsBusy}
          title={<>DeepSeek 导入预览</>}>
          {dsResult ? (
            <div data-testid="p08-deepseek-result">
              <p className="hint-line">
                导入完成：新建朋友 {dsResult.createdFriends} 位，写入 {dsResult.insertedRows} 条，
                去重跳过 {dsResult.dedupedRows} 条，记忆抽取 {dsResult.memoryFedRows} 条
                （每位朋友最近 {DEEPSEEK_LIMITS.memoryRowsPerFriend} 条文本，不灌全文）。
              </p>
              <div className="form-actions">
                <button type="button" className="ghost-button" data-testid="p08-deepseek-done"
                  onClick={() => { setDsParse(null); setDsResult(null); }}>完成</button>
                {dsResult.friendIds.length >= 1 ? (
                  <button type="button" className="primary-button" data-testid="p08-deepseek-view"
                    onClick={() => replaceRoute(`/friend/${dsResult.friendIds[0]}`)}>
                    查看朋友
                  </button>
                ) : null}
              </div>
            </div>
          ) : (
            <>
              <p className="hint-line" data-testid="p08-deepseek-summary">
                共 {dsParse.sessions.length} 个会话，已选 {dsSelectedSessions.length} 个 ·
                主线消息 {dsSelectedSessions.reduce((n, x) => n + x.messageCount, 0)} 条 ·
                合并后 {dsPlan.mergedRows} 条气泡，包内去重 {dsPlan.dedupedInPackage} 条 ·
                媒体 图片 {dsPlan.mediaCounts.image} / 语音 {dsPlan.mediaCounts.voice} / 视频 {dsPlan.mediaCounts.video}，
                跳过媒体 {dsPlan.mediaSkipped} 个（非媒体/超限/缺失）·
                丢弃 工具片段 {dsPlan.toolDropped}、分支消息 {dsPlan.branchDropped}
                {dsParse.missingSessions > 0 ? ` · 缺失会话 ${dsParse.missingSessions} 个` : ""}
              </p>
              {dsParse.warnings.map((w, i) => (
                <p className="hint-line" key={`ds-warn-${i}`}>提醒：{w}</p>
              ))}
              <span className="field__label">选择要导入的会话</span>
              <div className="entry-list" data-testid="p08-deepseek-sessions">
                {dsParse.sessions.map((sess) => {
                  const checked = dsSelected.includes(sess.id);
                  return (
                    <button type="button" key={sess.id} role="checkbox" aria-checked={checked}
                      className="provider-row pressable" data-testid={`p08-deepseek-session-${sess.id}`}
                      onClick={() => setDsSelected((prev) =>
                        checked ? prev.filter((x) => x !== sess.id) : [...prev, sess.id])}>
                      <Icon name={checked ? "check" : "circle-plus"} size={20} />
                      <span className="provider-row__text">
                        <span className="provider-row__name">{sess.title || "未命名会话"}</span>
                        <span className="provider-row__meta">
                          {sess.messageCount} 条消息 · {sess.rows.length} 条气泡
                          {sess.mediaCounts.image + sess.mediaCounts.voice + sess.mediaCounts.video > 0
                            ? ` · 媒体 ${sess.mediaCounts.image + sess.mediaCounts.voice + sess.mediaCounts.video} 个`
                            : ""}
                          {sess.mediaSkipped > 0 ? ` · 跳过媒体 ${sess.mediaSkipped} 个` : ""}
                          {sess.branchDropped > 0 ? ` · 分支丢弃 ${sess.branchDropped} 条` : ""}
                        </span>
                      </span>
                    </button>
                  );
                })}
              </div>
              <span className="field__label">导入到</span>
              <div className="segmented" data-testid="p08-deepseek-mode">
                <SegmentedThumb />
                {([
                  ["merge-new", "合并为新朋友"],
                  ["merge-existing", "合并到已有朋友"],
                  ["per-session", "每会话一位新朋友"],
                ] as const).map(([v, label]) => (
                  <button key={v} type="button"
                    className={`segmented__item ${dsMode === v ? "is-active" : ""}`}
                    data-testid={`p08-deepseek-mode-${v}`} aria-pressed={dsMode === v}
                    onClick={() => setDsMode(v)}>{label}</button>
                ))}
              </div>
              {dsMode === "merge-new" ? (
                <label className="field"><span className="field__label">新朋友名字（重名自动加后缀）</span>
                  <input className="field__input" value={dsNewName} maxLength={40} autoComplete="off"
                    data-testid="p08-deepseek-new-name"
                    onChange={(e) => setDsNewName(e.target.value)} /></label>
              ) : null}
              {dsMode === "merge-existing" ? (
                dsFriends.length === 0 ? (
                  <p className="hint-line" data-testid="p08-deepseek-no-friends">
                    还没有已有朋友，请改选「合并为新朋友」。
                  </p>
                ) : (
                  <SelectSheet
                    title="选择已有朋友"
                    ariaLabel="合并到的已有朋友"
                    testId="p08-deepseek-existing"
                    value={dsExistingId}
                    placeholder="选择一位朋友"
                    options={dsFriends.map((f) => ({
                      value: f.id,
                      label: f.remark || f.name,
                      hint: f.remark ? f.name : undefined,
                    }))}
                    onChange={setDsExistingId}
                  />
                )
              ) : null}
              {dsMode === "per-session" ? (
                <p className="hint-line">每个会话新建一位朋友，名字取会话标题（截 40 字，重名自动加后缀）。</p>
              ) : null}
              <p className="hint-line" data-testid="p08-deepseek-merge-stats">
                {dsMode === "per-session"
                  ? `将新建 ${dsPlan.groups.length} 位朋友、写入 ${dsPlan.mergedRows} 条（包内去重 ${dsPlan.dedupedInPackage} 条）。`
                  : `所选会话按时间合并为一条记录：${dsPlan.mergedRows} 条（包内去重 ${dsPlan.dedupedInPackage} 条；与已有记录同时间同内容重复的，导入时一并跳过）。`}
                记忆仅抽取每位朋友最近 {DEEPSEEK_LIMITS.memoryRowsPerFriend} 条文本
                （预计 {dsPlan.groups.reduce((n, g) => n + g.memoryPlanned, 0)} 条），不灌全文、朋友间隔离。
                账号信息（user.json）不读取、不落库。
              </p>
              {dsMode !== "per-session" ? bindingPicker : null}
              <div className="form-actions">
                <button type="button" className="ghost-button" disabled={dsBusy}
                  data-testid="p08-deepseek-cancel"
                  onClick={() => setDsParse(null)}>取消</button>
                <button type="button" className={`primary-button${dsBusy ? " btn-loading" : ""}`}
                  disabled={dsBusy || dsSelectedSessions.length === 0 || dsPlan.mergedRows === 0}
                  data-testid="p08-deepseek-confirm"
                  onClick={() => void confirmDeepSeekImport()}>
                  {dsBusy ? "导入中…" : "确认导入"}
                </button>
              </div>
            </>
          )}
        </Sheet>
      ) : null}

      {dup ? (
        <Sheet onClose={() => setDup(null)} testId="p08-dup-dialog" closeOnMask={false} closeDisabled={busy} title={<>已有同网名朋友「{dup.name}」</>}>
            <div className="leave-actions">
              <button type="button" className="primary-button" disabled={busy} onClick={() => void confirmImport("replace")} data-testid="p08-dup-replace">
                覆盖（用导入内容替换他）
              </button>
              <button type="button" className="ghost-button" disabled={busy} onClick={() => void confirmImport("copy")} data-testid="p08-dup-copy">
                存为副本
              </button>
              <button type="button" className="ghost-button" disabled={busy} onClick={() => setDup(null)} data-testid="p08-dup-cancel">
                取消
              </button>
            </div>
        </Sheet>
      ) : null}
      {importError ? (
        <Sheet onClose={() => setImportError(null)} testId="p08-import-error" closeOnMask={false} title={<>导入失败</>}>
            <p className="form-error">{importError}</p>
            <div className="form-actions">
              <button type="button" className="ghost-button" onClick={() => setImportError(null)} data-testid="p08-import-error-ok">
                知道了
              </button>
            </div>
        </Sheet>
      ) : null}

    </section>
  );
}
