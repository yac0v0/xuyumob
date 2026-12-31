// DeepSeek 导出 zip 导入单测：合成包（store+deflate 混合）覆盖主线/分支、
// THINK/TOOL、媒体分类与超限跳过、两会话合并去重、user.json 不读。
import { deflateRawSync } from "node:zlib";
import { describe, expect, it } from "vitest";
import {
  materializeDeepSeekPlan,
  parseDeepSeekZip,
  planDeepSeekImport,
} from "./deepseek-import";

interface ZipSpec { name: string; data: Uint8Array; deflate?: boolean }

function buildZip(specs: ZipSpec[]): Uint8Array {
  const enc = new TextEncoder();
  const chunks: Uint8Array[] = [];
  const central: Uint8Array[] = [];
  let offset = 0;
  for (const spec of specs) {
    const name = enc.encode(spec.name);
    const comp = spec.deflate ? new Uint8Array(deflateRawSync(spec.data)) : spec.data;
    const method = spec.deflate ? 8 : 0;
    const local = new DataView(new ArrayBuffer(30));
    local.setUint32(0, 0x04034b50, true);
    local.setUint16(4, 20, true);
    local.setUint16(8, method, true);
    local.setUint32(18, comp.length, true);
    local.setUint32(22, spec.data.length, true);
    local.setUint16(26, name.length, true);
    chunks.push(new Uint8Array(local.buffer), name, comp);
    const cen = new DataView(new ArrayBuffer(46));
    cen.setUint32(0, 0x02014b50, true);
    cen.setUint16(4, 20, true);
    cen.setUint16(6, 20, true);
    cen.setUint16(10, method, true);
    cen.setUint32(20, comp.length, true);
    cen.setUint32(24, spec.data.length, true);
    cen.setUint16(28, name.length, true);
    cen.setUint32(42, offset, true);
    central.push(new Uint8Array(cen.buffer), name);
    offset += 30 + name.length + comp.length;
  }
  const cdSize = central.reduce((n, c) => n + c.length, 0);
  const eocd = new DataView(new ArrayBuffer(22));
  eocd.setUint32(0, 0x06054b50, true);
  eocd.setUint16(8, specs.length, true);
  eocd.setUint16(10, specs.length, true);
  eocd.setUint32(12, cdSize, true);
  eocd.setUint32(16, offset, true);
  const all = [...chunks, ...central, new Uint8Array(eocd.buffer)];
  const out = new Uint8Array(all.reduce((n, c) => n + c.length, 0));
  let pos = 0;
  for (const c of all) { out.set(c, pos); pos += c.length; }
  return out;
}

const json = (v: unknown) => new TextEncoder().encode(JSON.stringify(v));
const T = (s: string) => `2026-12-31T${s}.000Z`;

