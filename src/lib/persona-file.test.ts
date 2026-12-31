import { describe, expect, it } from "vitest";
import {
  PERSONA_FILE_MAX_BYTES,
  decodePersonaFile,
  nameFromFilename,
  parsePersonaFile,
  personaFileSizeError,
} from "./persona-file";

describe("parsePersonaFile 标题三式", () => {
  it("Markdown # 作名字、## 分段", () => {
    const { draft, warnings } = parsePersonaFile(
      "# 沈清晏\n\n## 性格\n温柔克制\n\n## 背景\n江南书商之子\n",
      "x.md",
    );
    expect(draft.name).toBe("沈清晏");
    expect(draft.persona.mode).toBe("structured");
    expect(draft.persona.fields.personality).toBe("温柔克制");
    expect(draft.persona.fields.background).toBe("江南书商之子");
    expect(warnings).toEqual([]);
  });

  it("「字段名：」行首 + 同行值", () => {
    const { draft } = parsePersonaFile(
      "名字：阿澈\n备注：澈哥\n签名：山高水长\n性格：爽朗\n说话方式：短句，爱用语气词\n",
      "a.txt",
    );
    expect(draft.name).toBe("阿澈");
    expect(draft.remark).toBe("澈哥");
    expect(draft.signature).toBe("山高水长");
    expect(draft.persona.fields.personality).toBe("爽朗");
    expect(draft.persona.fields.speaking).toBe("短句，爱用语气词");
  });

  it("【字段名】括号式", () => {
    const { draft } = parsePersonaFile(
      "【网名】小满\n【人设】\n元气满满\n【底线】不许提旧事\n",
      "b.md",
    );
    expect(draft.name).toBe("小满");
    expect(draft.persona.fields.personality).toBe("元气满满");
    expect(draft.persona.fields.bottomLine).toBe("不许提旧事");
  });

  it("## 字段：同行值", () => {
    const { draft } = parsePersonaFile("## 性格：沉稳\n## 语气：慢条斯理\n", "c.md");
    expect(draft.persona.fields.personality).toBe("沉稳");
    expect(draft.persona.fields.speaking).toBe("慢条斯理");
    expect(draft.name).toBe("c");
  });
});

describe("parsePersonaFile 同义词映射（审计 §3）", () => {
  it("基础资料全字段", () => {
    const { draft, warnings } = parsePersonaFile(
      [
        "姓名：林晚",
        "一句话：夜航的灯塔",
        "性别：女",
        "年龄：24岁",
        "生日：2001-03-05",
        "地区：上海",
        "标签：治愈, 夜猫子、文艺",
        "分组：常聊",
      ].join("\n"),
      "d.txt",
    );
    expect(draft.name).toBe("林晚");
    expect(draft.signature).toBe("夜航的灯塔");
    expect(draft.gender).toBe("女");
    expect(draft.age).toBe(24);
    expect(draft.birthday).toBe("2001-03-05");
    expect(draft.region).toBe("上海");
    expect(draft.tags).toEqual(["治愈", "夜猫子", "文艺"]);
    expect(draft.groupName).toBe("常聊");
    expect(warnings).toEqual([]);
  });

  it("人设五字段 + 开场白 + 示例对话", () => {
    const { draft } = parsePersonaFile(
      [
        "设定：外冷内热",
        "经历：少年离家",
        "口癖：句尾带「呢」",
        "与我的关系：青梅竹马",
        "雷区：别提父亲",
        "第一句话：你来了。",
        "对话示例：",
        "我：在吗",
        "他：在呢",
      ].join("\n"),
      "e.txt",
    );
    expect(draft.persona.fields.personality).toBe("外冷内热");
    expect(draft.persona.fields.background).toBe("少年离家");
    expect(draft.persona.fields.speaking).toBe("句尾带「呢」");
    expect(draft.persona.fields.relation).toBe("青梅竹马");
    expect(draft.persona.fields.bottomLine).toBe("别提父亲");
    expect(draft.persona.greeting).toBe("你来了。");
    // 示例对话里的「我：/他：」不误切段
    expect(draft.persona.examples).toBe("我：在吗\n他：在呢");
  });

  it("世界观并入 background、同段重复合并", () => {
    const { draft } = parsePersonaFile("背景：生于海边\n世界观：潮汐决定节庆\n", "f.txt");
    expect(draft.persona.fields.background).toBe("生于海边\n潮汐决定节庆");
  });

  it("生日非 ISO 格式警告但保留原文", () => {
    const { draft, warnings } = parsePersonaFile("名字：甲\n生日：3月5日\n", "g.txt");
    expect(draft.birthday).toBe("3月5日");
    expect(warnings.some((w) => w.includes("生日"))).toBe(true);
  });
});

