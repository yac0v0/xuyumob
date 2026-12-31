// DeepSeek 官方导出 zip（export_format_version=3）原生导入：前端本地解析、
// 预览确认后才经 Rust 命令 deepseek_import 事务落库。零 Token、不出网。
//
// 安全口径：
// - user.json 含账号信息：只按文件名跳过，绝不解压、不读正文、不落库、不进日志。
// - zip 只解压白名单条目（manifest / 会话索引 / chat_sessions/*.json /
//   被 FILE 片段引用的附件），条数/声明大小/实际解压大小/压缩比多重限额防 zip 炸弹；
//   路径穿越（../、绝对路径）条目拒绝解压。
// - 日志只记计数（调用方负责），本模块不打日志、不回传正文到预览统计之外。
//
// 映射口径：
// - 分支只取 current_message_id 沿 parent_id 回溯的主线，其余计入丢弃数。
// - REQUEST→user 气泡，RESPONSE→assistant 气泡，THINK→meta.thinking 折叠保留，
//   TOOL_SEARCH/TOOL_OPEN/未知片段丢弃计数。
// - FILE 附件：图片进 image 气泡（压缩复用 image.ts），语音进 voice 气泡（可播放），
//   视频存附件行（content=data URL + meta.attach{kind:video,poster}，封面+播放）；
//   非媒体/超限/缺失附件跳过计数，预览明示。
// - 时间 inserted_at；同会话内单调钳制（真实包 assistant 时间戳略早于 user，
//   不钳制会让落库排序把回复排到提问前）。
// - usage：accumulated_token_usage 原值映射 assistant 行 usageTotal
//   （usage_source 落 NULL，不冒充本应用 API 消耗、不进用量汇总）。
import { compressDataUrl } from "./image";

export const DEEPSEEK_LIMITS = {
  /** zip 文件本身上限 */
  zipBytes: 128 * 1024 * 1024,
  /** 中央目录条目数上限 */
  entries: 5000,
  /** 全部条目声明解压总大小上限（防炸弹的第一道门） */
  declaredTotalBytes: 512 * 1024 * 1024,
  /** 单个 JSON 条目解压上限 */
  jsonBytes: 64 * 1024 * 1024,
  /** 图片原文件上限（压缩后另有 8MB data URL 上限，与现有附件口径一致） */
  imageBytes: 20 * 1024 * 1024,
  /** 语音原文件上限（data URL 约 1.37 倍，须落在现有 8MB 附件上限内） */
  voiceBytes: 6 * 1024 * 1024,
  /** 视频原文件上限（整段 data URL 进库，过大跳过计数） */
  videoBytes: 16 * 1024 * 1024,
  /** 一次导入媒体 data URL 总字符上限（invoke 载荷与库膨胀双限） */
  mediaDataUrlChars: 64 * 1024 * 1024,
  /** 记忆抽取限量：每位朋友最多喂最近 N 条文本（分批在 Rust 侧），不灌全文 */
  memoryRowsPerFriend: 200,
} as const;

export type DeepSeekMediaKind = "image" | "voice" | "video";

export interface DeepSeekMedia {
  kind: DeepSeekMediaKind;
  name: string;
  size: number;
  mime: string;
  bytes: Uint8Array;
}

export interface DeepSeekRow {
  role: "user" | "assistant";
  /** 文本行正文；媒体行在 materialize 前为空串，字节在 media.bytes */
  content: string;
  contentType: "text" | "image" | "voice";
  meta: Record<string, unknown>;
  usageTotal: number | null;
  createdAt: number;
  /** 内容哈希（文本=正文 sha256，媒体=原文件字节 sha256），去重键成分 */
  contentHash: string;
  media?: DeepSeekMedia;
  /** 会话内顺序（合并排序同毫秒稳定序） */
  seq: number;
}

export interface DeepSeekSessionPreview {
  id: string;
  title: string;
  /** 朋友名候选：标题截 40 字（重名后缀由 Rust 落库时分配） */
  name: string;
  /** 主线消息数 */
  messageCount: number;
  totalMessages: number;
  branchDropped: number;
  toolDropped: number;
  unknownDropped: number;
  emptyDropped: number;
  mediaCounts: Record<DeepSeekMediaKind, number>;
  mediaSkipped: number;
  firstAt: number | null;
  lastAt: number | null;
  rows: DeepSeekRow[];
}