function syntheticZip(): Uint8Array {
  const sessionA = {
    id: "sess-a",
    title: "会话甲".repeat(20), // 60 字，名字截 40
    pinned: false,
    current_message_id: 3,
    inserted_at: T("10:00:00"),
    updated_at: T("10:02:00"),
    messages: [
      {
        id: 1, parent_id: null, role: "USER", status: "FINISHED",
        accumulated_token_usage: 50, inserted_at: T("10:00:01"),
        fragments: [
          { type: "FILE", files: [
            { id: "f-img", file_name: "pic.png", is_image: true, export_path: "chat_sessions/sess-a_files/f-img_pic.png" },
            { id: "f-voice", file_name: "note.m4a", is_image: false, export_path: "chat_sessions/sess-a_files/f-voice_note.m4a" },
            { id: "f-video", file_name: "clip.mp4", is_image: false, export_path: "chat_sessions/sess-a_files/f-video_clip.mp4" },
            { id: "f-doc", file_name: "report.pdf", is_image: false, export_path: "chat_sessions/sess-a_files/f-doc_report.pdf" },
            { id: "f-big", file_name: "huge.mp4", is_image: false, export_path: "chat_sessions/sess-a_files/f-big_huge.mp4" },
          ] },
          { type: "REQUEST", content: "甲的问题" },
        ],
      },
      {
        id: 2, parent_id: 1, role: "ASSISTANT", status: "FINISHED",
        accumulated_token_usage: 123, inserted_at: T("10:00:00"), // 早于 user，须钳制
        fragments: [
          { type: "THINK", content: "甲的思考", elapsed_secs: 0.5 },
          { type: "TOOL_SEARCH", queries: ["x"], results: [] },
          { type: "TOOL_OPEN", url: "https://example.com" },
          { type: "RESPONSE", content: "甲的回答" },
        ],
      },
      {
        id: 3, parent_id: 2, role: "USER", status: "FINISHED",
        accumulated_token_usage: 130, inserted_at: T("10:01:00"),
        fragments: [{ type: "REQUEST", content: "共同问题" }],
      },
      {
        // 分支：不在 current 主线上，丢弃计数
        id: 4, parent_id: 1, role: "ASSISTANT", status: "FINISHED",
        accumulated_token_usage: 99, inserted_at: T("10:00:30"),
        fragments: [{ type: "RESPONSE", content: "分支回答不该导入" }],
      },
    ],
  };
  const sessionB = {
    id: "sess-b",
    title: "会话乙",
    pinned: false,
    current_message_id: 2,
    inserted_at: T("10:00:30"),
    updated_at: T("10:03:00"),
    messages: [
      {
        id: 1, parent_id: null, role: "USER", status: "FINISHED",
        accumulated_token_usage: 40, inserted_at: T("10:01:00"),
        fragments: [{ type: "REQUEST", content: "共同问题" }], // 与甲同时间同内容，合并去重
      },
      {
        id: 2, parent_id: 1, role: "ASSISTANT", status: "FINISHED",
        accumulated_token_usage: 88, inserted_at: T("10:02:00"),
        fragments: [{ type: "RESPONSE", content: "乙的回答" }],
      },
    ],
  };
  return buildZip([
    { name: "manifest.json", data: json({ export_format_version: 3 }), deflate: true },
    { name: "user.json", data: json({ secret_marker: "ACCOUNT-SECRET-MARKER" }), deflate: true },
    {
      name: "chat_session_index.json",
      data: json([
        { id: "sess-a", title: sessionA.title, pinned: false, message_count: 4, inserted_at: T("10:00:00"), updated_at: T("10:02:00") },
        { id: "sess-b", title: "会话乙", pinned: false, message_count: 2, inserted_at: T("10:00:30"), updated_at: T("10:03:00") },
        { id: "sess-missing", title: "缺失", pinned: false, message_count: 1, inserted_at: T("10:00:00"), updated_at: T("10:00:00") },
      ]),
      deflate: true,
    },
    { name: "chat_sessions/sess-a.json", data: json(sessionA), deflate: true },
    { name: "chat_sessions/sess-b.json", data: json(sessionB), deflate: true },
    { name: "chat_sessions/sess-a_files/f-img_pic.png", data: new Uint8Array([137, 80, 78, 71, 1, 2, 3]) },
    { name: "chat_sessions/sess-a_files/f-voice_note.m4a", data: new Uint8Array([1, 2, 3, 4, 5]) },
    { name: "chat_sessions/sess-a_files/f-video_clip.mp4", data: new Uint8Array([0, 0, 0, 24, 102, 116, 121, 112]) },
    { name: "chat_sessions/sess-a_files/f-doc_report.pdf", data: new Uint8Array([37, 80, 68, 70]) },
    // 超限视频（17MB > 16MB 上限）：不解压、跳过计数
    { name: "chat_sessions/sess-a_files/f-big_huge.mp4", data: new Uint8Array(17 * 1024 * 1024), deflate: true },
  ]);
}

