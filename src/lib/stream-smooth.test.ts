import { describe, expect, it } from "vitest";
import {
  advanceStreamShown,
  graphemeCount,
  segmentGraphemes,
  sliceChunksByCount,
  streamPaceRate,
  type StreamPace,
} from "./stream-smooth";

/** 按固定帧间隔驱动到排空，返回每帧 shown 轨迹。 */
function drain(target: number, pace: StreamPace, finishing: boolean, frameMs = 16): number[] {
  const trail: number[] = [];
  let shown = 0;
  let carry = 0;
  for (let frame = 0; frame < 100_000; frame++) {
    const r = advanceStreamShown({ shown, carry, target, elapsedMs: frameMs, pace, finishing });
    shown = r.shown;
    carry = r.carry;
    trail.push(shown);
    if (r.done) break;
  }
  return trail;
}

describe("advanceStreamShown 平滑吐字", () => {
  it("整块 delta 不一帧砸出：60 字分多帧小步进、单调递增、最终不丢字", () => {
    const trail = drain(60, "normal", false);
    expect(trail[0]).toBeGreaterThan(0);
    expect(trail[0]).toBeLessThanOrEqual(4); // 首帧只吐小步，不是整块
    expect(trail.length).toBeGreaterThan(15); // 逐字过程可见
    expect(trail.length).toBeLessThan(60); // 滞后有界，不拖满一字一帧以上
    for (let i = 1; i < trail.length; i++) {
      expect(trail[i]).toBeGreaterThanOrEqual(trail[i - 1]);
      expect(trail[i] - trail[i - 1]).toBeLessThanOrEqual(4);
    }
    expect(trail[trail.length - 1]).toBe(60);
  });

  it("小 delta 快速跟上：3 字三帧内吐完（不为平滑而迟滞）", () => {
    const trail = drain(3, "normal", false);
    expect(trail.length).toBeLessThanOrEqual(3);
    expect(trail[trail.length - 1]).toBe(3);
  });

  it("巨量积压滞后有界：600 字约 1.75s 内排空且单帧步进有界", () => {
    const trail = drain(600, "normal", false);
    expect(trail.length * 16).toBeLessThanOrEqual(1900);
    expect(trail.length).toBeGreaterThan(40);
    for (let i = 1; i < trail.length; i++) {
      expect(trail[i] - trail[i - 1]).toBeLessThanOrEqual(12);
    }
    expect(trail[trail.length - 1]).toBe(600);
  });

  it("持续高速到达时追赶速率随积压上升（不越积越多）", () => {
    const small = advanceStreamShown({ shown: 0, carry: 0, target: 5, elapsedMs: 16, pace: "normal", finishing: false });
    const large = advanceStreamShown({ shown: 0, carry: 0, target: 200, elapsedMs: 16, pace: "normal", finishing: false });
    expect(large.step).toBeGreaterThan(small.step);
  });

  it("节奏偏好生效：slow < normal < fast，且 slow 仍逐字推进不卡死", () => {
    expect(streamPaceRate("slow")).toBeLessThan(streamPaceRate("normal"));
    expect(streamPaceRate("normal")).toBeLessThan(streamPaceRate("fast"));
    const slow = drain(30, "slow", false);
    const fast = drain(30, "fast", false);
    expect(slow.length).toBeGreaterThan(fast.length);
    expect(slow[slow.length - 1]).toBe(30);
  });

  it("120Hz 高刷不翻倍速：小数结转使总时长与 60Hz 同量级", () => {
    const at60 = drain(60, "normal", false, 16);
    const at120 = drain(60, "normal", false, 8);
    const ms60 = at60.length * 16;
    const ms120 = at120.length * 8;
    expect(Math.abs(ms120 - ms60)).toBeLessThanOrEqual(120);
  });

  it("切后台大间隔钳制：10s 间隔一帧不补齐整块", () => {
    const r = advanceStreamShown({ shown: 0, carry: 0, target: 100, elapsedMs: 10_000, pace: "normal", finishing: false });
    expect(r.step).toBeLessThanOrEqual(10);
    expect(r.done).toBe(false);
  });

  it("收尾加速排空：finishing 比常速快，且慢节奏大积压也在约 1s 内排空", () => {
    const normal = drain(120, "normal", false);
    const finishing = drain(120, "normal", true);
    expect(finishing.length).toBeLessThan(normal.length);
    expect(finishing[finishing.length - 1]).toBe(120);
    const slowBig = drain(600, "slow", true);
    expect(slowBig.length * 16).toBeLessThanOrEqual(1000);
    expect(slowBig[slowBig.length - 1]).toBe(600);
  });

  it("目标被 replace 改短：钳到目标全文 done，不回退中间态", () => {
    const r = advanceStreamShown({ shown: 50, carry: 0.5, target: 42, elapsedMs: 16, pace: "normal", finishing: true });
    expect(r).toEqual({ shown: 42, carry: 0, step: 0, done: true });
  });

  it("已追平目标：done 且不超吐", () => {
    const r = advanceStreamShown({ shown: 10, carry: 0, target: 10, elapsedMs: 16, pace: "fast", finishing: false });
    expect(r.done).toBe(true);
    expect(r.shown).toBe(10);
  });
});

describe("sliceChunksByCount 跨分条吐字", () => {
  it("shown=0 不露字；跨边界连续；追平后原样返回全部分条不丢字", () => {
    const chunks = ["你好呀。", "今天怎么样？", "我很好。"];
    expect(sliceChunksByCount(chunks, 0)).toEqual([]);
    expect(sliceChunksByCount(chunks, 2)).toEqual(["你好"]);
    expect(sliceChunksByCount(chunks, 4)).toEqual(["你好呀。"]);
    expect(sliceChunksByCount(chunks, 6)).toEqual(["你好呀。", "今天"]);
    const total = graphemeCount(chunks.join(""));
    expect(sliceChunksByCount(chunks, total)).toEqual(chunks);
    expect(sliceChunksByCount(chunks, total + 99).join("")).toBe(chunks.join(""));
  });

  it("保空白原文：追平时不吞空格/换行", () => {
    const chunks = ["第一段。\n\n", "  第二段  "];
    const total = graphemeCount(chunks.join(""));
    expect(sliceChunksByCount(chunks, total)).toEqual(chunks);
  });

  it("字素不劈半：emoji/ZWJ/组合字整颗吐出", () => {
    const text = "好👨‍👩‍👧é😀呀";
    const graphemes = segmentGraphemes(text);
    expect(graphemes.join("")).toBe(text);
    for (let shown = 1; shown <= graphemes.length; shown++) {
      const [part] = sliceChunksByCount([text], shown);
      // 切出的前缀必须是完整字素拼接，且是原文前缀
      expect(text.startsWith(part)).toBe(true);
      expect(segmentGraphemes(part)).toHaveLength(shown);
    }
  });
});
