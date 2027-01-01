// 音核模块（前端播放层）：队列/播放状态本地持有，音源由用户导入
// （本地音频文件或直链 URL），不内置任何第三方音源。
// AI 读取规则：用户问了才读——musicSnapshotForAsk 本地判定，命中才生成
// 本轮快照（约 70 Token），普通聊天返回 null，零读取零注入不进记忆。
import { useSyncExternalStore } from "react";
import { resolveMusicUrl } from "./music-source";

export interface MusicTrack {
  id: string;
  title: string;
  artist: string;
  album: string;
  /** url=可持久化直链；local=本次会话 object URL（重启失效，如实标注） */
  kind: "url" | "local" | "search";
  platform?: string; // search 曲目的平台标识 wy/tx/kg/kw/mg
  extra?: unknown; // search 曲目的 lxMusicInfo 等不透明袋子
  src: string;
  duration: number; // 秒，未知 0
  lyrics?: string; // LRC 文本（可选，用户粘贴）
}

export interface MusicState {
  tracks: MusicTrack[];
  index: number; // -1 无当前
  playing: boolean;
  position: number; // 秒
  duration: number;
  floating: "bar" | "ball" | "hidden";
  resolving: boolean; // 正在用音源取链
  error: string; // 取链/播放失败明示
  floatY: number | null; // 悬浮条距底部 px，null=默认
}

const STORE_KEY = "xuyu.music.v1";

function loadPersisted(): Pick<MusicState, "tracks" | "index" | "floating" | "floatY"> {
  try {
    const raw = localStorage.getItem(STORE_KEY);
    if (!raw) return { tracks: [], index: -1, floating: "bar", floatY: null };
    const v = JSON.parse(raw) as Partial<MusicState>;
    const tracks = (Array.isArray(v.tracks) ? v.tracks : []).filter(
      (t): t is MusicTrack => !!t && (t.kind === "url" || t.kind === "search") && typeof t.src === "string",
    );
    return {
      tracks,
      index: tracks.length ? Math.min(Math.max(0, v.index ?? 0), tracks.length - 1) : -1,
      floating: v.floating === "ball" || v.floating === "hidden" ? v.floating : "bar",
      floatY: typeof v.floatY === "number" ? v.floatY : null,
    };
  } catch {
    return { tracks: [], index: -1, floating: "bar", floatY: null };
  }
}

let state: MusicState = { ...loadPersisted(), playing: false, position: 0, duration: 0, resolving: false, error: "" };
const listeners = new Set<() => void>();
let audio: HTMLAudioElement | null = null;

function emit() {
  for (const fn of listeners) fn();
}
function set(patch: Partial<MusicState>) {
  state = { ...state, ...patch };
  try {
    localStorage.setItem(
      STORE_KEY,
      JSON.stringify({
        tracks: state.tracks.filter((t) => t.kind !== "local").map((t) => (t.kind === "search" ? { ...t, src: "" } : t)),
        index: state.index,
        floating: state.floating,
        floatY: state.floatY,
      }),
    );
  } catch {
    // 存储不可用不打扰播放
  }
  emit();
}

export function getMusicState(): MusicState {
  return state;
}
export function useMusic(): MusicState {
  return useSyncExternalStore(
    (fn) => {
      listeners.add(fn);
      return () => listeners.delete(fn);
    },
    () => state,
    () => state,
  );
}
export function currentTrack(s: MusicState = state): MusicTrack | null {
  return s.index >= 0 ? (s.tracks[s.index] ?? null) : null;
}

function ensureAudio(): HTMLAudioElement {
  if (audio) return audio;
  audio = new Audio();
  audio.preload = "metadata";
  audio.addEventListener("timeupdate", () => {
    state = { ...state, position: audio?.currentTime ?? 0 };
    emit();
  });
  audio.addEventListener("loadedmetadata", () => {
    const d = Number.isFinite(audio?.duration) ? (audio?.duration ?? 0) : 0;
    const t = currentTrack();
    if (t && d > 0 && Math.abs(t.duration - d) > 1) {
      set({
        duration: d,
        tracks: state.tracks.map((x) => (x.id === t.id ? { ...x, duration: d } : x)),
      });
    } else {
      state = { ...state, duration: d };
      emit();
    }
  });
  audio.addEventListener("play", () => set({ playing: true }));
  audio.addEventListener("pause", () => set({ playing: false }));
  audio.addEventListener("ended", () => musicNext(true));
  return audio;
}

