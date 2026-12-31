// 人设文件（md/txt）本地解析（1.0.15 B 组）：纯函数、零 Token、零后端改动。
// 产出与 NewFriendPage.draftFromChara 同形 { draft, lorebook }，另带 warnings
// 供预览明示（未识别段并入背景、作息提不到用默认、无关键词条目常驻等）。
// 标题三式：Markdown #/##、「字段名：」行首、【字段名】；同义词表见审计 §3。
import type { FriendInput, LorebookInput } from "./api";

/** 人设文件大小上限 2MB（纯文本足够，防误选大文件读进 WebView 内存）。 */
export const PERSONA_FILE_MAX_BYTES = 2 * 1024 * 1024;

/** 超限返回中文提示，未超限返回 null（与 file-limit.fileTooLarge 同口径文案）。 */
export function personaFileSizeError(size: number): string | null {
  if (!Number.isFinite(size) || size <= PERSONA_FILE_MAX_BYTES) return null;
  const mb = (size / 1024 / 1024).toFixed(1).replace(/\.0$/, "");
  return `人设文件过大（${mb}MB，上限 2MB），已取消读取`;
}

/**
 * 编码解码：UTF-8 优先（fatal，非法序列即失败），失败回退 GBK。
 * 返回实际使用的编码，调用方可在预览标注（GBK 时建议用户核对乱码）。
 */
export function decodePersonaFile(buf: ArrayBuffer | Uint8Array): {
  text: string;
  encoding: "utf-8" | "gbk";
} {
  const bytes = buf instanceof Uint8Array ? buf : new Uint8Array(buf);
  try {
    const text = new TextDecoder("utf-8", { fatal: true }).decode(bytes);
    return { text: text.replace(/^\uFEFF/, ""), encoding: "utf-8" };
  } catch {
    const text = new TextDecoder("gbk").decode(bytes);
    return { text: text.replace(/^\uFEFF/, ""), encoding: "gbk" };
  }
}

/** 文件名去路径去扩展名（无标题纯文本时作名字）。 */
export function nameFromFilename(filename: string): string {
  const base = filename.split(/[\\/]/).pop() ?? "";
  return base.replace(/\.(md|markdown|txt)$/i, "").trim();
}

export interface PersonaFileResult {
  draft: FriendInput;
  lorebook: LorebookInput[];
  warnings: string[];
}

type FieldKey =
  | "name" | "remark" | "signature" | "gender" | "age" | "birthday"
  | "region" | "tags" | "groupName"
  | "personality" | "background" | "speaking" | "relation" | "bottomLine"
  | "greeting" | "examples" | "schedule" | "lorebook";

