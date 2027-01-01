# 音源导入与音核搜索嵌入（2027-01-01 落地，堆本地未推）

## 已落地
- **音源导入入口**（音乐页「音源导入」）：链接导入（单脚本或订阅列表自动识别，订阅逐个拉取上限 30）、文件导入、粘贴代码、已导入列表（启用/停用/删除）、导出/恢复备份 JSON。识别 MusicFree 插件与洛雪 LX 脚本元数据（名称/版本/作者/平台），同名同类或同链接去重更新。代码只存本机 localStorage，2MiB 上限；链接拉取走后端 `music_fetch_source`（仅 https、2MiB、20s）。
- **音核搜索嵌入**：`crates/xuyu-engine/src/music_search.rs` 自 yinkernel `search-platforms` 复制（MIT，与音核仓完全独立各一份，改搜索层两边都要改），零新依赖（复用引擎 reqwest+rustls 根证书）。五平台聚合搜索只查元数据、失败隔离，Tauri 命令 `music_search`，音乐页「搜索歌曲」可搜可加入队列（曲目带平台与 lxMusicInfo 袋子持久化）。
- 实测：解析器 fixture 8/8；真实搜索「周杰伦」网易云/酷狗/酷我各 5 条，QQ音乐 HTTP 500、咪咕请求失败（云出口美国 IP，已知尾巴，国内真机待验）；前端 vitest 音源 3/3 + 音乐 3/3，tsc 干净。

## 脚本执行取链（2027-01-01 已嵌，堆本地未推）
按路线 1 复制音核 `music-core` + `plugin-musicfree` + `plugin-lx` 为内嵌 crate
（`crates/` 下，MIT，独立各一份，改插件层两边都要改；与记忆核独立化同模式）。
- 引擎 `music_resolve.rs`：逐个试已启用音源（上限 10 个、单源 25 秒超时、脚本 2MiB 上限），
  洛雪按平台+lxMusicInfo 取链，MusicFree 先用插件自己搜同名曲再 getMediaSource；
  全失败汇总各源错误明示。Tauri 命令 `music_resolve_url`。
- 前端：点搜索曲/队列曲自动取链播放，取链中与失败原因明示（音乐页+悬浮条）；
  取到的地址不持久化（会过期），重启后重新取链。
- fake-IP 例外：域名全部解析到 198.18.0.0/15（Clash 等代理）时放行，字面私网 IP 仍拦截；
  此改动在内嵌副本，音核仓同步时一并带上。
- 实测：取链单测 3/3（洛雪/MusicFree/失败汇总）；洛雪脚本经 lx.request 真联网请求公网
  返回 200 再取链成功（ignored 测试手动跑）；music-core 12 + plugin-lx 5 + plugin-musicfree 22
  + xuyu-engine 118 全过；前端 vitest 321 passed/1 skipped，tsc 干净。
- 未验：真机装机（rquickjs C 代码 Android NDK 编译靠 CI 实证、APK 体积增量未实测、
  真实第三方音源脚本取链未跑——絮语不内置音源，用户导入自己的再验）。