export interface DeepSeekParseResult {
  formatVersion: number;
  sessions: DeepSeekSessionPreview[];
  /** 索引里有、包里缺会话文件的会话数 */
  missingSessions: number;
  warnings: string[];
}

// ---------------------------------------------------------------------------
// zip 读取（泛化 persona-file.extractDocxText 的中央目录走法）
// ---------------------------------------------------------------------------

interface ZipEntry {
  name: string;
  method: number;
  compSize: number;
  size: number;
  localOff: number;
  flags: number;
}

function parseCentralDirectory(bytes: Uint8Array): ZipEntry[] {
  if (bytes.length > DEEPSEEK_LIMITS.zipBytes) {
    throw new Error(`导出包过大（上限 ${DEEPSEEK_LIMITS.zipBytes / 1024 / 1024}MB），已取消读取`);
  }
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  // EOCD 在文件尾 64KB 注释范围内倒找
  let eocd = -1;
  const floor = Math.max(0, bytes.length - 22 - 65536);
  for (let i = bytes.length - 22; i >= floor; i--) {
    if (view.getUint32(i, true) === 0x06054b50) { eocd = i; break; }
  }
  if (eocd < 0) throw new Error("不是有效的 zip 文件（找不到中央目录）");
  const count = view.getUint16(eocd + 10, true);
  const cdSize = view.getUint32(eocd + 12, true);
  let off = view.getUint32(eocd + 16, true);
  if (count === 0xffff || cdSize === 0xffffffff || off === 0xffffffff) {
    throw new Error("导出包为 Zip64 格式（体积过大），暂不支持导入");
  }
  if (count > DEEPSEEK_LIMITS.entries) {
    throw new Error(`导出包条目过多（${count}，上限 ${DEEPSEEK_LIMITS.entries}），已取消读取`);
  }
  if (off + cdSize > bytes.length) throw new Error("zip 中央目录损坏");
  const dec = new TextDecoder();
  const entries: ZipEntry[] = [];
  let declaredTotal = 0;
  for (let n = 0; n < count; n++) {
    if (off + 46 > bytes.length || view.getUint32(off, true) !== 0x02014b50) {
      throw new Error("zip 中央目录损坏");
    }
    const flags = view.getUint16(off + 8, true);
    const method = view.getUint16(off + 10, true);
    const compSize = view.getUint32(off + 20, true);
    const size = view.getUint32(off + 24, true);
    const nameLen = view.getUint16(off + 28, true);
    const extraLen = view.getUint16(off + 30, true);
    const commentLen = view.getUint16(off + 32, true);
    const localOff = view.getUint32(off + 42, true);
    if (compSize === 0xffffffff || size === 0xffffffff || localOff === 0xffffffff) {
      throw new Error("导出包为 Zip64 格式（体积过大），暂不支持导入");
    }
    const name = dec.decode(bytes.subarray(off + 46, off + 46 + nameLen));
    declaredTotal += size;
    if (declaredTotal > DEEPSEEK_LIMITS.declaredTotalBytes) {
      throw new Error("导出包解压后过大（疑似 zip 炸弹），已取消读取");
    }
    entries.push({ name, method, compSize, size, localOff, flags });
    off += 46 + nameLen + extraLen + commentLen;
  }
  return entries;
}

/** 路径安全：拒绝绝对路径与 .. 穿越；返回归一后的相对路径或 null。 */
function safeEntryPath(name: string): string | null {
  const norm = name.replace(/\\/g, "/");
  if (!norm || norm.startsWith("/") || /^[a-zA-Z]:/.test(norm)) return null;
  const parts = norm.split("/").filter((p) => p !== "" && p !== ".");
  if (parts.some((p) => p === "..")) return null;
  return parts.join("/");
}