describe("parsePersonaFile 无标题 / 未识别 / 文件名取名", () => {
  it("无标题纯文本整段进 persona.text，名字取文件名", () => {
    const { draft, lorebook, warnings } = parsePersonaFile(
      "他是一个沉默的守塔人。\n每晚擦亮灯芯，等一艘不会来的船。",
      "守塔人.md",
    );
    expect(draft.name).toBe("守塔人");
    expect(draft.persona.mode).toBe("text");
    expect(draft.persona.text).toContain("守塔人");
    expect(lorebook).toEqual([]);
    expect(warnings).toEqual([]);
  });

  it("nameFromFilename 去路径去扩展名", () => {
    expect(nameFromFilename("阿澈.txt")).toBe("阿澈");
    expect(nameFromFilename("/tmp/小满.MD")).toBe("小满");
    expect(nameFromFilename("无扩展名")).toBe("无扩展名");
  });

  it("未识别段并入背景并警告（喜好已扩表归性格，真未识别才汇总）", () => {
    const { draft, warnings } = parsePersonaFile(
      "名字：甲\n性格：温和\n\n## 喜好\n爱吃辣，不吃香菜\n\n## 玄学杂谈\n命里带水\n",
      "h.md",
    );
    expect(draft.persona.fields.personality).toContain("喜好：爱吃辣");
    expect(draft.persona.fields.background).toContain("玄学杂谈");
    expect(warnings.some((w) => w.includes("未识别段落「玄学杂谈」"))).toBe(true);
    expect(warnings.some((w) => w.includes("未识别段落「喜好」"))).toBe(false);
  });

  it("多个未识别段只汇总一条提醒，内容全并入背景", () => {
    const secs = Array.from({ length: 20 }, (_, i) => `## 杂项${i}\n内容${i}`).join("\n\n");
    const { draft, warnings } = parsePersonaFile(`名字：甲\n性格：温和\n\n${secs}\n`, "many.md");
    const unknown = warnings.filter((w) => w.startsWith("未识别段落"));
    expect(unknown).toHaveLength(1);
    expect(unknown[0]).toContain("等 20 段");
    expect(unknown[0]).toContain("「杂项0」");
    expect(draft.persona.fields.background).toContain("内容19");
  });

  it("标题下未分段文字并入背景并警告", () => {
    const { draft, warnings } = parsePersonaFile(
      "# 乙\n一个在旧书店打工的青年。\n\n## 性格\n安静\n",
      "i.md",
    );
    expect(draft.name).toBe("乙");
    expect(draft.persona.fields.background).toContain("旧书店");
    expect(warnings.some((w) => w.includes("未分段"))).toBe(true);
  });

  it("空文件：文件名作名字 + 警告", () => {
    const { draft, warnings } = parsePersonaFile("  \n", "空人设.txt");
    expect(draft.name).toBe("空人设");
    expect(warnings.some((w) => w.includes("为空"))).toBe(true);
  });
});

describe("parsePersonaFile 作息正则", () => {
  it("HH:MM 起止", () => {
    const { draft } = parsePersonaFile("名字：甲\n作息：8:00-23:30\n", "j.txt");
    expect(draft.schedule).toEqual({ start: "08:00", end: "23:30" });
  });

  it("「8点到23点」中文式", () => {
    const { draft } = parsePersonaFile("名字：甲\n在线时间：早上8点到晚上11点\n", "k.txt");
    expect(draft.schedule).toEqual({ start: "08:00", end: "23:00" });
  });

  it("提不到时间用默认并警告", () => {
    const { draft, warnings } = parsePersonaFile("名字：甲\n作息：随缘上线\n", "l.txt");
    expect(draft.schedule).toEqual({ start: "08:00", end: "22:00" });
    expect(warnings.some((w) => w.includes("作息"))).toBe(true);
  });
});

describe("parsePersonaFile 世界书", () => {
  it("## 世界书 + ### 条目（关键词）", () => {
    const { lorebook, warnings } = parsePersonaFile(
      [
        "名字：甲",
        "## 世界书",
        "### 故乡（关键词：老家,故里）",
        "他生在临水小镇。",
        "### 旧伤（关键词：伤疤）",
        "左手有道疤。",
      ].join("\n"),
      "m.md",
    );
    expect(lorebook).toHaveLength(2);
    expect(lorebook[0]).toMatchObject({
      title: "故乡",
      keywords: ["老家", "故里"],
      content: "他生在临水小镇。",
      enabled: true,
      constant: false,
    });
    expect(lorebook[1].title).toBe("旧伤");
    expect(warnings).toEqual([]);
  });

  it("条目：行 + 关键词行", () => {
    const { lorebook } = parsePersonaFile(
      "名字：甲\n条目：秘密基地\n关键词：基地、树屋\n村口老槐树上的树屋。\n",
      "n.txt",
    );
    expect(lorebook).toHaveLength(1);
    expect(lorebook[0]).toMatchObject({
      title: "秘密基地",
      keywords: ["基地", "树屋"],
      content: "村口老槐树上的树屋。",
      constant: false,
    });
  });

  it("无关键词条目以标题作触发词非常驻（不白烧 Token）", () => {
    const { lorebook, warnings } = parsePersonaFile(
      "名字：甲\n条目：口头禅\n他总说「慢慢来」。\n",
      "o.txt",
    );
    expect(lorebook[0].keywords).toEqual(["口头禅"]);
    expect(lorebook[0].constant).toBe(false);
    expect(warnings.some((w) => w.includes("常驻"))).toBe(false);
  });

  it("空内容条目跳过并警告", () => {
    const { lorebook, warnings } = parsePersonaFile(
      "名字：甲\n条目：空条目（关键词：空）\n性格：温和\n",
      "p.txt",
    );
    expect(lorebook).toEqual([]);
    expect(warnings.some((w) => w.includes("没有内容"))).toBe(true);
  });
});

