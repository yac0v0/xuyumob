// 中央日志器（前端）：环形缓冲 + 顺序落盘到 Rust 本地日志文件（log_line，
// Rust 侧 append_log 轮转+打码），导出时与后端全量日志合并并整体再打码。
// 纪律：条目只记模块/事件/指标（计数、状态、耗时、token 估算），不记人设、
// 聊天正文与 API Key；写入前本层先打码，Rust 落盘再打码，导出第三次打码。
import { invoke } from "@tauri-apps/api/core";

export type LogLevel = "DEBUG" | "INFO" | "WARN" | "ERROR";

export interface LogEntry {
  /** ISO 时间 */
  ts: string;
  level: LogLevel;
  module: string;
  event: string;
  detail: Record<string, unknown>;
}

export const LOG_RING_CAPACITY = 1000;
const DETAIL_STRING_MAX = 500;
const DETAIL_ARRAY_MAX = 20;
const DETAIL_DEPTH_MAX = 4;

const ring: LogEntry[] = [];

// ---------------------------------------------------------------------------
// 打码：与 Rust export_scan/providers::redact_secrets 同形态口径的前端镜像。
// 命中段整段换 [REDACTED]；占位示例（your-…/xxxx…）不误伤。
// ---------------------------------------------------------------------------
const REDACT_PATTERNS: RegExp[] = [
  /-----BEGIN [A-Z ]*PRIVATE KEY-----/g,
  /\bsk-(?:proj-|ant-|live-)?[A-Za-z0-9_-]{16,}/g,
  /\b(?:sk|rk)_live_[A-Za-z0-9]{16,}|\bwhsec_[A-Za-z0-9]{16,}|\b(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{20,}|\bgithub_pat_[A-Za-z0-9_]{20,}|\bAKIA[0-9A-Z]{16}\b|\bAIza[A-Za-z0-9_-]{30,}|\bxox[baprs]-[A-Za-z0-9-]{10,}|\bglpat-[A-Za-z0-9_-]{16,}|\bhf_[A-Za-z0-9]{30,}|\bnpm_[A-Za-z0-9]{30,}|\bGOCSPX-[A-Za-z0-9_-]{20,}|\bya29\.[A-Za-z0-9_-]{20,}/g,
  /\beyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}/g,
  /\b(?:bearer|basic)\s+[A-Za-z0-9._~+/=-]{12,}/gi,
  /\bauthorization\s*[:=：]\s*(?:basic\s+)?[A-Za-z0-9._~+/=-]{16,}/gi,
  /\b(?:api[_-]?key|apikey|x-api-key|access[_-]?token|auth[_-]?token|client[_-]?secret|secret[_-]?key|password|passwd|pwd|token|secret)\s*\\?["']?\s*[:=：]\s*\\?["']?[A-Za-z0-9._~+/=-]{8,}/gi,
  /(?:密钥|密码|口令|令牌)\s*(?:是|为)?\s*[:：=]\s*\\?["']?[A-Za-z0-9._~+/=-]{8,}/g,
  /[a-zA-Z][a-zA-Z0-9+.-]*:\/\/[^\s/@:]+:[^\s/@]{4,}@[^\s/"'<>]+/g,
  /[?&#](?:api[_-]?key|access[_-]?token|auth[_-]?token|token|secret|password|pwd|auth|key)=[A-Za-z0-9._~+/=-]{12,}/gi,
  /[A-Za-z]:\\{1,2}(?:[^\s\\"'<>|]+\\{1,2})+[^\s\\"'<>|]*/g,
  /(?:\/Users\/|\/home\/|\/root\/|\/data\/data\/|\/data\/user\/|\/sdcard\/|\/storage\/emulated\/\d+\/)[A-Za-z0-9._-]+(?:\/[^\s"'<>]*)?|file:\/\/\/[^\s"'<>]+/g,
];

function isPlaceholderHit(matched: string): boolean {
  const lower = matched.toLowerCase();
  if (lower.includes("example.com") || lower.includes("@localhost")) return true;
  const value = lower.includes("=")
    ? lower.slice(lower.indexOf("=") + 1)
    : lower.includes(":")
      ? lower.slice(lower.indexOf(":") + 1)
      : lower;
  const body = value.trim().replace(/^["'\\]+|["'\\]+$/g, "").replace(/^(bearer|basic)\s+/, "");
  return /^(your[-_]|yourapi|yourkey|example|placeholder|redacted|changeme|xxxx|0000|<|\*)/.test(body)
    || body.includes("placeholder")
    || /^[x*•·._-]+$/.test(body);
}

/** 文本打码：密钥形态/本机路径整段替换；疑似密钥长串（≥40 大小写+数字混合）同样替换。 */
export function redactLogText(text: string): string {
  let out = text;
  for (const re of REDACT_PATTERNS) {
    out = out.replace(re, (m) => (isPlaceholderHit(m) ? m : "[REDACTED]"));
  }
  out = out.replace(/[A-Za-z0-9_+=\/-]{40,}/g, (m) =>
    /[A-Z]/.test(m) && /[a-z]/.test(m) && /[0-9]/.test(m) ? "[REDACTED]" : m,
  );
  return out;
}

// 敏感键名：注意 promptTokens/totalTokens 等用量字段不得误伤（token 后带 s 的计数键放行）。
const SENSITIVE_KEY =
  /api[_-]?key|apikey|access[_-]?token|auth[_-]?token|refresh[_-]?token|id[_-]?token|secret|password|passwd|credential|private[_-]?key|authorization/i;
const SENSITIVE_KEY_EXACT = new Set(["token", "auth", "pwd", "key", "apiKey"]);

/** 详情净化：敏感键名整值打码、字符串打码+截断、数组/深度封顶、非有限数归 null。 */
export function scrubLogDetail(value: unknown, depth = 0): unknown {
  if (value == null || typeof value === "boolean") return value ?? null;
  if (typeof value === "number") return Number.isFinite(value) ? value : null;
  if (typeof value === "string") {
    const clean = redactLogText(value);
    return clean.length > DETAIL_STRING_MAX ? `${clean.slice(0, DETAIL_STRING_MAX)}…` : clean;
  }
  if (Array.isArray(value)) {
    if (depth >= DETAIL_DEPTH_MAX) return "[…]";
    return value.slice(0, DETAIL_ARRAY_MAX).map((v) => scrubLogDetail(v, depth + 1));
  }
  if (typeof value === "object") {
    if (depth >= DETAIL_DEPTH_MAX) return "{…}";
    const out: Record<string, unknown> = {};
    for (const [k, v] of Object.entries(value as Record<string, unknown>)) {
      const sensitive = SENSITIVE_KEY.test(k) || SENSITIVE_KEY_EXACT.has(k);
      out[k] = sensitive && v != null && v !== "" ? "[REDACTED]" : scrubLogDetail(v, depth + 1);
    }
    return out;
  }
  return String(value);
}

// ---------------------------------------------------------------------------
// 落盘队列：顺序 invoke log_line（保序），失败静默（非 Tauri 环境/测试）。
// ---------------------------------------------------------------------------
type LogSink = (entry: LogEntry) => Promise<void>;
const defaultSink: LogSink = async (entry) => {
  const detail = Object.keys(entry.detail).length > 0 ? ` ${JSON.stringify(entry.detail)}` : "";
  await invoke<void>("log_line", {
    level: entry.level,
    message: `[${entry.module}] ${entry.event}${detail}`,
  });
};
let sink: LogSink = defaultSink;
let pending: Promise<void> = Promise.resolve();
let pendingCount = 0;
const PENDING_MAX = 200;

/** 测试注入落盘替身；传 null 恢复默认（Rust log_line）。 */
export function setLogSinkForTest(next: LogSink | null): void {
  sink = next ?? defaultSink;
}

export function logEvent(
  level: LogLevel,
  module: string,
  event: string,
  detail: Record<string, unknown> = {},
): LogEntry {
  const entry: LogEntry = {
    ts: new Date().toISOString(),
    level,
    module,
    event,
    detail: scrubLogDetail(detail) as Record<string, unknown>,
  };
  ring.push(entry);
  if (ring.length > LOG_RING_CAPACITY) ring.splice(0, ring.length - LOG_RING_CAPACITY);
  if (pendingCount < PENDING_MAX) {
    pendingCount += 1;
    pending = pending
      .then(() => sink(entry))
      .catch(() => undefined)
      .finally(() => {
        pendingCount -= 1;
      });
  }
  return entry;
}

export const logDebug = (module: string, event: string, detail?: Record<string, unknown>) =>
  logEvent("DEBUG", module, event, detail);
export const logInfo = (module: string, event: string, detail?: Record<string, unknown>) =>
  logEvent("INFO", module, event, detail);
export const logWarn = (module: string, event: string, detail?: Record<string, unknown>) =>
  logEvent("WARN", module, event, detail);
export const logError = (module: string, event: string, detail?: Record<string, unknown>) =>
  logEvent("ERROR", module, event, detail);

/** 等待已排队条目落盘（导出前调用；超时不阻塞导出）。 */
export async function flushLogs(timeoutMs = 3000): Promise<void> {
  await Promise.race([
    pending,
    new Promise<void>((resolve) => setTimeout(resolve, timeoutMs)),
  ]);
}

export function logRingSnapshot(): LogEntry[] {
  return [...ring];
}

export function clearLogRingForTest(): void {
  ring.length = 0;
}

export function formatLogEntry(entry: LogEntry): string {
  const detail = Object.keys(entry.detail).length > 0 ? ` ${JSON.stringify(entry.detail)}` : "";
  return `${entry.ts} ${entry.level} [${entry.module}] ${entry.event}${detail}`;
}

// ---------------------------------------------------------------------------
// 导出：前端环形缓冲 + Rust 全量文件日志合并，整体再打码后分享/下载。
// ---------------------------------------------------------------------------
export function buildLogExportText(opts: {
  backendText?: string;
  entries?: LogEntry[];
  appVersion?: string;
  exportedAt?: Date;
}): string {
  const entries = opts.entries ?? logRingSnapshot();
  const lines = [
    "絮语 Xuyu 运行日志导出",
    `导出时间 ${(opts.exportedAt ?? new Date()).toISOString()}`,
    `应用版本 ${opts.appVersion ?? "未知"}`,
    "说明：仅含模块事件与指标（计数/状态/耗时/token 估算与 API usage），不含人设、聊天正文与 API Key；写入与导出均已打码。",
    "",
    `— 前端环形缓冲（最近 ${entries.length} 条）—`,
    ...entries.map(formatLogEntry),
    "",
    "— 本地日志文件（Rust，含轮转）—",
    (opts.backendText ?? "").trimEnd() || "（无后端日志或读取失败）",
    "",
  ];
  return redactLogText(lines.join("\n"));
}

export interface LogExportResult {
  fileName: string;
  bytes: number;
  shared: boolean;
  /** 保存到本机时的完整落点路径（分享时为空） */
  savedPath?: string;
}

export type LogExportDestination = "save" | "share";

/** 当前系统能否应用内分享文件（WebView 多数不支持，界面据此禁用分享选项）。 */
export function canShareLogFile(): boolean {
  const nav = navigator as Navigator & {
    canShare?: (data: { files: File[] }) => boolean;
    share?: (data: { files: File[]; title: string }) => Promise<void>;
  };
  try {
    const probe = new File([""], "xuyu-logs.log", { type: "text/plain" });
    return Boolean(nav.canShare?.({ files: [probe] }) && nav.share);
  } catch {
    return false;
  }
}

/**
 * 导出日志文件，目的地由用户选（实机反馈：旧 blob 下载在 WebView 无落点，
 * 报成功却找不到文件——已删除该路径）：
 * - save：Rust 落盘应用数据目录 exports/ 并回完整路径，界面明示落点；
 * - share：系统分享（不支持时明确报错，不假装成功）。
 */
export async function exportLogs(
  appVersion?: string,
  destination: LogExportDestination = "save",
): Promise<LogExportResult> {
  logInfo("app", "log_export_requested", { ringEntries: ring.length, destination });
  await flushLogs();
  let backendText = "";
  try {
    backendText = await invoke<string>("log_export");
  } catch {
    backendText = "";
  }
  const text = buildLogExportText({ backendText, appVersion });
  if (destination === "share") {
    const stamp = new Date().toISOString().replace(/[:.]/g, "-").slice(0, 19);
    const fileName = `xuyu-logs-${stamp}.log`;
    const file = new File([text], fileName, { type: "text/plain;charset=utf-8" });
    const nav = navigator as Navigator & {
      canShare?: (data: { files: File[] }) => boolean;
      share?: (data: { files: File[]; title: string }) => Promise<void>;
    };
    if (!nav.canShare?.({ files: [file] }) || !nav.share) {
      throw new Error("当前系统不支持应用内分享，请改选「保存到本机」");
    }
    await nav.share({ files: [file], title: "絮语运行日志" });
    return { fileName, bytes: file.size, shared: true };
  }
  const saved = await invoke<{ fileName: string; savedPath: string; sizeBytes: number }>(
    "log_export_save",
    { text },
  );
  return { fileName: saved.fileName, bytes: saved.sizeBytes, shared: false, savedPath: saved.savedPath };
}

/** 全局未捕获错误入日志（只记消息与来源，不记堆栈全文防带路径）。 */
export function installGlobalErrorLogging(): void {
  if (typeof window === "undefined") return;
  window.addEventListener("error", (e) => {
    logError("app", "window_error", { message: String(e.message ?? "未知错误") });
  });
  window.addEventListener("unhandledrejection", (e) => {
    const reason = e.reason instanceof Error ? e.reason.message : String(e.reason);
    logError("app", "unhandled_rejection", { message: reason });
  });
}
