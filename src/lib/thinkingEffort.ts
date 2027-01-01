// 思考档位（2026-12-27 定版）：模型有档位才显示，用户选，不替用户默认烧钱。
// DeepSeek reasoning_effort: none/low/high/max（high 为模型默认）；未设置跟模型默认走高档，按钮如实显示。
export type ThinkingEffort = "none" | "low" | "high" | "max";

export const THINKING_EFFORT_OPTIONS: Array<{
  value: ThinkingEffort;
  label: string;
  desc: string;
  badge?: string;
}> = [
  { value: "none", label: "关闭", desc: "最快最省，日常聊天推荐", badge: "推荐" },
  { value: "low", label: "低", desc: "轻量思考" },
  { value: "high", label: "高", desc: "深度思考", badge: "模型默认" },
  { value: "max", label: "最高", desc: "最长思考，最慢最贵" },
];

export function normalizeThinkingEffort(raw: unknown): ThinkingEffort {
  // 未设置/非法 = 模型默认高档（功能实际默认），只有显式 "none" 才是关闭。
  return raw === "none" || raw === "low" || raw === "max" ? raw : "high";
}

/** 模型是否支持思考档位：主流思考模型族（请求参数按族兼容，见 router.rs）。
 *  中转模型名常带厂商前缀，按关键词识别；选了档位才带参数，默认关。 */
export function supportsThinkingEffort(model: string | null | undefined): boolean {
  return !!model && /deepseek|gemini|qwen|qwq|glm|doubao|seed|kimi|moonshot|claude|gpt-5|\bo[134]\b|grok/i.test(model);
}

export function thinkingEffortLabel(effort: ThinkingEffort): string {
  return THINKING_EFFORT_OPTIONS.find((o) => o.value === effort)?.label ?? "关闭";
}