describe("编码与大小校验", () => {
  it("UTF-8 优先", () => {
    const buf = new TextEncoder().encode("名字：甲");
    expect(decodePersonaFile(buf)).toEqual({ text: "名字：甲", encoding: "utf-8" });
  });

  it("UTF-8 非法序列回退 GBK", () => {
    // 「名字」GBK 编码字节
    const gbk = new Uint8Array([0xc3, 0xfb, 0xd7, 0xd6]);
    const out = decodePersonaFile(gbk);
    expect(out.encoding).toBe("gbk");
    expect(out.text).toBe("名字");
  });

  it("2MB 上限校验", () => {
    expect(personaFileSizeError(PERSONA_FILE_MAX_BYTES)).toBeNull();
    expect(personaFileSizeError(PERSONA_FILE_MAX_BYTES + 1)).toContain("上限 2MB");
  });
});

import { extractDocxText, isDocxFile } from "./persona-file";
import { existsSync, readFileSync } from "node:fs";
// 真实人设 docx 是本机私有样本，不进仓：路径经环境变量给，缺失时跳过（CI 不挂）。
const DOCX_SAMPLE = process.env.XUYU_DOCX_SAMPLE ?? "";
describe("docx 原生导入", () => {
  it.skipIf(!DOCX_SAMPLE || !existsSync(DOCX_SAMPLE))(
    "真实人设 docx 解出正文并识别姓名",
    async () => {
      const buf = readFileSync(DOCX_SAMPLE);
      expect(isDocxFile("x.docx", buf)).toBe(true);
      const text = await extractDocxText(buf);
      expect(text.length).toBeGreaterThan(20000);
      const { draft } = parsePersonaFile(text, "人设.docx");
      expect(draft.name).toBeTruthy();
    },
  );
});

describe("导入段落自动识别扩别名（实机 docx）", () => {
  it("家世/外貌/关系/经历等归位字段，未识别才汇总", () => {
    const text = [
      "【{{char}}/你的角色】",
      "姓名：劭某",
      "英文名：Luther",
      "性别：男",
      "年龄：33岁",
      "家世背景：港岛世家旁支",
      "成长经历：少年离家求学",
      "性格：冷静克制",
      "外貌：眉眼深邃",
      "穿衣风格：深色西装",
      "饮食习惯：不吃辣",
      "三观：利益优先",
      "与{{user}}的过往：自幼资助抚养",
      "排雷：不接受背叛",
      "【劭某的人际关系】【{{char}}/你的其他角色】",
      "•劭父：他的父亲，关系疏离。",
      "•林妍：台面女伴，无亲密接触。",
      "【{{user}}/我的角色】",
      "姓名：不该覆盖",
      "性别：女",
      "家世：普通家庭",
      "【时代与空间定位】",
      "时代定位：现代微架空",
      "空间定位：以香港为核心",
    ].join("\n");
    const { draft, lorebook, warnings } = parsePersonaFile(text, "card.docx");
    expect(draft.name).toBe("劭某"); // 用户段姓名不覆盖
    expect(draft.gender).toBe("男");
    expect(draft.persona.fields.background).toContain("家世背景：港岛世家旁支");
    expect(draft.persona.fields.background).toContain("成长经历：少年离家求学");
    expect(draft.persona.fields.background).toContain("英文名：Luther");
    expect(draft.persona.fields.personality).toContain("外貌：眉眼深邃");
    expect(draft.persona.fields.personality).toContain("穿衣风格：深色西装");
    expect(draft.persona.fields.personality).toContain("三观：利益优先");
    expect(draft.persona.fields.relation).toContain("自幼资助抚养");
    expect(draft.persona.fields.relation).toContain("我的角色");
    expect(draft.persona.fields.bottomLine).toContain("不接受背叛");
    // 人际关系人物进世界书，标题作关键词非常驻
    expect(lorebook.map((e) => e.title)).toEqual(
      expect.arrayContaining(["劭父", "林妍", "时代定位", "空间定位"]),
    );
    expect(lorebook.find((e) => e.title === "劭父")?.keywords).toEqual(["劭父"]);
    expect(lorebook.find((e) => e.title === "劭父")?.constant).toBe(false);
    expect(warnings.some((w) => w.includes("未识别段落"))).toBe(false);
    expect(warnings.some((w) => w.includes("重复出现"))).toBe(false);
  });
});
