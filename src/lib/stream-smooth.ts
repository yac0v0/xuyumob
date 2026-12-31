/**
 * 流式回复平滑吐字（纯逻辑，ChatPage 驱动 rAF 调用）。
 *
 * 问题：服务商 delta 常整块到达（一片几十上百字、或非流式整段砸出），
 * 直接渲染就是整块跳出 + 气泡高度骤增跳滚。这里把已收到的全文当
 * 「目标」，显示端按字素小步进追赶：
 * - 基础速率按分条节奏偏好（fast/normal/slow = 打字速度）；
 * - 积压越大追赶越快，滞后有界（常见积压约 0.55s、巨量积压约 1.75s），
 *   不会越积越多、也不会一帧砸完；
 * - replace/finish 收尾（finishing）加速排空（巨量积压也约 1s 内），收尾不拖尾巴；
 * - 单帧步进由真实帧间隔换算并带小数结转：120Hz 屏不会翻倍速，
 *   后台切回的大间隔被钳制，不会一帧补齐全部积压；
 * - 按字素（grapheme）计数，emoji/组合字/ZWJ 序列不被劈半；
 * - shown 永不回退（目标被 replace 改短时钳到目标全文），不丢字：
 *   排空后 shown == 目标字素数，sliceChunksByCount 返回原文分条。
 */

export type StreamPace = "fast" | "normal" | "slow";

/** 基础打字速率（字素/秒）：normal 约 1 字/帧（60Hz），slow 明显逐字，fast 约 2 字/帧。 */
export function streamPaceRate(pace: StreamPace): number {
  return pace === "fast" ? 110 : pace === "slow" ? 34 : 65;
}

const PACE_CATCHUP_FACTOR: Record<StreamPace, number> = {
  fast: 1.5,
  normal: 1,
  slow: 0.6,
};

/**
 * 追赶速率系数：rate = c·√backlog。积分排空时长 ≈ 2√backlog/c——
 * 积压 60 字 normal 约 0.55s、600 字约 1.75s、收尾 600 字约 0.9s，
 * 且速率随积压消退平滑收小（不用 backlog/T 的指数逼近拖长尾）。
 */
function catchupCoeff(pace: StreamPace, finishing: boolean): number {
  if (finishing) return Math.max(50, 55 * PACE_CATCHUP_FACTOR[pace]);
  return 28 * PACE_CATCHUP_FACTOR[pace];
}

export interface SmoothAdvanceInput {
  /** 已显示字素数 */
  shown: number;
  /** 上一帧未满一字的速率结转（0..1） */
  carry: number;
  /** 目标全文（已收到部分）字素数 */
  target: number;
  /** 距上一帧毫秒数（真实帧间隔，内部钳制） */
  elapsedMs: number;
  pace: StreamPace;
  /** replace 最终分条已到 / finished 已到待排空：加速收尾 */
  finishing: boolean;
}

export interface SmoothAdvanceResult {
  shown: number;
  carry: number;
  /** 本帧新吐出的字素数（0 = 本帧只攒结转） */
  step: number;
  /** shown 是否已追平目标 */
  done: boolean;
}

export function advanceStreamShown(input: SmoothAdvanceInput): SmoothAdvanceResult {
  const { shown, carry, target, pace, finishing } = input;
  // 目标被 replace 改短（清洗/分条合并）：钳到目标全文，不回退到中间态、不丢最终文本。
  if (target <= shown) {
    return { shown: target, carry: 0, step: 0, done: true };
  }
  const backlog = target - shown;
  // 帧间隔钳制（≤2 帧）：切后台/卡顿后的大间隔不许一帧补齐；0/负数按一帧计保底推进。
  const elapsed = Math.min(34, Math.max(0, input.elapsedMs)) || 16;
  const rate = Math.max(
    streamPaceRate(pace),
    catchupCoeff(pace, finishing) * Math.sqrt(backlog),
  );
  const acc = carry + (rate * elapsed) / 1000;
  const step = Math.min(backlog, Math.floor(acc));
  const nextShown = shown + step;
  return {
    shown: nextShown,
    carry: nextShown >= target ? 0 : acc - step,
    step,
    done: nextShown >= target,
  };
}

// ---------------------------------------------------------------------------
// 字素切分（Intl.Segmenter 优先，旧 WebView 回落码点切分，至少不劈代理对）
// ---------------------------------------------------------------------------

type SegmenterLike = { segment: (text: string) => Iterable<{ segment: string }> };

let cachedSegmenter: SegmenterLike | null | undefined;

function graphemeSegmenter(): SegmenterLike | null {
  if (cachedSegmenter !== undefined) return cachedSegmenter;
  try {
    const ctor = (Intl as unknown as {
      Segmenter?: new (locale: string, opts: { granularity: string }) => SegmenterLike;
    }).Segmenter;
    cachedSegmenter = ctor ? new ctor("zh", { granularity: "grapheme" }) : null;
  } catch {
    cachedSegmenter = null;
  }
  return cachedSegmenter;
}

export function segmentGraphemes(text: string): string[] {
  if (!text) return [];
  const seg = graphemeSegmenter();
  if (seg) return Array.from(seg.segment(text), (s) => s.segment);
  return [...text];
}

export function graphemeCount(text: string): number {
  return segmentGraphemes(text).length;
}

/**
 * 按已显示字素数切分条：跨分条边界连续吐字，新分条只在轮到它的字时出现，
 * 已吐完的分条永不隐藏（replace 分条后不回退重播）。shown 追平目标时
 * 原样返回全部分条（保空白/标点原文，不丢字）。
 */
export function sliceChunksByCount(chunks: string[], shown: number): string[] {
  if (shown <= 0) return [];
  const out: string[] = [];
  let remain = shown;
  for (const chunk of chunks) {
    if (remain <= 0) break;
    const graphemes = segmentGraphemes(chunk);
    if (graphemes.length <= remain) {
      out.push(chunk);
      remain -= graphemes.length;
    } else {
      out.push(graphemes.slice(0, remain).join(""));
      remain = 0;
    }
  }
  return out;
}