async function extractEntry(bytes: Uint8Array, entry: ZipEntry, cap: number): Promise<Uint8Array> {
  if (entry.flags & 0x1) throw new Error("导出包条目已加密，无法导入");
  if (entry.size > cap) throw new Error(`条目过大（${entry.size} 字节）`);
  // 压缩比护栏：大条目高压缩比是炸弹形态（文本 JSON 正常比约 <20）
  if (entry.size > 10 * 1024 * 1024 && entry.compSize > 0 && entry.size / entry.compSize > 100) {
    throw new Error("导出包压缩比异常（疑似 zip 炸弹），已取消读取");
  }
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const lo = entry.localOff;
  if (lo + 30 > bytes.length || view.getUint32(lo, true) !== 0x04034b50) {
    throw new Error("zip 本地文件头损坏");
  }
  const lNameLen = view.getUint16(lo + 26, true);
  const lExtraLen = view.getUint16(lo + 28, true);
  const start = lo + 30 + lNameLen + lExtraLen;
  if (start + entry.compSize > bytes.length) throw new Error("zip 条目数据越界");
  const comp = bytes.subarray(start, start + entry.compSize);
  if (entry.method === 0) {
    if (comp.length !== entry.size) throw new Error("zip 条目大小不一致");
    return comp.slice();
  }
  if (entry.method !== 8) throw new Error(`zip 压缩方式不支持（${entry.method}）`);
  const stream = new Response(comp as BodyInit).body!.pipeThrough(
    new DecompressionStream("deflate-raw"),
  );
  // 流式封顶读取：实际解压超过声明/上限立即中止，不等整包进内存
  const reader = stream.getReader();
  const chunks: Uint8Array[] = [];
  let total = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    total += value.length;
    if (total > cap || total > entry.size) {
      await reader.cancel().catch(() => undefined);
      throw new Error("zip 条目实际解压大小超过声明（疑似 zip 炸弹），已取消读取");
    }
    chunks.push(value);
  }
  if (total !== entry.size) throw new Error("zip 条目大小不一致");
  const out = new Uint8Array(total);
  let pos = 0;
  for (const c of chunks) { out.set(c, pos); pos += c.length; }
  return out;
}

// ---------------------------------------------------------------------------
// 哈希 / 编码小工具
// ---------------------------------------------------------------------------

export async function sha256Hex(data: Uint8Array | string): Promise<string> {
  const bytes = typeof data === "string" ? new TextEncoder().encode(data) : data;
  const subtle = globalThis.crypto?.subtle;
  if (subtle) {
    const digest = await subtle.digest("SHA-256", bytes as BufferSource);
    return [...new Uint8Array(digest)].map((b) => b.toString(16).padStart(2, "0")).join("");
  }
  // 非安全上下文兜底：FNV-1a 64 位双路（确定性即可；与 Rust 侧 sha256
  // 计算的存量行键不一致时，去重靠落库 meta.importKey 兜底）
  let h1 = 0xcbf29ce484222325n;
  let h2 = 0x84222325cbf29ce4n;
  for (const b of bytes) {
    h1 = ((h1 ^ BigInt(b)) * 0x100000001b3n) & 0xffffffffffffffffn;
    h2 = ((h2 ^ BigInt(b ^ 0x5a)) * 0x100000001b3n) & 0xffffffffffffffffn;
  }
  return h1.toString(16).padStart(16, "0") + h2.toString(16).padStart(16, "0");
}

export function bytesToDataUrl(bytes: Uint8Array, mime: string): string {
  let binary = "";
  const chunk = 0x8000;
  for (let i = 0; i < bytes.length; i += chunk) {
    binary += String.fromCharCode(...bytes.subarray(i, i + chunk));
  }
  return `data:${mime};base64,${btoa(binary)}`;
}

const MIME_BY_EXT: Record<string, { kind: DeepSeekMediaKind; mime: string }> = {
  png: { kind: "image", mime: "image/png" },
  jpg: { kind: "image", mime: "image/jpeg" },
  jpeg: { kind: "image", mime: "image/jpeg" },
  gif: { kind: "image", mime: "image/gif" },
  webp: { kind: "image", mime: "image/webp" },
  bmp: { kind: "image", mime: "image/bmp" },
  avif: { kind: "image", mime: "image/avif" },
  heic: { kind: "image", mime: "image/heic" },
  heif: { kind: "image", mime: "image/heif" },
  svg: { kind: "image", mime: "image/svg+xml" },
  mp3: { kind: "voice", mime: "audio/mpeg" },
  m4a: { kind: "voice", mime: "audio/mp4" },
  aac: { kind: "voice", mime: "audio/aac" },
  wav: { kind: "voice", mime: "audio/wav" },
  ogg: { kind: "voice", mime: "audio/ogg" },
  oga: { kind: "voice", mime: "audio/ogg" },
  opus: { kind: "voice", mime: "audio/opus" },
  flac: { kind: "voice", mime: "audio/flac" },
  amr: { kind: "voice", mime: "audio/amr" },
  mp4: { kind: "video", mime: "video/mp4" },
  webm: { kind: "video", mime: "video/webm" },
  mov: { kind: "video", mime: "video/quicktime" },
  m4v: { kind: "video", mime: "video/x-m4v" },
  "3gp": { kind: "video", mime: "video/3gpp" },
};

