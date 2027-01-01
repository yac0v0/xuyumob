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

function uid() {
  return `m-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`;
}

export function MusicTab() {
  const s = useMusic();
  const cur = currentTrack(s);
  const [query, setQuery] = useState("");
  const [url, setUrl] = useState("");
  const [urlTitle, setUrlTitle] = useState("");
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

        <div className="music-import">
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
                  {[t.artist, t.duration ? fmtTime(t.duration) : "", t.kind === "local" ? "本地" : "直链"].filter(Boolean).join(" · ")}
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
            {fmtTime(s.position)} / {fmtTime(total)}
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
                  <span className="music-list__sub">{t.artist || (t.kind === "local" ? "本地" : "直链")}</span>
                </button>
              </li>
            ))}
          </ul>
        </Sheet>
      ) : null}
    </>
  );
}