describe("parseDeepSeekZip 合成包", () => {
  it("主线/分支/THINK/TOOL/媒体分类与跳过计数，user.json 不读", async () => {
    const parsed = await parseDeepSeekZip(syntheticZip());
    expect(parsed.formatVersion).toBe(3);
    expect(parsed.sessions).toHaveLength(2);
    expect(parsed.missingSessions).toBe(1);
    expect(JSON.stringify(parsed)).not.toContain("ACCOUNT-SECRET-MARKER");

    const a = parsed.sessions[0];
    expect([...a.name]).toHaveLength(40);
    expect(a.messageCount).toBe(3);
    expect(a.branchDropped).toBe(1);
    expect(a.toolDropped).toBe(2);
    expect(a.mediaCounts).toEqual({ image: 1, voice: 1, video: 1 });
    expect(a.mediaSkipped).toBe(2); // pdf 非媒体 + 超限视频
    // 行序：图片/语音/视频/提问/回答/共同问题；分支回答不在
    expect(a.rows.map((r) => r.contentType)).toEqual(["image", "voice", "text", "text", "text", "text"]);
    expect(a.rows.some((r) => r.content.includes("分支回答"))).toBe(false);
    const answer = a.rows.find((r) => r.content === "甲的回答")!;
    expect(answer.meta.thinking).toBe("甲的思考");
    expect(answer.usageTotal).toBe(123);
    // assistant 时间钳制到不早于 user
    const question = a.rows.find((r) => r.content === "甲的问题")!;
    expect(answer.createdAt).toBeGreaterThanOrEqual(question.createdAt);
    const video = a.rows.find((r) => r.media?.kind === "video")!;
    expect((video.meta.attach as { kind: string }).kind).toBe("video");
  });

  it("两会话合并同一角色：按时间合并 + 同时间同角色同内容去重", async () => {
    const parsed = await parseDeepSeekZip(syntheticZip());
    const plan = planDeepSeekImport(parsed.sessions, "merge-new", { newFriendName: "合并朋友" });
    expect(plan.groups).toHaveLength(1);
    expect(plan.groups[0].newFriendName).toBe("合并朋友");
    expect(plan.dedupedInPackage).toBe(1); // 「共同问题」两会话重复
    expect(plan.mergedRows).toBe(7); // 甲 6 + 乙 2 - 去重 1
    const times = plan.groups[0].rows.map((r) => r.createdAt);
    expect(times).toEqual([...times].sort((x, y) => x - y));
    expect(plan.mediaCounts).toEqual({ image: 1, voice: 1, video: 1 });
    expect(plan.mediaSkipped).toBe(2);
    expect(plan.groups[0].memoryPlanned).toBe(4); // 文本行：甲问题/甲回答/共同问题/乙回答

    const perSession = planDeepSeekImport(parsed.sessions, "per-session", {});
    expect(perSession.groups).toHaveLength(2);
    expect(perSession.dedupedInPackage).toBe(0);

    const existing = planDeepSeekImport(parsed.sessions, "merge-existing", { existingFriendId: "f1" });
    expect(existing.groups[0].existingFriendId).toBe("f1");
  });

  it("materialize：图片/语音/视频转 data URL，文本原样", async () => {
    const parsed = await parseDeepSeekZip(syntheticZip());
    const plan = planDeepSeekImport(parsed.sessions, "merge-new", { newFriendName: "合并朋友" });
    const { payload, mediaSkippedOverTotal } = await materializeDeepSeekPlan(plan);
    expect(mediaSkippedOverTotal).toBe(0);
    const rows = payload.groups[0].rows;
    expect(rows).toHaveLength(7);
    expect(rows.find((r) => r.contentType === "image")!.content).toMatch(/^data:image\//);
    expect(rows.find((r) => r.contentType === "voice")!.content).toMatch(/^data:audio\/mp4;base64,/);
    const video = rows.find((r) => (JSON.parse(r.meta!) as { attach?: { kind: string } }).attach?.kind === "video")!;
    expect(video.content).toMatch(/^data:video\/mp4;base64,/);
    expect(video.contentType).toBe("text");
    for (const r of rows) expect(r.contentHash).toMatch(/^[0-9a-f]{16,}$/);
  }, 15000);

  it("格式版本不对与 zip 炸弹声明大小被拒", async () => {
    const badVersion = buildZip([
      { name: "manifest.json", data: json({ export_format_version: 2 }) },
    ]);
    await expect(parseDeepSeekZip(badVersion)).rejects.toThrow(/格式版本/);

    const bomb = syntheticZip().slice();
    // 把中央目录里 manifest 条目的声明解压大小改成 600MB
    const view = new DataView(bomb.buffer, bomb.byteOffset, bomb.byteLength);
    for (let i = 0; i + 46 < bomb.length; i++) {
      if (view.getUint32(i, true) === 0x02014b50) {
        view.setUint32(i + 24, 600 * 1024 * 1024, true);
        break;
      }
    }
    await expect(parseDeepSeekZip(bomb)).rejects.toThrow(/炸弹|过大/);
  });
});