export function musicPlayAt(index: number) {
  const t = state.tracks[index];
  if (!t) return;
  if (!t.src) {
    // 搜索曲目：用已启用音源取链，拿到地址再播；失败明示不假装。
    if (state.resolving) return;
    set({ index, resolving: true, error: "", position: 0, duration: t.duration || 0,
      floating: state.floating === "hidden" ? "bar" : state.floating });
    void resolveMusicUrl({
      id: String((t.extra as { lxMusicInfo?: { songmid?: unknown } } | undefined)?.lxMusicInfo?.songmid ?? t.id),
      platform: t.platform ?? "", title: t.title, artist: t.artist,
      album: t.album, duration: t.duration, extra: t.extra,
    }).then((url) => {
      set({ resolving: false, tracks: state.tracks.map((x) => (x.id === t.id ? { ...x, src: url } : x)) });
      const i = state.tracks.findIndex((x) => x.id === t.id);
      if (i >= 0 && state.index === i) musicPlayAt(i);
    }).catch((e: unknown) => {
      set({ resolving: false, playing: false, error: e instanceof Error ? e.message : String(e) });
    });
    return;
  }
  const a = ensureAudio();
  if (state.index !== index || a.src !== t.src) {
    a.src = t.src;
    set({ index, position: 0, duration: t.duration || 0, floating: state.floating === "hidden" ? "bar" : state.floating });
  }
  void a.play().catch(() => set({ playing: false, error: "播放失败：地址可能已过期，再点一次重新取链" }));
}
export function musicToggle() {
  const t = currentTrack();
  if (!t) return;
  const a = ensureAudio();
  if (!a.src) {
    musicPlayAt(state.index);
    return;
  }
  if (a.paused) void a.play().catch(() => undefined);
  else a.pause();
}
export function musicNext(auto = false) {
  if (!state.tracks.length) return;
  const next = state.index + 1;
  if (next >= state.tracks.length) {
    if (auto) set({ playing: false, position: 0 });
    else musicPlayAt(0);
    return;
  }
  musicPlayAt(next);
}
export function musicPrev() {
  if (!state.tracks.length) return;
  musicPlayAt(state.index <= 0 ? state.tracks.length - 1 : state.index - 1);
}
export function musicSeek(sec: number) {
  const a = ensureAudio();
  if (Number.isFinite(sec) && sec >= 0) {
    a.currentTime = sec;
    state = { ...state, position: sec };
    emit();
  }
}
export function musicAddTracks(tracks: MusicTrack[], playFirst = false) {
  if (!tracks.length) return;
  const start = state.tracks.length;
  set({ tracks: [...state.tracks, ...tracks], index: state.index < 0 ? start : state.index });
  if (playFirst) musicPlayAt(start);
}
export function musicRemove(id: string) {
  const i = state.tracks.findIndex((t) => t.id === id);
  if (i < 0) return;
  const tracks = state.tracks.filter((t) => t.id !== id);
  let index = state.index;
  if (i === index) {
    audio?.pause();
    if (audio) audio.removeAttribute("src");
    index = tracks.length ? Math.min(i, tracks.length - 1) : -1;
    set({ tracks, index, playing: false, position: 0, duration: 0 });
  } else {
    if (i < index) index -= 1;
    set({ tracks, index });
  }
}
export function musicSetFloating(floating: MusicState["floating"]) {
  set({ floating });
}
export function musicSetFloatY(floatY: number | null) {
  set({ floatY });
}
export function musicSetLyrics(id: string, lyrics: string) {
  set({ tracks: state.tracks.map((t) => (t.id === id ? { ...t, lyrics } : t)) });
}

export function fmtTime(sec: number): string {
  if (!Number.isFinite(sec) || sec < 0) return "0:00";
  const m = Math.floor(sec / 60);
  const s = Math.floor(sec % 60);
  return `${m}:${String(s).padStart(2, "0")}`;
}

/** LRC 解析：返回按时间排序的行；无时间戳的行忽略。 */
export function parseLrc(lrc: string | undefined): { at: number; text: string }[] {
  if (!lrc) return [];
  const out: { at: number; text: string }[] = [];
  for (const line of lrc.split(/\r?\n/)) {
    const tags = [...line.matchAll(/\[(\d+):(\d+(?:\.\d+)?)\]/g)];
    if (!tags.length) continue;
    const text = line.replace(/\[[^\]]*\]/g, "").trim();
    if (!text) continue;
    for (const m of tags) out.push({ at: Number(m[1]) * 60 + Number(m[2]), text });
  }
  return out.sort((a, b) => a.at - b.at);
}
export function lyricAt(lrc: string | undefined, pos: number): string | null {
  const lines = parseLrc(lrc);
  let cur: string | null = null;
  for (const l of lines) {
    if (l.at <= pos) cur = l.text;
    else break;
  }
  return cur;
}

const ASK_RE =
  /(什么歌|哪首歌|这首歌|歌名|歌手|歌词|唱到|播到|播放进度|下一首|在听|听的什么|听什么|音乐|歌曲|专辑)/;

/** 用户问了才读：命中问歌才生成本轮快照，否则 null（零读取零 Token）。 */
export function musicSnapshotForAsk(text: string): string | null {
  if (!ASK_RE.test(text)) return null;
  const t = currentTrack();
  if (!t) return "用户问起音乐，但当前没有在播放任何歌曲，如实说明即可，不要编造歌名。";
  const next = state.tracks[state.index + 1];
  const lyric = lyricAt(t.lyrics, state.position);
  const parts = [
    `当前${state.playing ? "正在播放" : "已暂停"}：《${t.title}》`,
    t.artist ? `歌手 ${t.artist}` : "",
    t.album ? `专辑《${t.album}》` : "",
    `进度 ${fmtTime(state.position)} / ${fmtTime(state.duration || t.duration)}`,
    lyric ? `当前歌词「${lyric}」` : "",
    next ? `下一首《${next.title}》` : "队列里没有下一首",
    `队列共 ${state.tracks.length} 首`,
  ].filter(Boolean);
  return `用户问起音乐，以下是播放器实时状态（只据此回答，不要编造）：${parts.join("；")}。`;
}
