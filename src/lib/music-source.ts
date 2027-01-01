// 音源导入管理：MusicFree 插件 / 洛雪 LX 脚本 / 订阅列表。
// 导入、识别、启停、删除、备份 + 取链调用（执行层内嵌音核副本，见 docs/MUSIC-SOURCE.md）；
// 导入的脚本代码只存本地，绝不内置分发任何第三方音源。
import { invoke } from "@tauri-apps/api/core";
import { useSyncExternalStore } from "react";

export type MusicSourceKind = "musicfree" | "lx" | "unknown";
export interface MusicSource {
  id: string;
  kind: MusicSourceKind;
  name: string;
  version: string;
  author: string;
  description: string;
  platforms: string[];
  srcUrl: string;
  code: string;
  enabled: boolean;
  importedAt: number;
}

const KEY = "xuyu.music.sources.v1";
let sources: MusicSource[] = load();
const listeners = new Set<() => void>();
function load(): MusicSource[] {
  try {
    const v = JSON.parse(localStorage.getItem(KEY) ?? "[]") as MusicSource[];
    return Array.isArray(v) ? v.filter((s) => s && typeof s.code === "string") : [];
  } catch { return []; }
}
function save() {
  try { localStorage.setItem(KEY, JSON.stringify(sources)); } catch { /* 超限由导入时拦截 */ }
  for (const fn of listeners) fn();
}
export function useMusicSources(): MusicSource[] {
  return useSyncExternalStore((fn) => { listeners.add(fn); return () => listeners.delete(fn); }, () => sources, () => sources);
}
export function getMusicSources(): MusicSource[] { return sources; }

function field(code: string, re: RegExp): string {
  const m = code.match(re);
  return m ? m[1].trim().slice(0, 120) : "";
}

