import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

import { invoke } from "@tauri-apps/api/core";
import {
  LOG_RING_CAPACITY,
  buildLogExportText,
  exportLogs,
  clearLogRingForTest,
  flushLogs,
  logError,
  logEvent,
  logInfo,
  logRingSnapshot,
  redactLogText,
  scrubLogDetail,
  setLogSinkForTest,
  type LogEntry,
} from "./logger";

// 假 key 拼接构造，避免测试文件里出现完整密钥形态。
const FAKE_KEY = `sk-${"FakeLogKey0123456789AbCdEf"}`;
const FAKE_BEARER = `Bearer ${"FakeBearerToken0123456789"}`;

describe("logger 中央日志器", () => {
  beforeEach(async () => {
    clearLogRingForTest();
    setLogSinkForTest(async () => undefined);
    await flushLogs(10_000);
  });
  afterEach(() => {
    setLogSinkForTest(null);
    clearLogRingForTest();
  });

  it("条目含时间/级别/模块/事件/详情，环形缓冲封顶", () => {
    const entry = logInfo("app", "startup", { version: "1.0.35" });
    expect(entry.ts).toMatch(/^\d{4}-\d{2}-\d{2}T/);
    expect(entry.level).toBe("INFO");
    expect(entry.module).toBe("app");
    expect(entry.event).toBe("startup");
    expect(entry.detail).toEqual({ version: "1.0.35" });

    for (let i = 0; i < LOG_RING_CAPACITY + 5; i += 1) {
      logEvent("DEBUG", "chat", `tick_${i}`);
    }
    const snap = logRingSnapshot();
    expect(snap.length).toBe(LOG_RING_CAPACITY);
    expect(snap[snap.length - 1].event).toBe(`tick_${LOG_RING_CAPACITY + 4}`);
  });

  it("假 key 注入详情被打码：敏感键名、Bearer、标注式、本机路径都不残留", () => {
    const entry = logError("network", "request_failed", {
      apiKey: FAKE_KEY,
      authorization: FAKE_BEARER,
      detail: `call failed key=${FAKE_KEY} ${FAKE_BEARER} path=/data/data/com.xuyu.app/files/db.sqlite`,
      promptTokens: 1234,
      totalTokens: 1300,
    });
    const serialized = JSON.stringify(entry);
    expect(serialized).not.toContain(FAKE_KEY);
    expect(serialized).not.toContain("FakeBearerToken");
    expect(serialized).not.toContain("/data/data/");
    expect(serialized).toContain("[REDACTED]");
    // 用量计数键不误伤
    expect(entry.detail.promptTokens).toBe(1234);
    expect(entry.detail.totalTokens).toBe(1300);
  });

  it("redactLogText/scrubLogDetail 占位不误伤、长串截断", () => {
    expect(redactLogText('示例 api_key = "your-api-key-here"')).toContain("your-api-key-here");
    expect(redactLogText("她是旧书店老板，喜欢雨天煮茶。")).toBe("她是旧书店老板，喜欢雨天煮茶。");
    const scrubbed = scrubLogDetail({ note: "x".repeat(900), nested: { token: FAKE_KEY } }) as {
      note: string;
      nested: { token: string };
    };
    expect(scrubbed.note.length).toBeLessThanOrEqual(501);
    expect(scrubbed.nested.token).toBe("[REDACTED]");
  });

  it("导出含各模块事件且无明文 key（前端缓冲+后端文本双重打码）", () => {
    logInfo("app", "startup", { version: "1.0.35" });
    logInfo("import", "chara_parsed", { sourceKind: "png", worldbookCount: 3 });
    logInfo("chat", "prompt_assembled", { personaTokens: 300, promptPackTokens: 40, totalTokens: 1280 });
    logInfo("usage", "api_usage", { promptTokens: 1000, completionTokens: 80, totalTokens: 1080 });
    logError("network", "generation_failed", { httpStatus: 429, durationMs: 812, detail: `key=${FAKE_KEY}` });
    logInfo("plugin", "loaded", { total: 2, enabled: 1 });
    logInfo("memory", "recall", { matchStatus: "matched", relevantCount: 4, injectedTokens: 220 });

    const backendText = [
      `1700000000000 INFO [app] startup version=1.0.35`,
      `1700000001000 INFO [chat] prompt_assembled personaTokens=300 totalTokens=1280`,
      // 模拟旧日志文件直写的明文，导出必须抹掉
      `1700000002000 WARN [network] old key=${FAKE_KEY} ${FAKE_BEARER}`,
    ].join("\n");

    const text = buildLogExportText({ backendText, appVersion: "1.0.35" });
    for (const marker of [
      "[app] startup",
      "[import] chara_parsed",
      "[chat] prompt_assembled",
      "[usage] api_usage",
      "[network] generation_failed",
      "[plugin] loaded",
      "[memory] recall",
      "matchStatus",
      "httpStatus",
    ]) {
      expect(text).toContain(marker);
    }
    expect(text).not.toContain(FAKE_KEY);
    expect(text).not.toContain("FakeBearerToken");
    expect(text).toContain("[REDACTED]");
  });

  it("落盘队列顺序调用 sink，flush 后全部完成", async () => {
    const seen: string[] = [];
    setLogSinkForTest(async (entry: LogEntry) => {
      await new Promise((r) => setTimeout(r, 1));
      seen.push(entry.event);
    });
    logInfo("app", "one");
    logInfo("app", "two");
    logInfo("app", "three");
    await flushLogs(10_000);
    expect(seen).toEqual(["one", "two", "three"]);
  });

  it("exportLogs 保存到本机：走 log_export_save 落盘回路径，内容无明文 key", async () => {
    logInfo("app", "startup", { version: "1.0.35" });
    let savedText = "";
    vi.mocked(invoke).mockImplementation(async (cmd: string, args?: unknown) => {
      if (cmd === "log_export") {
        return `1700000000000 INFO [chat] prompt_assembled totalTokens=1280\n1700000001000 WARN [network] old key=${FAKE_KEY}`;
      }
      if (cmd === "log_export_save") {
        savedText = (args as { text: string }).text;
        return { fileName: "xuyu-logs-1.log", savedPath: "/data/exports/xuyu-logs-1.log", sizeBytes: savedText.length };
      }
      return undefined;
    });
    const result = await exportLogs("1.0.35", "save");
    expect(result.shared).toBe(false);
    expect(result.savedPath).toBe("/data/exports/xuyu-logs-1.log");
    expect(result.fileName).toMatch(/^xuyu-logs-.*\.log$/);
    expect(savedText).toContain("[app] startup");
    expect(savedText).toContain("[chat] prompt_assembled");
    expect(savedText).not.toContain(FAKE_KEY);
    expect(savedText).toContain("[REDACTED]");
  });

  it("exportLogs 分享不受支持时明确报错，不假装成功", async () => {
    vi.mocked(invoke).mockResolvedValue("");
    await expect(exportLogs("1.0.35", "share")).rejects.toThrow("不支持应用内分享");
  });

  it("sink 失败不抛错、不阻塞后续条目", async () => {
    const sink = vi
      .fn<(entry: LogEntry) => Promise<void>>()
      .mockRejectedValueOnce(new Error("no tauri"))
      .mockResolvedValue(undefined);
    setLogSinkForTest(sink);
    logInfo("app", "first");
    logInfo("app", "second");
    await flushLogs(10_000);
    expect(sink).toHaveBeenCalledTimes(2);
  });
});
