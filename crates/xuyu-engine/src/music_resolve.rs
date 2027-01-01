//! 音源取链播放：执行用户导入的 MusicFree 插件 / 洛雪脚本解析播放地址。
//! 执行层为内嵌音核副本（crates/music-core + plugin-musicfree + plugin-lx，
//! 2027-01-01 自 yinkernel 复制，MIT，独立各一份，改插件层两边都要改）。
//! 絮语不内置任何音源；脚本只在 QuickJS 沙箱里跑，碰不到文件系统。
use music_core::{Song, Source};
use plugin_lx::{LxScript, LxSource};
use plugin_musicfree::{MusicFreePlugin, PluginConfig};
use serde::Deserialize;
use serde_json::Value;
use std::time::Duration;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolveSource {
    pub kind: String, // musicfree / lx / unknown
    pub name: String,
    pub code: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolveSong {
    pub id: String,
    pub platform: String,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub duration_secs: Option<u64>,
    pub extra: Value,
}

const PER_SOURCE_TIMEOUT: Duration = Duration::from_secs(25);
const MAX_SOURCES: usize = 10;
const MAX_CODE_BYTES: usize = 2 * 1024 * 1024;

fn valid_url(u: &str) -> bool {
    (u.starts_with("https://") || u.starts_with("http://")) && u.len() <= 4096
}

async fn try_lx(code: String, song: &ResolveSong) -> Result<String, String> {
    let script = LxScript::from_code(code).map_err(|e| e.to_string())?;
    let src = LxSource::new(script);
    let s = Song {
        id: song.id.clone(),
        source: song.platform.clone(),
        title: song.title.clone(),
        artist: song.artist.clone(),
        album: song.album.clone(),
        duration_secs: song.duration_secs,
        cover_url: None,
        extra: song.extra.clone(),
    };
    src.play_url(&s).await.map_err(|e| e.to_string())
}

async fn try_musicfree(name: String, code: String, song: &ResolveSong) -> Result<String, String> {
    let plugin = MusicFreePlugin::from_code(name, code, PluginConfig::new())
        .map_err(|e| e.to_string())?;
    // 插件取链认自己 search 埋的扩展字段：先用插件搜同名曲，挑标题最像的取链；
    // 搜不到再拿搜索层曲目直试（部分插件只认 id）。
    let query = format!("{} {}", song.title, song.artist).trim().to_string();
    if let Ok(found) = plugin.search(&query, 10).await {
        let want = song.title.to_lowercase();
        let pick = found.iter().find(|f| f.title.to_lowercase().contains(&want))
            .or_else(|| found.first());
        if let Some(f) = pick {
            if let Ok(url) = plugin.play_url(f).await {
                if valid_url(&url) { return Ok(url); }
            }
        }
    }
    let s = Song {
        id: song.id.clone(),
        source: plugin.name().to_string(),
        title: song.title.clone(),
        artist: song.artist.clone(),
        album: song.album.clone(),
        duration_secs: song.duration_secs,
        cover_url: None,
        extra: song.extra.get("lxMusicInfo").cloned().unwrap_or(Value::Null),
    };
    plugin.play_url(&s).await.map_err(|e| e.to_string())
}

/// 逐个试启用音源，第一个取到合法播放地址的胜出；全失败汇总各源错误。
pub async fn music_resolve_url(sources: Vec<ResolveSource>, song: ResolveSong) -> Result<String, String> {
    if sources.is_empty() {
        return Err("还没导入音源：去音乐页「音源导入」导入你自己的 MusicFree 插件或洛雪脚本".into());
    }
    let mut errors = Vec::new();
    for src in sources.into_iter().take(MAX_SOURCES) {
        if src.code.len() > MAX_CODE_BYTES {
            errors.push(format!("{}：脚本超过 2MiB 上限", src.name));
            continue;
        }
        let fut = async {
            match src.kind.as_str() {
                "lx" => try_lx(src.code.clone(), &song).await,
                "musicfree" => try_musicfree(src.name.clone(), src.code.clone(), &song).await,
                _ => match try_lx(src.code.clone(), &song).await {
                    Ok(u) => Ok(u),
                    Err(_) => try_musicfree(src.name.clone(), src.code.clone(), &song).await,
                },
            }
        };
        match tokio::time::timeout(PER_SOURCE_TIMEOUT, fut).await {
            Ok(Ok(url)) if valid_url(&url) => return Ok(url),
            Ok(Ok(url)) => errors.push(format!("{}：返回非法地址 {}", src.name, &url[..url.len().min(80)])),
            Ok(Err(e)) => errors.push(format!("{}：{e}", src.name)),
            Err(_) => errors.push(format!("{}：取链超时（25 秒）", src.name)),
        }
    }
    Err(format!("所有音源取链失败：{}", errors.join("；")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn song() -> ResolveSong {
        ResolveSong {
            id: "186016".into(), platform: "wy".into(), title: "晴天".into(),
            artist: "周杰伦".into(), album: Some("叶惠美".into()), duration_secs: Some(269),
            extra: json!({"lxPlatform":"wy","lxMusicInfo":{"songmid":186016,"name":"晴天","singer":"周杰伦"}}),
        }
    }

    #[tokio::test]
    async fn lx_script_resolves_url() {
        let code = "/*\n * @name 测试洛雪源\n * @version 1.0.0\n */\n\
            const { EVENT_NAMES, on, send } = globalThis.lx;\n\
            on(EVENT_NAMES.request, ({source, info}) => Promise.resolve('https://example.com/' + source + '/' + info.musicInfo.songmid + '.mp3'));\n\
            send(EVENT_NAMES.inited, { sources: { wy: { type: 'music', actions: ['musicUrl'], qualitys: ['320k'] } } });";
        let url = music_resolve_url(vec![ResolveSource {
            kind: "lx".into(), name: "测试洛雪源".into(), code: code.into(),
        }], song()).await.unwrap();
        assert_eq!(url, "https://example.com/wy/186016.mp3");
    }

    #[tokio::test]
    async fn musicfree_plugin_search_then_resolve() {
        let code = r#"module.exports = {
          platform: "FakeMF", version: "1.0.0",
          async search(query) { return { isEnd: true, data: [{ id: "42", title: "晴天", artist: "周杰伦", myHash: "abc" }] }; },
          async getMediaSource(item) { if (!item.myHash) throw new Error("extra 未透传"); return { url: "https://example.com/mf/" + item.id + ".mp3" }; }
        };"#;
        let url = music_resolve_url(vec![ResolveSource {
            kind: "musicfree".into(), name: "FakeMF".into(), code: code.into(),
        }], song()).await.unwrap();
        assert_eq!(url, "https://example.com/mf/42.mp3");
    }

    /// 真联网：洛雪脚本经 lx.request 真请求公网再返回地址（手动跑 --ignored）。
    #[tokio::test]
    #[ignore]
    async fn lx_request_real_network() {
        let code = "/*\n * @name 联网测试源\n */\n\
            const { EVENT_NAMES, on, send, request } = globalThis.lx;\n\
            on(EVENT_NAMES.request, ({source}) => new Promise((resolve, reject) => {\n\
              request('https://archive.org/', { method: 'GET' }, (err, resp) => {\n\
                if (err) reject(err); else resolve('https://example.com/' + source + '/' + resp.statusCode + '.mp3');\n\
              });\n\
            }));\n\
            send(EVENT_NAMES.inited, { sources: { wy: { type: 'music', actions: ['musicUrl'], qualitys: ['320k'] } } });";
        let url = music_resolve_url(vec![ResolveSource {
            kind: "lx".into(), name: "联网测试源".into(), code: code.into(),
        }], song()).await.unwrap();
        assert_eq!(url, "https://example.com/wy/200.mp3");
    }

    #[tokio::test]
    async fn no_source_and_all_fail_errors() {
        assert!(music_resolve_url(vec![], song()).await.unwrap_err().contains("还没导入音源"));
        let err = music_resolve_url(vec![ResolveSource {
            kind: "lx".into(), name: "坏源".into(), code: "const x=1;".into(),
        }], song()).await.unwrap_err();
        assert!(err.contains("坏源"), "{err}");
    }
}