function classifyMedia(fileName: string, isImage: boolean): { kind: DeepSeekMediaKind; mime: string } | null {
  const ext = fileName.split(".").pop()?.toLowerCase() ?? "";
  const hit = MIME_BY_EXT[ext];
  if (hit) return hit;
  if (isImage) return { kind: "image", mime: "image/png" };
  return null;
}

function mediaCap(kind: DeepSeekMediaKind): number {
  return kind === "image"
    ? DEEPSEEK_LIMITS.imageBytes
    : kind === "voice"
      ? DEEPSEEK_LIMITS.voiceBytes
      : DEEPSEEK_LIMITS.videoBytes;
}

// ---------------------------------------------------------------------------
// 会话 JSON → 气泡行
// ---------------------------------------------------------------------------

type Json = Record<string, unknown>;

function asRecord(v: unknown): Json | null {
  return v != null && typeof v === "object" && !Array.isArray(v) ? (v as Json) : null;
}
function asArray(v: unknown): unknown[] {
  return Array.isArray(v) ? v : [];
}
function asString(v: unknown): string {
  return typeof v === "string" ? v : "";
}
function parseTimeMs(v: unknown): number | null {
  if (typeof v !== "string") return null;
  const t = Date.parse(v);
  return Number.isFinite(t) ? t : null;
}
export function truncateName(title: string): string {
  const chars = [...title.trim()];
  return chars.slice(0, 40).join("");
}

interface AttachmentRef {
  entryPath: string;
  fileName: string;
  isImage: boolean;
}