/** 同义词 → 字段（审计 §3 表 + 常见别名）。键已归一：去空白/星号/尾冒号。 */
const SYNONYMS: Record<string, FieldKey> = {
  名字: "name", 网名: "name", 姓名: "name", 昵称: "name", 名称: "name", name: "name",
  备注: "remark",
  签名: "signature", 一句话: "signature", 一句话签名: "signature", 个性签名: "signature",
  性别: "gender",
  年龄: "age",
  生日: "birthday", 出生日期: "birthday",
  地区: "region", 所在地: "region", 城市: "region",
  标签: "tags",
  分组: "groupName",
  性格: "personality", 人设: "personality", 设定: "personality",
  性格特点: "personality", 人物性格: "personality", 人物设定: "personality",
  背景: "background", 经历: "background", 世界观: "background",
  背景故事: "background", 人物背景: "background", 身世: "background",
  说话方式: "speaking", 语气: "speaking", 口癖: "speaking",
  说话风格: "speaking", 语言风格: "speaking",
  关系: "relation", 与我的关系: "relation", 关系定位: "relation",
  底线: "bottomLine", 禁忌: "bottomLine", 雷区: "bottomLine", 底线与禁忌: "bottomLine",
  开场白: "greeting", 第一句话: "greeting", 开场: "greeting", 第一句: "greeting",
  示例对话: "examples", 对话示例: "examples", 对话样例: "examples", 示例: "examples",
  作息: "schedule", 在线时间: "schedule", 作息时间: "schedule", 在线时段: "schedule",
  世界书: "lorebook", 世界书条目: "lorebook",
  // ---- 实机 docx 扩表：常见人设卡段名归位，未识别才汇总进背景 ----
  // 档案小项（无独立字段）：并入背景并保留原标签（见 LABEL_PREFIX）
  英文名: "background", 小名: "background", 性取向: "background",
  身高: "background", 体重: "background", 星座: "background",
  MBTI: "background", mbti: "background", 国籍: "background",
  出生地: "background", 户籍地: "background", 祖籍: "background",
  命格: "background", 血型: "background", 职业: "background",
  身份: "background", 社会地位: "background", 身份与社会地位: "background",
  家世: "background", 家世背景: "background", 家庭背景: "background",
  家庭: "background", 出身: "background", 家族: "background",
  常居地: "background", 居住地: "background", 住址: "background",
  成长经历: "background", 人生经历: "background", 过往经历: "background",
  过去: "background", 往事: "background", 童年: "background",
  产业: "background", 事业: "background", 工作: "background",
  名下核心产业与主要工作: "background", 核心产业: "background",
  灵感来源: "background", 当前剧情: "background", 剧情: "background",
  开局: "background", 故事线: "background",
  // 外貌/习惯/观念 → 性格字段（保留原标签）
  外貌: "personality", 长相: "personality", 容貌: "personality",
  形象: "personality", 外形: "personality", 穿衣风格: "personality",
  衣着: "personality", 着装: "personality", 配饰: "personality",
  饮食习惯: "personality", 生活习惯: "personality", 生活爱好: "personality",
  爱好: "personality", 兴趣: "personality", 兴趣爱好: "personality",
  癖好: "personality", 习惯: "personality", 喜好: "personality",
  三观: "personality", 爱情观: "personality", 价值观: "personality",
  行为动机的底层逻辑: "personality", 行为动机: "personality",
  底层逻辑: "personality", 内心: "personality", 心理: "personality",
  优点: "personality", 缺点: "personality", 特点: "personality",
  人物定位: "personality", 定位: "personality", 重点速看: "personality",
  核心定调: "personality", 防OOC: "personality", 核心定调与防OOC指令: "personality",
  // 关系类 → 关系字段
  人际关系: "relation", 人际: "relation", 亲友: "relation",
  家人: "relation", 朋友: "relation", 情感关系: "relation",
  相处方式: "relation", 相处模式: "relation", 互动方式: "relation",
  // 说话/指令类 → 说话方式
  语言: "speaking", 常用语言: "speaking", 对话风格: "speaking",
  翻译指令: "speaking", 角色对话翻译指令: "speaking", 对话指令: "speaking",
  // 排雷/禁忌类 → 底线
  排雷: "bottomLine", 雷点: "bottomLine", 注意事项: "bottomLine",
  禁止事项: "bottomLine", 不可触碰: "bottomLine",
  // 世界/时代/故事设定 → 世界书
  时代定位: "lorebook", 空间定位: "lorebook", 时代与空间定位: "lorebook",
  世界设定: "lorebook", 故事背景: "lorebook", 剧情背景: "lorebook",
  背景设定: "lorebook", 势力: "lorebook", 地点: "lorebook",
  其他角色: "lorebook", 配角: "lorebook", 配角设定: "lorebook",
  // 容器标题（其下子标签再分段，容器本身不占字段内容）
  你的角色: "background", 角色设定: "background", 人物卡: "background",
  基本信息: "background", 基础信息: "background", 个人信息: "background",
  档案: "background", 资料: "background",
};

