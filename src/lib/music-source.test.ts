import { describe, expect, it } from "vitest";
import { importMusicSourceCode, parseMusicSource, parseSubscription } from "./music-source";

describe("music-source", () => {
  it("识别洛雪脚本", () => {
    const code = `/*\n * @name 测试音源\n * @description demo\n * @version 1.2.3\n * @author ya\n */\nconst { EVENT_NAMES, on, send } = globalThis.lx;\non(EVENT_NAMES.request, async () => "https://x/a.mp3");\nsend(EVENT_NAMES.inited, { sources: { wy: {}, tx: {} } });`;
    const m = parseMusicSource(code);
    expect(m.kind).toBe("lx");
    expect(m.name).toBe("测试音源");
    expect(m.version).toBe("1.2.3");
    expect(m.platforms).toContain("wy");
  });
  it("识别 MusicFree 插件并导入去重", () => {
    const code = `module.exports = { platform: "测试插件", version: "0.1", srcUrl: "https://x/p.js", async search() {}, async getMediaSource() {} };`;
    expect(parseMusicSource(code).kind).toBe("musicfree");
    const a = importMusicSourceCode(code, "https://x/p.js");
    const b = importMusicSourceCode(code, "https://x/p.js");
    expect(b.id).toBe(a.id);
  });
  it("拒绝非音源与解析订阅", () => {
    expect(() => importMusicSourceCode("hello world")).toThrow(/没识别出/);
    expect(parseSubscription(JSON.stringify({ plugins: [{ name: "a", url: "https://x/a.js" }, { srcUrl: "https://x/b.js" }] })))
      .toEqual([{ name: "a", url: "https://x/a.js" }, { name: "", url: "https://x/b.js" }]);
    expect(parseSubscription("https://x/a.js\nhttps://x/b.js")).toHaveLength(2);
  });
});