async function sessionToPreview(
  session: Json,
  resolveAttachment: (ref: AttachmentRef) => Promise<DeepSeekMedia | "skipped">,
): Promise<DeepSeekSessionPreview> {
  const id = asString(session.id);
  const title = asString(session.title).trim();
  const messages = asArray(session.messages)
    .map(asRecord)
    .filter((m): m is Json => m != null);
  const byId = new Map<number, Json>();
  for (const m of messages) {
    if (typeof m.id === "number") byId.set(m.id, m);
  }
  // 主线：current_message_id 沿 parent_id 回溯（防环）
  const mainline: Json[] = [];
  const seen = new Set<number>();
  let cursor: number | null =
    typeof session.current_message_id === "number" ? session.current_message_id : null;
  if (cursor != null && !byId.has(cursor)) cursor = null;
  if (cursor == null && messages.length > 0 && typeof session.current_message_id === "number") {
    // current 指向不存在的消息：退到时间最晚一条的主线，不整包失败
    const sorted = [...messages].sort(
      (a, b) => (parseTimeMs(a.inserted_at) ?? 0) - (parseTimeMs(b.inserted_at) ?? 0),
    );
    const last = sorted[sorted.length - 1];
    cursor = typeof last.id === "number" ? last.id : null;
  }
  while (cursor != null && !seen.has(cursor)) {
    seen.add(cursor);
    const msg = byId.get(cursor);
    if (!msg) break;
    mainline.push(msg);
    cursor = typeof msg.parent_id === "number" ? msg.parent_id : null;
  }
  mainline.reverse();

  const rows: DeepSeekRow[] = [];
  const mediaCounts: Record<DeepSeekMediaKind, number> = { image: 0, voice: 0, video: 0 };
  let toolDropped = 0;
  let unknownDropped = 0;
  let emptyDropped = 0;
  let mediaSkipped = 0;
  let seq = 0;
  let lastAt = parseTimeMs(session.inserted_at) ?? 0;

  for (const msg of mainline) {
    const roleRaw = asString(msg.role).toUpperCase();
    const role: "user" | "assistant" | null =
      roleRaw === "USER" ? "user" : roleRaw === "ASSISTANT" ? "assistant" : null;
    if (!role) { unknownDropped += 1; continue; }
    // 单调钳制：真实包 assistant inserted_at 略早于同轮 user
    const at = Math.max(parseTimeMs(msg.inserted_at) ?? lastAt, lastAt);
    lastAt = at;
    const fragments = asArray(msg.fragments).map(asRecord).filter((f): f is Json => f != null);
    const thinkParts: string[] = [];
    const msgRows: DeepSeekRow[] = [];
    let textBuf: string[] = [];
    const flushText = async () => {
      const content = textBuf.join("\n\n").trim();
      textBuf = [];
      if (!content) return;
      msgRows.push({
        role,
        content,
        contentType: "text",
        meta: { importSource: "deepseek" },
        usageTotal: null,
        createdAt: at,
        contentHash: await sha256Hex(content),
        seq: seq++,
      });
    };
    for (const frag of fragments) {
      const type = asString(frag.type).toUpperCase();
      if (type === "REQUEST" || type === "RESPONSE") {
        const content = asString(frag.content);
        if (content.trim()) textBuf.push(content.trim());
      } else if (type === "THINK") {
        const content = asString(frag.content).trim();
        if (content) thinkParts.push(content);
      } else if (type === "FILE") {
        await flushText();
        for (const fileRaw of asArray(frag.files)) {
          const file = asRecord(fileRaw);
          if (!file) { mediaSkipped += 1; continue; }
          const fileName = asString(file.file_name) || "附件";
          const exportPath = asString(file.export_path);
          const fallbackPath = `chat_sessions/${id}_files/${asString(file.id)}_${fileName}`;
          const entryPath = safeEntryPath(exportPath) ?? fallbackPath;
          const media = await resolveAttachment({
            entryPath,
            fileName,
            isImage: file.is_image === true,
          });
          if (media === "skipped") { mediaSkipped += 1; continue; }
          mediaCounts[media.kind] += 1;
          msgRows.push({
            role,
            content: "",
            contentType: media.kind === "image" ? "image" : media.kind === "voice" ? "voice" : "text",
            meta: {
              importSource: "deepseek",
              attach: { kind: media.kind, name: media.name, size: media.size },
            },
            usageTotal: null,
            createdAt: at,
            contentHash: await sha256Hex(media.bytes),
            media,
            seq: seq++,
          });
        }
      } else if (type.startsWith("TOOL_")) {
        toolDropped += 1;
      } else {
        unknownDropped += 1;
      }
    }
    await flushText();
    if (msgRows.length === 0 && thinkParts.length > 0 && role === "assistant") {
      // 只有思考没有正文：保留思考折叠行（空正文 + meta.thinking）
      msgRows.push({
        role,
        content: "",
        contentType: "text",
        meta: { importSource: "deepseek" },
        usageTotal: null,
        createdAt: at,
        contentHash: await sha256Hex(thinkParts.join("\n\n")),
        seq: seq++,
      });
    }
    if (msgRows.length === 0) { emptyDropped += 1; continue; }
    if (thinkParts.length > 0) {
      const target = [...msgRows].reverse().find((r) => r.contentType === "text" && !r.media)
        ?? msgRows[msgRows.length - 1];
      target.meta = { ...target.meta, thinking: thinkParts.join("\n\n") };
    }
    if (role === "assistant") {
      const usage = msg.accumulated_token_usage;
      if (typeof usage === "number" && Number.isFinite(usage) && usage > 0) {
        const target = [...msgRows].reverse().find((r) => r.contentType === "text" && !r.media)
          ?? msgRows[msgRows.length - 1];
        target.usageTotal = Math.round(usage);
      }
    }
    rows.push(...msgRows);
  }

  return {
    id,
    title,
    name: truncateName(title) || "未命名会话",
    messageCount: mainline.length,
    totalMessages: messages.length,
    branchDropped: Math.max(0, messages.length - mainline.length),
    toolDropped,
    unknownDropped,
    emptyDropped,
    mediaCounts,
    mediaSkipped,
    firstAt: rows.length ? rows[0].createdAt : null,
    lastAt: rows.length ? rows[rows.length - 1].createdAt : null,
    rows,
  };
}

