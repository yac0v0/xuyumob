import { useRef, useState } from "react";
import { Icon } from "../components/Icon";
import { Sheet } from "../components/Sheet";
import {
  currentTrack,
  fmtTime,
  lyricAt,
  musicAddTracks,
  musicNext,
  musicPlayAt,
  musicPrev,
  musicRemove,
  musicSeek,
  musicSetFloating,
  musicSetFloatY,
  musicSetLyrics,
  musicToggle,
  parseLrc,
  useMusic,
  type MusicTrack,
} from "../lib/music";
import { navigate } from "../lib/router";
import {
  PLATFORM_LABEL, exportMusicSources, importMusicSourceCode, importMusicSourceFromUrl,
  importMusicSourcesBackup, removeMusicSource, searchMusic, setMusicSourceEnabled,
  useMusicSources, type MusicSearchSong,
} from "../lib/music-source";

function uid() {
  return `m-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`;
}

export function MusicTab() {
  const s = useMusic();
  const cur = currentTrack(s);
  const [query, setQuery] = useState("");
  const [url, setUrl] = useState("");
  const [urlTitle, setUrlTitle] = useState("");
  // 导入区默认收起，切换栏展开其一，再点收回
  const [importTab, setImportTab] = useState<"local" | "source" | null>(null);
  const fileRef = useRef<HTMLInputElement>(null);
  const lines = parseLrc(cur?.lyrics);
  const curLyric = lyricAt(cur?.lyrics, s.position);
  const shown = s.tracks
    .map((t, i) => ({ t, i }))
    .filter(({ t }) => !query || `${t.title} ${t.artist} ${t.album}`.includes(query));

  const importFiles = (files: FileList | null) => {
    if (!files?.length) return;
    const tracks: MusicTrack[] = [...files].map((f) => ({
      id: uid(),
      title: f.name.replace(/\.[^.]+$/, ""),
      artist: "",
      album: "",
      kind: "local",
      src: URL.createObjectURL(f),
      duration: 0,
    }));
    musicAddTracks(tracks, true);
  };
  const addUrl = () => {
    const src = url.trim();
    if (!/^https?:\/\//i.test(src)) return;
    musicAddTracks(
      [{ id: uid(), title: urlTitle.trim() || src.split("/").pop() || "未命名", artist: "", album: "", kind: "url", src, duration: 0 }],
      true,
    );
    setUrl("");
    setUrlTitle("");
  };

  return (
    <div className="page music-page">
      <header className="page-header">
        <div className="page-header__row">
          <h1 className="page-title">音乐</h1>
        </div>
      </header>
      <div className="music-body">
        {cur ? (
          <section className="music-now" aria-label="正在播放">
            <div className="music-cover" aria-hidden="true">
              <Icon name="music" size={44} />
            </div>
            <div className="music-now__title">{cur.title}</div>
            <div className="music-now__sub">
              {[cur.artist, cur.album].filter(Boolean).join(" · ") || "本地导入"}
              {cur.kind === "local" ? " · 本次会话有效" : ""}
            </div>
            {lines.length ? (
              <div className="music-lyrics" aria-label="歌词">
                {lines
                  .filter((l) => Math.abs(l.at - s.position) < 30)
                  .slice(-3)
                  .map((l, i) => (
                    <p key={`${l.at}-${i}`} className={l.text === curLyric ? "is-current" : ""}>
                      {l.text}
                    </p>
                  ))}
              </div>
            ) : null}
            <div className="music-progress">
              <span>{fmtTime(s.position)}</span>
              <input
                type="range"
                min={0}
                max={Math.max(1, s.duration || cur.duration)}
                step={0.1}
                value={Math.min(s.position, s.duration || cur.duration || 0)}
                aria-label="播放进度"
                onChange={(e) => musicSeek(Number(e.target.value))}
              />
              <span>{fmtTime(s.duration || cur.duration)}</span>
            </div>
            <div className="music-controls">
              <button type="button" onClick={musicPrev} aria-label="上一首">⏮</button>
              <button type="button" className="music-play" onClick={musicToggle} aria-label={s.playing ? "暂停" : "播放"}>
                {s.playing ? "⏸" : "▶"}
              </button>
              <button type="button" onClick={() => musicNext()} aria-label="下一首">⏭</button>
            </div>
            {s.resolving ? <p className="music-source__msg" role="status">正在用音源取链…</p> : null}
            {s.error ? <p className="music-source__msg is-error" role="alert">{s.error}</p> : null}
            <details className="music-lyric-edit">
              <summary>歌词（粘贴 LRC）</summary>
              <textarea
                defaultValue={cur.lyrics ?? ""}
                key={cur.id}
                rows={4}
                placeholder="[00:12.00]歌词行"
                onBlur={(e) => musicSetLyrics(cur.id, e.target.value)}
              />
            </details>
          </section>
        ) : (
          <p className="music-empty">还没有歌曲。导入本地音频或粘贴直链开始听；音核不内置音源，歌由你导入。AI 只在你问起时才读取播放状态。</p>
        )}

        <div className="music-import-tabs" role="tablist" aria-label="导入方式">
          <button type="button" role="tab" aria-selected={importTab === "local"} className={importTab === "local" ? "is-active" : ""}
            onClick={() => setImportTab(importTab === "local" ? null : "local")}>本地 / 直链{importTab === "local" ? " ▴" : " ▾"}</button>
          <button type="button" role="tab" aria-selected={importTab === "source"} className={importTab === "source" ? "is-active" : ""}
            onClick={() => setImportTab(importTab === "source" ? null : "source")}>音源导入{importTab === "source" ? " ▴" : " ▾"}</button>
        </div>
        <div className="music-import" hidden={importTab !== "local"}>
          <button type="button" className="music-import__btn" onClick={() => fileRef.current?.click()}>
            导入本地音频
          </button>
          <input
            ref={fileRef}
            type="file"
            accept="audio/*"
            multiple
            hidden
            aria-label="选择音频文件"
            onChange={(e) => {
              importFiles(e.target.files);
              e.target.value = "";
            }}
          />
          <input value={urlTitle} onChange={(e) => setUrlTitle(e.target.value)} placeholder="歌名（可选）" aria-label="歌名" />
          <input value={url} onChange={(e) => setUrl(e.target.value)} placeholder="音频直链 https://…" aria-label="音频直链" />
          <button type="button" className="music-import__btn" onClick={addUrl}>
            添加直链
          </button>
        </div>


        <div hidden={importTab !== "source"}><MusicSourceSection /></div>
        <MusicNetSearch />
        <input
          className="music-search"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          placeholder="搜索队列"
          aria-label="搜索队列"
        />
        <ul className="music-list">
          {shown.map(({ t, i }) => (
            <li key={t.id} className={i === s.index ? "is-current" : ""}>
              <button type="button" className="music-list__main" onClick={() => musicPlayAt(i)}>
                <span className="music-list__title">{t.title}</span>
                <span className="music-list__sub">
                  {[t.artist, t.duration ? fmtTime(t.duration) : "", t.kind === "local" ? "本地" : t.kind === "search" ? (PLATFORM_LABEL[t.platform ?? ""] ?? "搜索") : "直链"].filter(Boolean).join(" · ")}
                </span>
              </button>
              <button type="button" aria-label={`移除 ${t.title}`} onClick={() => musicRemove(t.id)}>
                <Icon name="x" size={16} />
              </button>
            </li>
          ))}
        </ul>
      </div>
    </div>
  );
}

/** 悬浮播放条：浮在所有页面上层，切页不阻挡；可拖动、收圆钮、隐藏。 */
export function FloatingPlayer() {
  const s = useMusic();
  const cur = currentTrack(s);
  const [queueOpen, setQueueOpen] = useState(false);
  const dragRef = useRef<{ startY: number; startBottom: number; moved: boolean } | null>(null);
  if (!cur) return null;
  const total = s.duration || cur.duration || 0;
  const pct = total > 0 ? Math.min(100, (s.position / total) * 100) : 0;
  const bottom = s.floatY ?? 76;

  if (s.floating === "hidden") {
    return (
      <button
        type="button"
        className="music-float-ball music-float-ball--edge"
        style={{ bottom }}
        aria-label="显示播放条"
        onClick={() => musicSetFloating("bar")}
      >
        <Icon name="music" size={20} />
      </button>
    );
  }
  if (s.floating === "ball") {
    return (
      <button
        type="button"
        className="music-float-ball"
        style={{ bottom, background: `conic-gradient(var(--music-accent) ${pct}%, var(--music-track) ${pct}%)` }}
        aria-label={`${cur.title}，展开播放条`}
        onClick={() => musicSetFloating("bar")}
      >
        <span>{s.playing ? "⏸" : "▶"}</span>
      </button>
    );
  }
  return (
    <>
      <div
        className="music-float"
        style={{ bottom }}
        role="region"
        aria-label="悬浮播放条"
        onPointerDown={(e) => {
          dragRef.current = { startY: e.clientY, startBottom: bottom, moved: false };
        }}
        onPointerMove={(e) => {
          const d = dragRef.current;
          if (!d) return;
          const dy = d.startY - e.clientY;
          if (Math.abs(dy) > 6) {
            d.moved = true;
            musicSetFloatY(Math.min(window.innerHeight - 140, Math.max(70, d.startBottom + dy)));
          }
        }}
        onPointerUp={() => {
          dragRef.current = null;
        }}
      >
        <button type="button" className="music-float__cover" aria-label="打开音乐页" onClick={() => navigate("/music")}>
          <Icon name="music" size={22} />
        </button>
        <button type="button" className="music-float__main" aria-label="播放队列" onClick={() => setQueueOpen(true)}>
          <span className="music-float__title">{cur.title}</span>
          <span className="music-float__sub">
            {s.resolving ? "取链中…" : s.error ? "取链失败，点开音乐页看原因" : `${fmtTime(s.position)} / ${fmtTime(total)}`}
            {cur.artist ? ` · ${cur.artist}` : ""}
          </span>
          <span className="music-float__bar">
            <span style={{ width: `${pct}%` }} />
          </span>
        </button>
        <button type="button" className="music-float__play" aria-label={s.playing ? "暂停" : "播放"} onClick={musicToggle}>
          {s.playing ? "⏸" : "▶"}
        </button>
        <button type="button" aria-label="收成圆钮" onClick={() => musicSetFloating("ball")}>
          ◐
        </button>
        <button type="button" aria-label="隐藏播放条" onClick={() => musicSetFloating("hidden")}>
          <Icon name="x" size={15} />
        </button>
      </div>
      {queueOpen ? (
        <Sheet title="播放队列" onClose={() => setQueueOpen(false)}>
          <ul className="music-list">
            {s.tracks.map((t, i) => (
              <li key={t.id} className={i === s.index ? "is-current" : ""}>
                <button
                  type="button"
                  className="music-list__main"
                  onClick={() => {
                    musicPlayAt(i);
                    setQueueOpen(false);
                  }}
                >
                  <span className="music-list__title">{t.title}</span>
                  <span className="music-list__sub">{t.artist || (t.kind === "local" ? "本地" : t.kind === "search" ? (PLATFORM_LABEL[t.platform ?? ""] ?? "搜索") : "直链")}</span>
                </button>
              </li>
            ))}
          </ul>
        </Sheet>
      ) : null}
    </>
  );
}

function MusicSourceSection() {
  const sources = useMusicSources();
  const [url, setUrl] = useState("");
  const [paste, setPaste] = useState("");
  const [msg, setMsg] = useState("");
  const [err, setErr] = useState("");
  const [busy, setBusy] = useState(false);
  const fileRef = useRef<HTMLInputElement>(null);
  const run = async (fn: () => Promise<string> | string) => {
    setBusy(true); setMsg(""); setErr("");
    try { setMsg(await fn()); } catch (e) { setErr(e instanceof Error ? e.message : String(e)); }
    setBusy(false);
  };
  return (
    <section className="music-source" aria-label="音源导入">
      <h2>音源导入</h2>
      <p>导入你自己的 MusicFree 插件或洛雪脚本（链接、文件、粘贴代码、订阅列表均可）。絮语不内置音源。导入后点搜索到的歌曲即可用音源取链播放（脚本在本机沙箱执行）。</p>
      <input value={url} onChange={(e) => setUrl(e.target.value)} placeholder="音源 / 订阅链接 https://…" aria-label="音源链接" />
      <div className="music-source__row">
        <button type="button" disabled={busy || !url.trim()} onClick={() => void run(async () => {
          const done = await importMusicSourceFromUrl(url);
          setUrl("");
          return `已导入 ${done.length} 个音源：${done.map((d) => d.name).join("、")}`;
        })}>从链接导入</button>
        <button type="button" disabled={busy} onClick={() => fileRef.current?.click()}>从文件导入</button>
        <input ref={fileRef} type="file" accept=".js,.json,.txt,text/javascript,application/json" hidden aria-label="选择音源文件"
          onChange={(e) => { const f = e.target.files?.[0]; e.target.value = ""; if (!f) return;
            void run(async () => { const text = await f.text();
              try { return `已导入音源：${importMusicSourceCode(text).name}`; }
              catch { return `已恢复 ${importMusicSourcesBackup(text)} 个音源备份`; } }); }} />
        {sources.length ? <button type="button" onClick={() => {
          const a = document.createElement("a");
          a.href = URL.createObjectURL(new Blob([exportMusicSources()], { type: "application/json" }));
          a.download = "xuyu-music-sources.json"; a.click(); URL.revokeObjectURL(a.href);
        }}>导出备份</button> : null}
      </div>
      <textarea value={paste} onChange={(e) => setPaste(e.target.value)} rows={3} placeholder="或粘贴音源脚本代码" aria-label="粘贴音源代码" />
      <div className="music-source__row">
        <button type="button" disabled={busy || !paste.trim()} onClick={() => void run(() => {
          const d = importMusicSourceCode(paste); setPaste(""); return `已导入音源：${d.name}`; })}>导入粘贴的代码</button>
      </div>
      {msg ? <p className="music-source__msg" role="status">{msg}</p> : null}
      {err ? <p className="music-source__msg is-error" role="alert">{err}</p> : null}
      <ul className="music-list">
        {sources.map((src) => (
          <li key={src.id}>
            <span className="music-list__main">
              <span className="music-list__title">{src.name}{src.version ? ` · ${src.version}` : ""}</span>
              <span className="music-list__sub">{[src.kind === "lx" ? "洛雪脚本" : "MusicFree 插件", src.author, src.platforms.map((p) => PLATFORM_LABEL[p] ?? p).join("/")].filter(Boolean).join(" · ")}</span>
            </span>
            <button type="button" aria-label={`${src.enabled ? "停用" : "启用"} ${src.name}`} onClick={() => setMusicSourceEnabled(src.id, !src.enabled)}>{src.enabled ? "已启用" : "已停用"}</button>
            <button type="button" aria-label={`删除 ${src.name}`} onClick={() => removeMusicSource(src.id)}><Icon name="x" size={16} /></button>
          </li>
        ))}
      </ul>
    </section>
  );
}

function MusicNetSearch() {
  const [q, setQ] = useState("");
  const [results, setResults] = useState<MusicSearchSong[]>([]);
  const [msg, setMsg] = useState("");
  const [err, setErr] = useState("");
  const [busy, setBusy] = useState(false);
  const doSearch = async () => {
    if (!q.trim() || busy) return;
    setBusy(true); setMsg(""); setErr("");
    try {
      const r = await searchMusic(q.trim());
      setResults(r.songs);
      setMsg(r.songs.length ? `找到 ${r.songs.length} 首${r.errors.length ? `；部分平台失败：${r.errors.join("；")}` : ""}` : `没找到${r.errors.length ? `：${r.errors.join("；")}` : ""}`);
    } catch (e) { setErr(e instanceof Error ? e.message : String(e)); }
    setBusy(false);
  };
  return (
    <section className="music-netsearch" aria-label="五平台搜索">
      <h2>搜索歌曲</h2>
      <p>网易云 / QQ音乐 / 酷狗 / 酷我 / 咪咕聚合搜索（只查歌名歌手专辑，不取播放地址）。点「播放」用已导入音源取链播放，或先加入队列。</p>
      <input value={q} onChange={(e) => setQ(e.target.value)} placeholder="歌名或歌手" aria-label="搜索歌曲"
        onKeyDown={(e) => { if (e.key === "Enter") void doSearch(); }} />
      <div className="music-source__row">
        <button type="button" disabled={busy || !q.trim()} onClick={() => void doSearch()}>{busy ? "搜索中…" : "搜索"}</button>
      </div>
      {msg ? <p className="music-source__msg" role="status">{msg}</p> : null}
      {err ? <p className="music-source__msg is-error" role="alert">{err}</p> : null}
      <ul className="music-list">
        {results.map((song) => (
          <li key={`${song.source}-${song.id}`}>
            <span className="music-list__main">
              <span className="music-list__title">{song.title}</span>
              <span className="music-list__sub">{[song.artist, song.album, PLATFORM_LABEL[song.source] ?? song.source, song.durationSecs ? fmtTime(song.durationSecs) : ""].filter(Boolean).join(" · ")}</span>
            </span>
            <button type="button" aria-label={`播放 ${song.title}`} onClick={() => {
              musicAddTracks([{ id: uid(), title: song.title, artist: song.artist, album: song.album ?? "", kind: "search", src: "", duration: song.durationSecs ?? 0, platform: song.source, extra: song.extra }], true);
              setMsg(`取链播放：《${song.title}》`);
            }}>播放</button>
            <button type="button" aria-label={`加入队列 ${song.title}`} onClick={() => {
              musicAddTracks([{ id: uid(), title: song.title, artist: song.artist, album: song.album ?? "", kind: "search", src: "", duration: song.durationSecs ?? 0, platform: song.source, extra: song.extra }]);
              setMsg(`已加入队列：《${song.title}》`);
            }}>加入队列</button>
          </li>
        ))}
      </ul>
    </section>
  );
}