/** 长字段里保留原标签的别名（标签本身有信息量，丢了模型分不清哪段是哪项）。 */
const LABEL_PREFIX: ReadonlySet<string> = new Set([
  "英文名", "小名", "性取向", "身高", "体重", "星座", "MBTI", "mbti", "国籍",
  "出生地", "户籍地", "祖籍", "命格", "血型", "职业", "身份", "社会地位",
  "身份与社会地位", "家世", "家世背景", "家庭背景", "家庭", "出身", "家族",
  "常居地", "居住地", "住址", "成长经历", "人生经历", "过往经历", "童年",
  "产业", "事业", "工作", "名下核心产业与主要工作", "核心产业",
  "灵感来源", "当前剧情", "外貌", "长相", "容貌", "形象", "外形",
  "穿衣风格", "衣着", "着装", "配饰", "饮食习惯", "生活习惯", "生活爱好",
  "爱好", "兴趣", "兴趣爱好", "癖好", "习惯", "喜好", "三观", "爱情观",
  "价值观", "行为动机的底层逻辑", "行为动机", "底层逻辑", "内心", "心理",
  "优点", "缺点", "人物定位", "语言", "常用语言",
]);

/**
 * 标题模糊归位：精确别名未中时按关键词包含判定（人设卡标题五花八门，
 * 如「劭思铭的人际关系」「与{{user}}的过往」「核心定调与防OOC指令」）。
 * 返回 null 表示真未识别，汇总进背景。
 */
function fuzzyFieldKey(rawTitle: string): FieldKey | null {
  const t = normalizeLabel(rawTitle);
  if (!t) return null;
  if (SYNONYMS[t]) return SYNONYMS[t];
  // 去常见前后缀再查精确表：人物外貌/外貌设定/他的家世
  const stripped = t
    .replace(/^(人物|角色|他的|她的|其)/, "")
    .replace(/(设定|介绍|描述|方面|部分)$/, "");
  if (SYNONYMS[stripped]) return SYNONYMS[stripped];
  const rules: Array<[RegExp, FieldKey]> = [
    [/\{\{char\}\}|你的角色/, "background"],
    [/人际关系|其他角色|配角/, "lorebook"],
    [/时代.*空间|世界设定|故事背景|剧情背景/, "lorebook"],
    [/排雷|雷点|禁忌|底线/, "bottomLine"],
    [/防OOC|核心定调|OOC/i, "personality"],
    [/翻译指令|对话指令/, "speaking"],
    [/联姻|与.*过往|user.*过往/i, "relation"],
    [/家世|家庭背景|出身|成长经历|人生经历|过往/, "background"],
    [/外貌|长相|容貌|穿衣|配饰/, "personality"],
    [/关系|相处/, "relation"],
    [/性格|人设/, "personality"],
    [/说话|语气|口癖/, "speaking"],
    [/经历|背景|身世/, "background"],
    [/开场|第一句/, "greeting"],
    [/示例|样例/, "examples"],
    [/作息|在线时间/, "schedule"],
    [/世界书/, "lorebook"],
  ];
  for (const [re, key] of rules) if (re.test(t)) return key;
  return null;
}

/** 单值字段：只取首行，其余行并入背景并警告（不静默丢）。 */
const SCALAR_FIELDS: ReadonlySet<FieldKey> = new Set([
  "name", "remark", "signature", "gender", "age", "birthday", "region", "tags", "groupName",
]);

/** 长文本字段：段内「未知标签：」行视为正文（护示例对话的「他：」等），不误切段。 */
const LONG_FIELDS: ReadonlySet<FieldKey> = new Set([
  "personality", "background", "speaking", "relation", "bottomLine", "greeting", "examples",
]);

/** 对话说话人标签：永不当未知段标题。 */
const SPEAKER_LABELS: ReadonlySet<string> = new Set([
  "我", "他", "她", "你", "您", "用户", "AI", "ai", "助手", "系统", "旁白",
]);