// ---------------------------------------------------------------------------
// 整包解析
// ---------------------------------------------------------------------------

export async function parseDeepSeekZip(buf: ArrayBuffer | Uint8Array): Promise<DeepSeekParseResult> {
  const bytes = buf instanceof Uint8Array ? buf : new Uint8Array(buf);
  const entries = parseCentralDirectory(bytes);
  const byPath = new Map<string, ZipEntry>();
  for (const e of entries) {
    const path = safeEntryPath(e.name);
    if (!path || path.endsWith("/")) continue;
    // user.json：账号信息，绝不解压（连条目表都不进后续流程）
    if (path === "user.json") continue;
    if (!byPath.has(path)) byPath.set(path, e);
  }
  const readJson = async (path: string): Promise<unknown> => {
    const entry = byPath.get(path);
    if (!entry) throw new Error(`导出包缺少 ${path}，不是 DeepSeek 数据导出包`);
    const raw = await extractEntry(bytes, entry, DEEPSEEK_LIMITS.jsonBytes);
    try {
      return JSON.parse(new TextDecoder().decode(raw));
    } catch {
      throw new Error(`导出包 ${path} 不是有效 JSON`);
    }
  };

  const manifest = asRecord(await readJson("manifest.json"));
  const formatVersion = manifest?.export_format_version;
  if (formatVersion !== 3) {
    throw new Error(
      `不支持的 DeepSeek 导出格式版本（${String(formatVersion ?? "未知")}，仅支持 3）`,
    );
  }

  const warnings: string[] = [];
  let indexIds: string[] = [];
  if (byPath.has("chat_session_index.json")) {
    const index = await readJson("chat_session_index.json");
    indexIds = asArray(index)
      .map((x) => asString(asRecord(x)?.id))
      .filter(Boolean);
  } else {
    warnings.push("导出包缺少会话索引，已按包内会话文件顺序导入。");
  }
  const sessionPaths = new Map<string, string>();
  for (const path of byPath.keys()) {
    const m = path.match(/^chat_sessions\/([^/]+)\.json$/);
    if (m) sessionPaths.set(m[1], path);
  }
  const orderedIds = [...indexIds.filter((id) => sessionPaths.has(id))];
  const missingSessions = indexIds.filter((id) => !sessionPaths.has(id)).length;
  for (const id of sessionPaths.keys()) {
    if (!orderedIds.includes(id)) orderedIds.push(id);
  }
  if (orderedIds.length === 0) throw new Error("导出包里没有可导入的会话");

  const resolveAttachment = async (ref: AttachmentRef): Promise<DeepSeekMedia | "skipped"> => {
    const cls = classifyMedia(ref.fileName, ref.isImage);
    if (!cls) return "skipped"; // 非媒体文件：现有附件不存文件本体，跳过计数
    const entry = byPath.get(ref.entryPath);
    if (!entry) return "skipped";
    if (entry.size > mediaCap(cls.kind)) return "skipped"; // 超限不解压、跳过计数
    try {
      const data = await extractEntry(bytes, entry, mediaCap(cls.kind));
      return { kind: cls.kind, name: ref.fileName, size: data.length, mime: cls.mime, bytes: data };
    } catch {
      return "skipped";
    }
  };

  const sessions: DeepSeekSessionPreview[] = [];
  for (const id of orderedIds) {
    const raw = await readJson(sessionPaths.get(id)!);
    const session = asRecord(raw);
    if (!session) { warnings.push("有会话文件格式异常，已跳过。"); continue; }
    if (!asString(session.id)) session.id = id;
    sessions.push(await sessionToPreview(session, resolveAttachment));
  }
  if (sessions.length === 0) throw new Error("导出包里没有可导入的会话");
  return { formatVersion: 3, sessions, missingSessions, warnings };
}

// ---------------------------------------------------------------------------
// 导入计划：勾选会话 × 目标角色（合并新建 / 合并已有 / 每会话新建）
// ---------------------------------------------------------------------------

export type DeepSeekTargetMode = "merge-new" | "merge-existing" | "per-session";