/** 识别音源类型与元数据（不执行脚本）。 */
export function parseMusicSource(code: string, srcUrl = ""): Omit<MusicSource, "id" | "code" | "enabled" | "importedAt"> {
  const head = code.slice(0, 4000);
  const isLx = /lx\.on\s*\(|EVENT_NAMES|lx\.send\s*\(\s*['"]inited/.test(code) || /@name\s+/.test(head) && /洛雪|lx/i.test(head);
  const isMf = /getMediaSource|importMusicSheet|platform\s*:/.test(code) && /module\.exports|exports\./.test(code);
  const kind: MusicSourceKind = isLx ? "lx" : isMf ? "musicfree" : "unknown";
  const name =
    field(head, /@name\s+([^\n*]+)/) ||
    field(code, /platform\s*:\s*["'`]([^"'`]+)["'`]/) ||
    field(code, /name\s*:\s*["'`]([^"'`]+)["'`]/) ||
    (srcUrl ? decodeURIComponent(srcUrl.split("/").pop() ?? "未命名音源") : "未命名音源");
  const platforms = ["wy", "tx", "kg", "kw", "mg"].filter((p) => new RegExp(`["'\`]${p}["'\`]|\\b${p}\\s*:`).test(code));
  return {
    kind,
    name,
    version: field(head, /@version\s+([^\n*]+)/) || field(code, /version\s*:\s*["'`]([^"'`]+)["'`]/),
    author: field(head, /@author\s+([^\n*]+)/) || field(code, /author\s*:\s*["'`]([^"'`]+)["'`]/),
    description: field(head, /@description\s+([^\n*]+)/) || field(code, /description\s*:\s*["'`]([^"'`]+)["'`]/),
    platforms,
    srcUrl: srcUrl || field(code, /srcUrl\s*:\s*["'`]([^"'`]+)["'`]/),
  };
}

/** 订阅列表解析：JSON 数组/{plugins|list|sources:[{name,url|srcUrl}]} 或每行一个链接。 */
export function parseSubscription(text: string): { name: string; url: string }[] {
  const out: { name: string; url: string }[] = [];
  try {
    const v = JSON.parse(text) as unknown;
    const arr = Array.isArray(v) ? v : ((v as Record<string, unknown>)?.plugins ?? (v as Record<string, unknown>)?.list ?? (v as Record<string, unknown>)?.sources);
    if (Array.isArray(arr)) {
      for (const it of arr) {
        if (typeof it === "string" && /^https:\/\//.test(it)) out.push({ name: "", url: it });
        else if (it && typeof it === "object") {
          const o = it as Record<string, unknown>;
          const url = String(o.url ?? o.srcUrl ?? o.link ?? "");
          if (/^https:\/\//.test(url)) out.push({ name: String(o.name ?? o.platform ?? ""), url });
        }
      }
      if (out.length) return out;
    }
  } catch { /* 非 JSON 按行解析 */ }
  for (const line of text.split(/\r?\n/)) {
    const m = line.trim().match(/https:\/\/[^\s"']+/);
    if (m) out.push({ name: "", url: m[0] });
  }
  return out;
}

export function importMusicSourceCode(code: string, srcUrl = ""): MusicSource {
  const trimmed = code.trim();
  if (!trimmed) throw new Error("音源内容为空");
  if (trimmed.length > 2 * 1024 * 1024) throw new Error("音源文件超过 2MiB 上限");
  const meta = parseMusicSource(trimmed, srcUrl);
  if (meta.kind === "unknown") throw new Error("没识别出 MusicFree 插件或洛雪脚本，请确认导入的是音源脚本（不是歌单/音频直链）");
  const dup = sources.findIndex((s) => (srcUrl && s.srcUrl === srcUrl) || (s.name === meta.name && s.kind === meta.kind));
  const item: MusicSource = {
    ...meta, code: trimmed, enabled: true, importedAt: Date.now(),
    id: dup >= 0 ? sources[dup].id : `src-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`,
  };
  sources = dup >= 0 ? sources.map((s, i) => (i === dup ? item : s)) : [...sources, item];
  save();
  return item;
}

export async function importMusicSourceFromUrl(url: string): Promise<MusicSource[]> {
  const text = await invoke<string>("music_fetch_source", { url: url.trim() });
  // 先按单脚本识别；识别不了再按订阅列表逐个拉取
  try {
    return [importMusicSourceCode(text, url.trim())];
  } catch {
    const subs = parseSubscription(text);
    if (!subs.length) throw new Error("链接内容既不是音源脚本，也不是订阅列表");
    const done: MusicSource[] = [];
    const errors: string[] = [];
    for (const sub of subs.slice(0, 30)) {
      try {
        const code = await invoke<string>("music_fetch_source", { url: sub.url });
        done.push(importMusicSourceCode(code, sub.url));
      } catch (e) { errors.push(`${sub.name || sub.url}: ${e instanceof Error ? e.message : String(e)}`); }
    }
    if (!done.length) throw new Error(`订阅里 ${subs.length} 个音源全部导入失败：${errors.slice(0, 3).join("；")}`);
    return done;
  }
}

export function setMusicSourceEnabled(id: string, enabled: boolean) {
  sources = sources.map((s) => (s.id === id ? { ...s, enabled } : s));
  save();
}
export function removeMusicSource(id: string) {
  sources = sources.filter((s) => s.id !== id);
  save();
}
export function exportMusicSources(): string {
  return JSON.stringify({ format: "xuyu-music-sources", version: 1, sources }, null, 2);
}
export function importMusicSourcesBackup(text: string): number {
  const v = JSON.parse(text) as { format?: string; sources?: MusicSource[] };
  if (v.format !== "xuyu-music-sources" || !Array.isArray(v.sources)) throw new Error("不是絮语音源备份文件");
  let n = 0;
  for (const s of v.sources) {
    if (s && typeof s.code === "string") { importMusicSourceCode(s.code, s.srcUrl ?? ""); n += 1; }
  }
  return n;
}

export interface MusicSearchSong {
  id: string; source: string; title: string; artist: string;
  album: string | null; durationSecs: number | null; coverUrl: string | null;
  extra: unknown;
}
export async function searchMusic(query: string): Promise<{ songs: MusicSearchSong[]; errors: string[] }> {
  return invoke("music_search", { query });
}
export const PLATFORM_LABEL: Record<string, string> = { wy: "网易云", tx: "QQ音乐", kg: "酷狗", kw: "酷我", mg: "咪咕" };

export interface ResolveTrackInput {
  id: string; platform: string; title: string; artist: string;
  album: string; duration: number; extra?: unknown;
}
/** 用已启用音源取播放地址（后端 QuickJS 沙箱执行脚本，逐个试）。 */
export async function resolveMusicUrl(track: ResolveTrackInput): Promise<string> {
  const enabled = sources.filter((s) => s.enabled);
  return invoke<string>("music_resolve_url", {
    sources: enabled.map((s) => ({ kind: s.kind, name: s.name, code: s.code })),
    song: {
      id: track.id, platform: track.platform, title: track.title, artist: track.artist,
      album: track.album || null, durationSecs: track.duration || null, extra: track.extra ?? null,
    },
  });
}