function normalizeLabel(raw: string): string {
  return raw.replace(/[\s*_`#]/g, "").replace(/[:：]$/, "");
}

interface Section {
  key: FieldKey | "unknown" | "lorebookEntry";
  /** unknown 段的原标题 / lorebookEntry 的条目标题行 */
  title: string;
  lines: string[];
}

/** 从条目标题行提取（关键词：a,b）与（常驻），返回净标题 + 关键词 + 常驻标记。 */
function parseEntryTitle(raw: string): { title: string; keywords: string[]; constant: boolean } {
  let title = raw.trim();
  let keywords: string[] = [];
  let constant = false;
  const kw = title.match(/[（(]\s*关键词\s*[:：]\s*([^）)]*)[）)]/);
  if (kw) {
    keywords = splitList(kw[1]);
    title = title.replace(kw[0], "").trim();
  }
  if (/[（(]\s*常驻\s*[）)]/.test(title)) {
    constant = true;
    title = title.replace(/[（(]\s*常驻\s*[）)]/g, "").trim();
  }
  return { title: title.replace(/[:：]$/, "").trim(), keywords, constant };
}

function splitList(raw: string): string[] {
  return raw.split(/[,，、;；/|]/).map((s) => s.trim()).filter(Boolean);
}

/** 作息正则提时间：优先 HH:MM 两枚，其次「8点到23点」；提不到返回 null。 */
function parseSchedule(raw: string): { start: string; end: string } | null {
  const pad = (h: number, m: number) =>
    `${String(h).padStart(2, "0")}:${String(m).padStart(2, "0")}`;
  const hm = [...raw.matchAll(/(\d{1,2})[:：](\d{2})/g)]
    .map((m) => ({ h: Number(m[1]), m: Number(m[2]) }))
    .filter((t) => t.h < 24 && t.m < 60);
  if (hm.length >= 2) return { start: pad(hm[0].h, hm[0].m), end: pad(hm[1].h, hm[1].m) };
  const dian = [...raw.matchAll(/(早上|上午|凌晨|下午|晚上|夜里|中午)?\s*(\d{1,2})\s*[点时](半|(?:(\d{1,2})\s*分))?/g)]
    .map((m) => {
      let h = Number(m[2]);
      // 「晚上11点」→ 23:00；已写 23 点式不重复加。
      if ((m[1] === "下午" || m[1] === "晚上" || m[1] === "夜里") && h < 12) h += 12;
      return { h, m: m[3] === "半" ? 30 : Number(m[4] ?? 0) };
    })
    .filter((t) => t.h < 24 && t.m < 60);
  if (dian.length >= 2) return { start: pad(dian[0].h, dian[0].m), end: pad(dian[1].h, dian[1].m) };
  return null;
}

/** 空草稿：与 FriendEditPage.emptyFriendDraft 同默认值（lib 不反向依赖 pages）。 */
function emptyDraft(): FriendInput {
  return {
    id: null,
    name: "",
    remark: null,
    avatar: null,
    cover: null,
    signature: null,
    gender: null,
    age: null,
    birthday: null,
    region: null,
    tags: [],
    groupName: null,
    persona: {
      mode: "structured",
      fields: { personality: "", background: "", speaking: "", relation: "", bottomLine: "" },
      text: "",
      greeting: "",
      examples: "",
      systemPromptOverride: "",
      sampling: null,
    },
    schedule: { start: "08:00", end: "22:00" },
  };
}

export function parsePersonaFile(text: string, filename: string): PersonaFileResult {
  const warnings: string[] = [];
  const draft = emptyDraft();
  const lorebook: LorebookInput[] = [];
  const body = text.replace(/^\uFEFF/, "").replace(/\r\n?/g, "\n");

  if (!body.trim()) {
    draft.name = nameFromFilename(filename) || "未命名朋友";
    draft.persona.mode = "text";
    warnings.push("文件内容为空，只取了文件名作名字，请在预览里补人设。");
    return { draft, lorebook, warnings };
  }

  // ---- 切段 ----
  const sections: Section[] = [];
  const preamble: string[] = [];
  let current: Section | null = null;
  let sawHeader = false;
  let nameFromTitle = "";
  let prevBlank = true;
  // 【{{user}}/我的角色】段内：子标签是用户设定，不许覆盖角色字段，
  // 整段归关系字段（标题保留），到下一个大标题为止。
  let inUserSection = false;

  const pushSection = (key: Section["key"], title: string, inline: string) => {
    current = { key, title, lines: inline ? [inline] : [] };
    sections.push(current);
    sawHeader = true;
  };

  for (const rawLine of body.split("\n")) {
    const line = rawLine.trim();
    // 标题探测用剥掉列表/引用前缀的形态；正文保留原行。
    const isBullet = /^[•·・\-*+]\s*/.test(line);
    const probe = line.replace(/^[•·・\-*+]\s*/, "").replace(/^>\s?/, "");

    // 世界书段内：### 子标题 / 条目： 起新条目；其余行进当前条目。
    const inLorebook = (current as Section | null)?.key === "lorebook" || (current as Section | null)?.key === "lorebookEntry";

    // 式一：Markdown 标题
    const md = probe.match(/^(#{1,6})\s+(.+)$/);
    if (md) {
      inUserSection = false;
      const level = md[1].length;
      const heading = md[2].trim();
      // 「## 性格：温柔」式：冒号前是已知字段则冒号后为段首行。
      const colonAt = heading.search(/[:：]/);
      const headLabel = colonAt > 0 ? normalizeLabel(heading.slice(0, colonAt)) : "";
      const headKey = headLabel ? fuzzyFieldKey(headLabel) ?? undefined : undefined;
      if (headKey === "lorebook" && colonAt > 0) {
        pushSection("lorebookEntry", heading.slice(colonAt + 1).trim(), "");
      } else if (headKey) {
        pushSection(headKey, heading, heading.slice(colonAt + 1).trim());
      } else {
        const key = fuzzyFieldKey(heading) ?? undefined;
        if (key) {
          pushSection(key, heading, "");
        } else if (inLorebook && level >= 3) {
          pushSection("lorebookEntry", heading, "");
        } else if (level === 1 && !nameFromTitle && !sections.length) {
          // 一级标题作名字（审计 §3）；其下未分段文字进 preamble。
          nameFromTitle = heading.replace(/[*_`]/g, "").trim();
          current = null;
          sawHeader = true;
        } else {
          pushSection("unknown", heading, "");
        }
      }
      prevBlank = false;
      continue;
    }

    // 式二：【字段名】（可带冒号与同行内容；【A】【B】双标题取可归位者）
    const bracket = probe.match(/^【([^】]{1,30})】\s*[:：]?\s*(.*)$/);
    if (bracket) {
      const second = bracket[2].match(/^【([^】]{1,30})】\s*[:：]?\s*(.*)$/);
      const titles = second ? [bracket[1], second[1]] : [bracket[1]];
      const inline = second ? second[2].trim() : bracket[2].trim();
      if (titles.some((t) => /\{\{user\}\}|我的角色|用户设定|玩家设定/.test(t))) {
        inUserSection = true;
        pushSection("relation", "我的角色（{{user}}）", inline);
      } else {
        inUserSection = false;
        const key = titles.map((t) => fuzzyFieldKey(t)).find(Boolean) ?? undefined;
        if (key) pushSection(key, titles[0], inline);
        else if (inLorebook) pushSection("lorebookEntry", titles[0], inline);
        else pushSection("unknown", titles[0].trim(), inline);
      }
      prevBlank = false;
      continue;
    }

    // 条目：标题（关键词：a,b）——世界书条目行，段外亦可起条目。
    const entryLine = probe.match(/^条目\s*[:：]\s*(.+)$/);
    if (entryLine) {
      pushSection("lorebookEntry", entryLine[1].trim(), "");
      prevBlank = false;
      continue;
    }

    // 世界书段内项目符号人物行（•劭崇岳：…）→ 独立世界书条目
    if (inLorebook && isBullet && !inUserSection) {
      const person = probe.match(/^([^\s：:，,。；;、]{1,16})\s*[:：]\s?(.*)$/);
      if (person) {
        pushSection("lorebookEntry", person[1].trim(), person[2].trim());
        prevBlank = false;
        continue;
      }
    }

    // 式三：「字段名：」行首（用户段内子标签只作正文，不覆盖角色字段）
    const colon = inUserSection ? null : probe.match(/^([^\s：:，,。；;、]{1,16})\s*[:：]\s?(.*)$/);
    if (colon) {
      const label = normalizeLabel(colon[1]);
      const key = fuzzyFieldKey(label) ?? undefined;
      if (key && !(inLorebook && label === "关键词")) {
        // 世界书段内出现已知字段标题 = 世界书段结束，切回普通段。
        pushSection(key, colon[1], colon[2].trim());
        prevBlank = false;
        continue;
      }
      // 未知标签：仅在段首/空行后/单值段后切未知段，长文本段内当正文。
      const maySplit =
        label.length >= 2 && label.length <= 8 &&
        !SPEAKER_LABELS.has(label) &&
        /^[\p{L}\p{N}]+$/u.test(label) &&
        !((current as Section | null) && LONG_FIELDS.has((current as unknown as Section).key as FieldKey)) &&
        (prevBlank || !(current as Section | null) || SCALAR_FIELDS.has((current as unknown as Section).key as FieldKey) || (current as unknown as Section).key === "unknown");
      if (maySplit && !inLorebook) {
        pushSection("unknown", colon[1].trim(), colon[2].trim());
        prevBlank = false;
        continue;
      }
    }

    // 正文行
    if (current as Section | null) (current as unknown as Section).lines.push(rawLine);
    else preamble.push(rawLine);
    prevBlank = line === "";
  }

  // ---- 无标题纯文本：整段进 persona.text，名字取文件名 ----
  if (!sawHeader) {
    draft.name = nameFromFilename(filename) || "未命名朋友";
    draft.persona.mode = "text";
    draft.persona.text = body.trim();
    return { draft, lorebook, warnings };
  }

  // ---- 段落落点 ----
  const extraToBackground: string[] = [];
  const unknownTitles: string[] = [];
  const seenScalar = new Set<FieldKey>();

  const appendField = (key: "personality" | "background" | "speaking" | "relation" | "bottomLine", value: string) => {
    if (!value) return;
    const prev = draft.persona.fields[key];
    draft.persona.fields[key] = prev ? `${prev}\n${value}` : value;
  };

  for (const sec of sections) {
    const content = sec.lines.join("\n").trim();
    if (sec.key === "unknown") {
      if (content || sec.title) {
        extraToBackground.push(sec.title ? `${sec.title}：${content}` : content);
        unknownTitles.push(sec.title);
      }
      continue;
    }
    if (sec.key === "lorebook") {
      // 世界书段无子条目标题时整段作一条：段标题有信息量（时代定位/故事背景）
      // 就用段标题作条目标题+关键词，通用「世界书」标题才退回首行取题。
      if (content) {
        const secTitle = sec.title.trim();
        if (secTitle && !["世界书", "世界书条目"].includes(normalizeLabel(secTitle)) && secTitle.length <= 20) {
          addLorebookEntry(secTitle, content, warnings, lorebook);
        } else {
          const firstLine = content.split("\n")[0].trim();
          const title = firstLine.length <= 20 ? firstLine : "世界书";
          const rest = firstLine.length <= 20 ? content.split("\n").slice(1).join("\n").trim() : content;
          addLorebookEntry(title, rest, warnings, lorebook);
        }
      }
      continue;
    }
    if (sec.key === "lorebookEntry") {
      addLorebookEntry(sec.title, content, warnings, lorebook);
      continue;
    }
    const key = sec.key;
    if (SCALAR_FIELDS.has(key)) {
      if (seenScalar.has(key)) {
        warnings.push(`「${sec.title}」重复出现，已保留第一处。`);
        continue;
      }
      seenScalar.add(key);
      const [first = "", ...restLines] = content.split("\n");
      const value = first.trim();
      const rest = restLines.join("\n").trim();
      if (rest) {
        extraToBackground.push(rest);
        warnings.push(`「${sec.title}」段多余内容已并入背景。`);
      }
      if (!value) continue;
      switch (key) {
        case "name": draft.name = value; break;
        case "remark": draft.remark = value; break;
        case "signature": draft.signature = value; break;
        case "gender": draft.gender = value; break;
        case "region": draft.region = value; break;
        case "groupName": draft.groupName = value; break;
        case "tags": draft.tags = splitList(value.replace(/\s+/g, ",")); break;
        case "age": {
          const n = value.match(/\d{1,3}/);
          if (n) draft.age = Number(n[0]);
          else warnings.push(`年龄「${value}」没读出数字，已留空。`);
          break;
        }
        case "birthday": {
          draft.birthday = value;
          if (!/^\d{4}-\d{2}-\d{2}$/.test(value)) {
            warnings.push(`生日「${value}」不是 YYYY-MM-DD 格式，导入后请在编辑页确认。`);
          }
          break;
        }
        default: break;
      }
      continue;
    }
    if (key === "schedule") {
      const parsed = parseSchedule(content);
      if (parsed) draft.schedule = { ...draft.schedule, ...parsed };
      else warnings.push("作息没读出起止时间，已用默认 08:00–22:00，可在预览/编辑页改。");
      continue;
    }
    if (key === "greeting") {
      draft.persona.greeting = draft.persona.greeting
        ? `${draft.persona.greeting}\n${content}` : content;
      continue;
    }
    if (key === "examples") {
      draft.persona.examples = draft.persona.examples
        ? `${draft.persona.examples}\n${content}` : content;
      continue;
    }
    // 至此 key 只剩五个人设字段（单值/作息/开场白/示例/世界书已在上方分流）。
    // 特定别名保留原标签（外貌/家世/饮食习惯…），模型才分得清每段是哪项。
    const titleLabel = normalizeLabel(sec.title);
    const value = (LABEL_PREFIX.has(titleLabel) || sec.title.includes("我的角色")) && content && !content.startsWith(sec.title)
      ? `${sec.title}：${content}`
      : content;
    appendField(key as "personality" | "background" | "speaking" | "relation" | "bottomLine", value);
  }

  // 未识别段落汇总成一条提醒（实机反馈：几十段逐条刷屏盖住预览）；
  // 单段保持原句式，多段列前 8 个标题 + 总数，内容仍全部并入背景不丢。
  if (unknownTitles.length === 1) {
    warnings.push(`未识别段落「${unknownTitles[0]}」已并入背景，可在预览里改。`);
  } else if (unknownTitles.length > 1) {
    const listed = unknownTitles.slice(0, 8).map((t) => `「${t}」`).join("");
    const rest = unknownTitles.length > 8 ? `等 ${unknownTitles.length} 段` : `共 ${unknownTitles.length} 段`;
    warnings.push(`未识别段落${listed}${rest}已并入背景，可在预览里改。`);
  }

  // 标题下/段前未分段文字并入背景（不丢）。
  const preambleText = preamble.join("\n").trim();
  if (preambleText) {
    extraToBackground.unshift(preambleText);
    warnings.push("未分段的开头文字已并入背景，可在预览里改。");
  }
  if (extraToBackground.length) appendField("background", extraToBackground.join("\n"));

  if (!draft.name) draft.name = nameFromTitle;
  if (!draft.name) {
    draft.name = nameFromFilename(filename);
    if (draft.name) warnings.push("文件里没写名字，已用文件名作名字，可在预览里改。");
  }
  if (!draft.name) {
    draft.name = "未命名朋友";
    warnings.push("没读出名字，已暂填「未命名朋友」，请在预览里改。");
  }
  return { draft, lorebook, warnings };
}

