<p align="center"><img src="assets/app-icon.png" width="120" alt="絮语 Xuyu"></p>

# 絮语 Xuyu（Android）

[简体中文](README.md) · [English](README.en.md) · [日本語](README.ja.md) · [한국어](README.ko.md)

絮语是一个安卓上的 AI 朋友聊天应用。界面是消息、通讯录、动态、我的四个 Tab，跟普通聊天软件一样用；通讯录里的朋友是你自己写人设的 AI，每个朋友的人设、记忆、聊天记录、上下文占用和绑定的模型互相隔离。

没有账号，没有云同步。数据存在手机本地，模型用你自己的 API Key（BYOK），也可以接局域网里的 Ollama。

当前版本 1.0.40（versionCode 1000050），Android 10+，arm64 APK 约 8.9 MiB。下载在 [Releases](https://github.com/yac0v0/xuyumob/releases)，桌面端和官网在 [xuyu.lxi.be](https://xuyu.lxi.be)。

## 能做什么

- **人设**：结构化字段或自由文本两种写法。docx / txt / md 人设文件直接导入，本地解析、预览确认后建朋友，不用先转成角色卡；也支持 Tavern 角色卡 V2 和 DeepSeek 导出包导入（可选角色、可勾会话，多会话按时间合并去重，图片/语音/视频附件带限额导入）。
- **世界书**：条目按触发词注入，平时不占 Token；也可以设为常驻注入，每轮都带。编辑页有一键全部常驻。
- **记忆**：本地记忆系统（絮记 xuji-core），写入不调用模型、不花 Token。每轮注入有上限，默认记忆 600 Token、摘要 200 Token、最近 15 轮，都可以调。聊天原文一直留在本地，不会因为压缩被删。
- **模型**：每个朋友单独绑模型，没有全局默认。支持思考档位的模型可以选档（关闭/低/高/最高），默认关闭，聊天顶栏能看到当前档位并切换。
- **上下文占用**：聊天页底部显示这个朋友累计用掉的 Token（全部轮次输入+输出相加，认 API 返回的 usage）和模型窗口上限，点开看人设/世界书/记忆/历史/输入/输出的分项。
- **提示词包**：可开关的附加提示词模块，启用后按范围（全局/单个朋友）自动注入，占用计入上下文；也可以在输入框里临时插入一次。
- **插件**：主题和气泡样式走插件包，装了才生效，不装就是默认样子。开发说明见 [docs/PLUGIN-DEVELOPMENT.md](docs/PLUGIN-DEVELOPMENT.md)。
- **备份**：手动导出/导入，默认加密，API Key 不进备份。
- **日志**：设置里可导出详细日志（只记计数和状态，不记人设和聊天正文，Key 打码），导出时显示保存位置。

## 还没有的

群聊、云同步、账号、实时语音、AI 主动发消息、朋友之间互认、端侧大模型。这些现在都没有，别指望装上就有。

## 自己构建

需要 Node、Rust、JDK 17 和 Android SDK/NDK。版本号唯一真源是根目录 `version.json`。

```bash
npm install
npm test                 # 前端 Vitest
npm run typecheck
cargo test -p xuyu-engine
node scripts/version.mjs check
```

正式签名包用 `scripts/android-release.ps1` 构建，签名密钥不在仓库里，通过环境变量 `XUYU_KEYSTORE_PROPERTIES` 指向仓库外的配置；没有正式签名配置时 release 构建会直接失败，不会退化成 debug 签名。细节见脚本和 `docs/发布流程.md`。

## 目录

```
src/                  前端（React + TypeScript + Vite）
src/pages/            页面与页面级测试
crates/xuyu-engine/   Rust 引擎：SQLite、聊天组装、记忆接线、备份、插件
src-tauri/            Tauri 2 安卓壳与命令层
scripts/              版本同步、签名构建、审计脚本
docs/                 插件开发、发布流程、内测说明
```

## 安全说明

- API Key 用 Android Keystore 主密钥加密保存，前端拿不到明文，日志里只有掩码。
- 只申请网络权限，不申请通讯录、定位、短信、相册、通知。
- 默认强制 HTTPS。局域网 Ollama 是唯一的明文例外，需要你自己填地址。

## 许可

见 [LICENSE](LICENSE)。