export interface DeepSeekGroupPlan {
  /** 已有朋友 id（merge-existing 时非空） */
  existingFriendId: string | null;
  /** 新建朋友名（merge-new / per-session 时非空，重名后缀 Rust 分配） */
  newFriendName: string | null;
  rows: DeepSeekRow[];
  /** 组内包内去重条数（同时间+同角色+同内容哈希） */
  dedupedInPackage: number;
  /** 预计记忆抽取条数（最近 N 条文本，实际以落库插入为准） */
  memoryPlanned: number;
}

export interface DeepSeekPlan {
  groups: DeepSeekGroupPlan[];
  /** 合并后总行数（去重后） */
  mergedRows: number;
  dedupedInPackage: number;
  mediaCounts: Record<DeepSeekMediaKind, number>;
  mediaSkipped: number;
  toolDropped: number;
  branchDropped: number;
}

function dedupeAndSort(rows: DeepSeekRow[]): { rows: DeepSeekRow[]; deduped: number } {
  const sorted = [...rows].sort(
    (a, b) => a.createdAt - b.createdAt || a.seq - b.seq,
  );
  const seen = new Set<string>();
  const out: DeepSeekRow[] = [];
  let deduped = 0;
  for (const row of sorted) {
    const key = `${row.createdAt}|${row.role}|${row.contentHash}`;
    if (seen.has(key)) { deduped += 1; continue; }
    seen.add(key);
    out.push(row);
  }
  return { rows: out, deduped };
}

function memoryPlannedOf(rows: DeepSeekRow[]): number {
  const textRows = rows.filter((r) => !r.media && r.content.trim()).length;
  return Math.min(DEEPSEEK_LIMITS.memoryRowsPerFriend, textRows);
}

export function planDeepSeekImport(
  selected: DeepSeekSessionPreview[],
  mode: DeepSeekTargetMode,
  opts: { newFriendName?: string; existingFriendId?: string | null },
): DeepSeekPlan {
  const mediaCounts: Record<DeepSeekMediaKind, number> = { image: 0, voice: 0, video: 0 };
  let mediaSkipped = 0;
  let toolDropped = 0;
  let branchDropped = 0;
  for (const s of selected) {
    mediaCounts.image += s.mediaCounts.image;
    mediaCounts.voice += s.mediaCounts.voice;
    mediaCounts.video += s.mediaCounts.video;
    mediaSkipped += s.mediaSkipped;
    toolDropped += s.toolDropped;
    branchDropped += s.branchDropped;
  }
  const groups: DeepSeekGroupPlan[] = [];
  if (mode === "per-session") {
    for (const s of selected) {
      const { rows, deduped } = dedupeAndSort(s.rows);
      groups.push({
        existingFriendId: null,
        newFriendName: s.name,
        rows,
        dedupedInPackage: deduped,
        memoryPlanned: memoryPlannedOf(rows),
      });
    }
  } else {
    // 多会话合并同一角色：全部行按时间合并排序，组内去重
    // seq 跨会话需全局稳定序：按会话勾选顺序重排 seq 基数
    const all: DeepSeekRow[] = [];
    selected.forEach((s, i) => {
      for (const r of s.rows) all.push({ ...r, seq: i * 1_000_000 + r.seq });
    });
    const { rows, deduped } = dedupeAndSort(all);
    groups.push({
      existingFriendId: mode === "merge-existing" ? (opts.existingFriendId ?? null) : null,
      newFriendName:
        mode === "merge-new"
          ? truncateName(opts.newFriendName ?? "") || selected[0]?.name || "DeepSeek 导入"
          : null,
      rows,
      dedupedInPackage: deduped,
      memoryPlanned: memoryPlannedOf(rows),
    });
  }
  return {
    groups,
    mergedRows: groups.reduce((n, g) => n + g.rows.length, 0),
    dedupedInPackage: groups.reduce((n, g) => n + g.dedupedInPackage, 0),
    mediaCounts,
    mediaSkipped,
    toolDropped,
    branchDropped,
  };
}

// ---------------------------------------------------------------------------
// 落库载荷物化：图片压缩、语音/视频 data URL、视频封面、媒体总量限额
// ---------------------------------------------------------------------------

export interface DeepSeekPayloadRow {
  role: "user" | "assistant";
  content: string;
  contentType: "text" | "image" | "voice";
  meta: string | null;
  usageTotal: number | null;
  createdAt: number;
  contentHash: string;
}