/** 世界书条目落点：标题行提关键词/常驻，正文首行「关键词：」亦可；空内容丢弃并警告。 */
function addLorebookEntry(
  rawTitle: string,
  rawContent: string,
  warnings: string[],
  lorebook: LorebookInput[],
) {
  const { title, keywords, constant } = parseEntryTitle(rawTitle);
  let content = rawContent.trim();
  let kws = keywords;
  const kwLine = content.match(/^关键词\s*[:：]\s*(.+)$/m);
  if (kwLine && content.startsWith(kwLine[0])) {
    if (!kws.length) kws = splitList(kwLine[1]);
    content = content.slice(kwLine[0].length).trim();
  }
  if (!content) {
    warnings.push(`世界书条目「${title || "未命名"}」没有内容，已跳过。`);
    return;
  }
  // 人物/地点类条目无显式关键词时以标题本身作触发词（劭崇岳/内地版图…），
  // 不必常驻烧 Token；通用标题（世界书/未命名）才常驻。
  if (!kws.length && title && title !== "世界书" && title.length <= 16) {
    const kw = title.replace(/[（(].*?[）)]/g, "").trim();
    if (kw) kws = [kw];
  }
  // 无关键词又非常驻声明：常驻注入才不至成为永不触发的死条目，但每轮耗 Token，明示。
  const isConstant = constant || kws.length === 0;
  if (isConstant && !constant) {
    warnings.push(`世界书条目「${title || "未命名"}」无关键词，将常驻注入（每轮耗 Token），可在编辑页补触发词。`);
  }
  lorebook.push({
    id: null,
    title: title || "未命名条目",
    keywords: kws,
    content,
    enabled: true,
    constant: isConstant,
  });
}

