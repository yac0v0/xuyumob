import { describe, expect, it } from "vitest";
import { fmtTime, lyricAt, musicAddTracks, musicSnapshotForAsk, parseLrc } from "./music";

describe("music", () => {
  it("普通聊天不读快照", () => {
    expect(musicSnapshotForAsk("今天好累")).toBeNull();
  });
  it("问歌才读，含歌名进度歌词下一首", () => {
    musicAddTracks([
      { id: "a", title: "晴天", artist: "周杰伦", album: "叶惠美", kind: "url", src: "https://x/a.mp3", duration: 269, lyrics: "[00:10.00]故事的小黄花" },
      { id: "b", title: "稻香", artist: "周杰伦", album: "", kind: "url", src: "https://x/b.mp3", duration: 223 },
    ]);
    const snap = musicSnapshotForAsk("你在听什么歌，唱到哪了");
    expect(snap).toContain("晴天");
    expect(snap).toContain("下一首《稻香》");
    expect(snap).toContain("队列共 2 首");
  });
  it("LRC 解析与当前行", () => {
    expect(parseLrc("[00:05.50]a\n[00:10.00]b")).toEqual([
      { at: 5.5, text: "a" },
      { at: 10, text: "b" },
    ]);
    expect(lyricAt("[00:05.00]a\n[00:10.00]b", 7)).toBe("a");
    expect(fmtTime(83)).toBe("1:23");
  });
});