export interface DeepSeekPayloadGroup {
  existingFriendId: string | null;
  newFriendName: string | null;
  rows: DeepSeekPayloadRow[];
}

export interface DeepSeekImportPayload {
  groups: DeepSeekPayloadGroup[];
}

export interface DeepSeekImportResult {
  friendIds: string[];
  createdFriends: number;
  insertedRows: number;
  dedupedRows: number;
  memoryFedRows: number;
}

/** 视频封面：取首帧画布截图（失败返回 null，不阻断导入）。 */
async function extractVideoPoster(dataUrl: string): Promise<string | null> {
  try {
    const video = document.createElement("video");
    // jsdom/不支持该容器的环境 canPlayType 为空：直接放弃封面，不等超时
    const mime = dataUrl.slice(5, dataUrl.indexOf(";"));
    if (typeof video.canPlayType !== "function" || !video.canPlayType(mime)) return null;
    video.muted = true;
    video.playsInline = true;
    video.preload = "metadata";
    const ready = new Promise<boolean>((resolve) => {
      const timer = setTimeout(() => resolve(false), 3000);
      video.onloadeddata = () => { clearTimeout(timer); resolve(true); };
      video.onerror = () => { clearTimeout(timer); resolve(false); };
    });
    video.src = dataUrl;
    if (!(await ready) || !video.videoWidth) return null;
    video.currentTime = Math.min(0.1, (video.duration || 1) / 2);
    await new Promise<void>((resolve) => {
      const timer = setTimeout(resolve, 1500);
      video.onseeked = () => { clearTimeout(timer); resolve(); };
    });
    const scale = Math.min(1, 480 / video.videoWidth);
    const canvas = document.createElement("canvas");
    canvas.width = Math.max(1, Math.round(video.videoWidth * scale));
    canvas.height = Math.max(1, Math.round(video.videoHeight * scale));
    const ctx = canvas.getContext("2d");
    if (!ctx) return null;
    ctx.drawImage(video, 0, 0, canvas.width, canvas.height);
    const poster = canvas.toDataURL("image/jpeg", 0.7);
    return poster.length > 300 * 1024 ? null : poster;
  } catch {
    return null;
  }
}

export async function materializeDeepSeekPlan(
  plan: DeepSeekPlan,
): Promise<{ payload: DeepSeekImportPayload; mediaSkippedOverTotal: number }> {
  let mediaChars = 0;
  let mediaSkippedOverTotal = 0;
  const groups: DeepSeekPayloadGroup[] = [];
  for (const group of plan.groups) {
    const rows: DeepSeekPayloadRow[] = [];
    for (const row of group.rows) {
      let content = row.content;
      let meta = row.meta;
      if (row.media) {
        const rawUrl = bytesToDataUrl(row.media.bytes, row.media.mime);
        if (row.media.kind === "image") {
          // 复用现有压缩管线（≤1600px JPEG）；压缩失败/解码无响应超时退回原图
          const compressed = await Promise.race([
            compressDataUrl(rawUrl).catch(() => null),
            new Promise<null>((resolve) => setTimeout(() => resolve(null), 4000)),
          ]);
          content = compressed?.full || rawUrl;
          if (content.length > 8 * 1024 * 1024) { mediaSkippedOverTotal += 1; continue; }
        } else if (row.media.kind === "video") {
          content = rawUrl;
          const poster = await extractVideoPoster(rawUrl);
          if (poster) {
            const attach = { ...(meta.attach as Record<string, unknown>), poster };
            meta = { ...meta, attach };
          }
        } else {
          content = rawUrl;
        }
        if (mediaChars + content.length > DEEPSEEK_LIMITS.mediaDataUrlChars) {
          mediaSkippedOverTotal += 1;
          continue;
        }
        mediaChars += content.length;
      }
      rows.push({
        role: row.role,
        content,
        contentType: row.contentType,
        meta: JSON.stringify(meta),
        usageTotal: row.usageTotal,
        createdAt: row.createdAt,
        contentHash: row.contentHash,
      });
    }
    groups.push({
      existingFriendId: group.existingFriendId,
      newFriendName: group.newFriendName,
      rows,
    });
  }
  return { payload: { groups }, mediaSkippedOverTotal };
}
