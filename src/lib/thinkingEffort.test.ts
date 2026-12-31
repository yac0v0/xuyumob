import { describe, expect, it } from "vitest";
import { normalizeThinkingEffort, supportsThinkingEffort, thinkingEffortLabel } from "./thinkingEffort";

describe("thinkingEffort", () => {
  it("主流思考模型族支持档位，其他不显示", () => {
    expect(supportsThinkingEffort("deepseek-flash")).toBe(true);
    expect(supportsThinkingEffort("gemini-3.8-flash")).toBe(true);
    expect(supportsThinkingEffort("qwen3-max")).toBe(true);
    expect(supportsThinkingEffort("gpt-4o-mini")).toBe(false);
    expect(supportsThinkingEffort(null)).toBe(false);
  });
  it("缺省/非法归一为关闭", () => {
    expect(normalizeThinkingEffort(undefined)).toBe("none");
    expect(normalizeThinkingEffort("bogus")).toBe("none");
    expect(normalizeThinkingEffort("max")).toBe("max");
    expect(thinkingEffortLabel("none")).toBe("关闭");
  });
});