/** docx 原生导入：本地解 zip 取 word/document.xml，零依赖零 Token。 */
export async function extractDocxText(buf: ArrayBuffer | Uint8Array): Promise<string> {
  const bytes = buf instanceof Uint8Array ? buf : new Uint8Array(buf);
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  // 找 EOCD
  let eocd = -1;
  for (let i = bytes.length - 22; i >= 0; i--) {
    if (view.getUint32(i, true) === 0x06054b50) { eocd = i; break; }
  }
  if (eocd < 0) throw new Error("不是有效的 docx 文件");
  const count = view.getUint16(eocd + 10, true);
  let off = view.getUint32(eocd + 16, true);
  const dec = new TextDecoder();
  for (let n = 0; n < count; n++) {
    if (view.getUint32(off, true) !== 0x02014b50) break;
    const method = view.getUint16(off + 10, true);
    const compSize = view.getUint32(off + 20, true);
    const nameLen = view.getUint16(off + 28, true);
    const extraLen = view.getUint16(off + 30, true);
    const commentLen = view.getUint16(off + 32, true);
    const localOff = view.getUint32(off + 42, true);
    const name = dec.decode(bytes.subarray(off + 46, off + 46 + nameLen));
    if (name === "word/document.xml") {
      const lNameLen = view.getUint16(localOff + 26, true);
      const lExtraLen = view.getUint16(localOff + 28, true);
      const start = localOff + 30 + lNameLen + lExtraLen;
      const comp = bytes.subarray(start, start + compSize);
      let xmlBytes: Uint8Array;
      if (method === 0) xmlBytes = comp;
      else if (method === 8) {
        const stream = new Response(comp as BodyInit).body!.pipeThrough(new DecompressionStream("deflate-raw"));
        xmlBytes = new Uint8Array(await new Response(stream).arrayBuffer());
      } else throw new Error(`docx 压缩方式不支持（${method}）`);
      const xml = dec.decode(xmlBytes);
      return xml
        .replace(/<w:tab[^>]*\/>/g, "\t")
        .replace(/<\/w:p>/g, "\n")
        .replace(/<[^>]+>/g, "")
        .replace(/&lt;/g, "<").replace(/&gt;/g, ">")
        .replace(/&quot;/g, '"').replace(/&apos;/g, "'")
        .replace(/&amp;/g, "&")
        .replace(/\n{3,}/g, "\n\n").trim();
    }
    off += 46 + nameLen + extraLen + commentLen;
  }
  throw new Error("docx 里没有正文（word/document.xml）");
}

export function isDocxFile(filename: string, buf: ArrayBuffer | Uint8Array): boolean {
  const bytes = buf instanceof Uint8Array ? buf : new Uint8Array(buf);
  return /\.docx$/i.test(filename) || (bytes[0] === 0x50 && bytes[1] === 0x4b);
}
