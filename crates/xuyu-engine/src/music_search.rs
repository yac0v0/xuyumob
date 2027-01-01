//! 音核搜索层嵌入副本（2027-01-01 自 yinkernel search-platforms 复制，MIT，
//! 与音核仓完全独立各一份，改搜索层两边都要改）。只查元数据/歌词，
//! 不取播放地址；播放走用户导入的 MusicFree 插件/洛雪脚本（执行层未嵌，见 docs）。
use serde::Serialize;
use serde_json::{json, Value};
use std::time::Duration;

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MusicSong {
    pub id: String,
    pub source: String,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub duration_secs: Option<u64>,
    pub cover_url: Option<String>,
    pub extra: Value,
}
pub type Song = MusicSong;

pub const PLATFORMS: [(&str, &str); 5] = [("wy","网易云"),("tx","QQ音乐"),("kg","酷狗"),("kw","酷我"),("mg","咪咕")];

fn enc(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b { b'A'..=b'Z'|b'a'..=b'z'|b'0'..=b'9'|b'-'|b'_'|b'.'|b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")) }
    }
    out
}

async fn get_json(client: &reqwest::Client, url: &str, referer: Option<&str>) -> Result<Value, String> {
    let mut rb = client.get(url).header("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36");
    if let Some(r) = referer { rb = rb.header("Referer", r); }
    let resp = rb.send().await.map_err(|e| e.to_string())?;
    let status = resp.status();
    let bytes = crate::providers::read_body_capped(resp, 4*1024*1024).await?;
    let text = String::from_utf8_lossy(&bytes);
    if !status.is_success() { return Err(format!("HTTP {}", status.as_u16())); }
    let start = text.find(['{','[']).unwrap_or(0);
    let end = text.rfind(['}',']']).map(|i| i+1).unwrap_or(text.len());
    serde_json::from_str(&text[start..end]).map_err(|e| format!("响应不是 JSON: {e}"))
}

async fn search_platform(client: &reqwest::Client, platform: &str, query: &str, limit: usize) -> Result<Vec<Song>, String> {
    let q = enc(query);
    match platform {
        "kw" => Ok(parse_kw(&get_json(client, &format!("http://search.kuwo.cn/r.s?client=kt&all={q}&pn=0&rn={limit}&uid=794762570&ver=kwplayer_ar_9.2.2.1&vipver=1&show_copyright_off=1&newver=1&ft=music&cluster=0&strategy=2012&encoding=utf8&rformat=json&vermerge=1&mobi=1&issubtitle=1"), None).await?)),
        "kg" => {
            if let Ok(v) = get_json(client, &format!("http://mobilecdn.kugou.com/api/v3/search/song?format=json&keyword={q}&page=1&pagesize={limit}&showtype=1"), None).await {
                let s = parse_kg(&v); if !s.is_empty() { return Ok(s); }
            }
            Ok(parse_kg(&get_json(client, &format!("https://songsearch.kugou.com/song_search_v2?keyword={q}&page=1&pagesize={limit}&userid=-1&clientver=&platform=WebFilter&tag=em&filter=2&iscorrection=1&privilege_filter=0"), Some("https://www.kugou.com/")).await?))
        }
        "tx" => {
            let s = parse_tx(&get_json(client, &format!("https://c.y.qq.com/soso/fcgi-bin/client_search_cp?ct=24&qqmusic_ver=1298&new_json=1&remoteplace=txt.yqq.song&t=0&aggr=1&cr=1&catZhida=1&lossless=0&flag_qc=0&p=1&n={limit}&w={q}&g_tk=5381&loginUin=0&hostUin=0&format=json&inCharset=utf8&outCharset=utf-8&notice=0&platform=yqq.json&needNewCode=0"), Some("https://y.qq.com/")).await?);
            if !s.is_empty() { return Ok(s); }
            Ok(parse_tx_smartbox(&get_json(client, &format!("https://c.y.qq.com/splcloud/fcgi-bin/smartbox_new.fcg?is_xml=0&format=json&key={q}&g_tk=5381&loginUin=0&hostUin=0&inCharset=utf8&outCharset=utf-8&notice=0&platform=yqq.json&needNewCode=0"), Some("https://y.qq.com/")).await?))
        }
        "wy" => Ok(parse_wy(&get_json(client, &format!("https://music.163.com/api/cloudsearch/pc?s={q}&type=1&offset=0&limit={limit}"), Some("https://music.163.com/")).await?)),
        "mg" => {
            let mut s = parse_mg(&get_json(client, &format!("https://app.u.nf.migu.cn/pc/resource/song/item/search/v1.0?text={q}&pageNo=1&pageSize={limit}"), Some("https://music.migu.cn/v5/")).await?);
            s.truncate(limit); Ok(s)
        }
        _ => Err(format!("未知平台 {platform}")),
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MusicSearchResult { pub songs: Vec<Song>, pub errors: Vec<String> }

/// 五平台聚合搜索（失败隔离，单平台失败不拖垮全部）。
pub async fn music_search(query: &str, limit: usize) -> Result<MusicSearchResult, String> {
    let query = query.trim();
    if query.is_empty() { return Err("搜索词为空".into()); }
    let limit = limit.clamp(1, 30);
    let client = crate::providers::http_client(Duration::from_secs(20), None)?;
    let mut songs = Vec::new(); let mut errors = Vec::new();
    // 顺序请求控速，避免五平台并发触发风控；单平台 20s 上限
    for (code, label) in PLATFORMS {
        match search_platform(&client, code, query, limit).await {
            Ok(mut v) => songs.append(&mut v),
            Err(e) => errors.push(format!("{label}: {e}")),
        }
    }
    Ok(MusicSearchResult { songs, errors })
}

/// 拉取用户音源链接文本（导入用）：仅 https、2MiB 上限、20s 超时。
pub async fn fetch_source_text(url: &str) -> Result<String, String> {
    let url = url.trim();
    if !url.to_ascii_lowercase().starts_with("https://") { return Err("音源链接只支持 https".into()); }
    let client = crate::providers::http_client(Duration::from_secs(20), None)?;
    let resp = client.get(url).header("User-Agent", "Xuyu/1.0").send().await.map_err(|e| e.to_string())?;
    if !resp.status().is_success() { return Err(format!("HTTP {}", resp.status().as_u16())); }
    let bytes = crate::providers::read_body_capped(resp, 2*1024*1024).await?;
    String::from_utf8(bytes).map_err(|_| "音源文件不是 UTF-8 文本".to_string())
}

fn s(v: &Value) -> String {
    match v {
        Value::String(x) => x.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}
fn strip_tags(x: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in x.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&amp;", "&").trim().to_string()
}
fn interval(secs: u64) -> String { format!("{:02}:{:02}", secs / 60, secs % 60) }
fn size_str(bytes: u64) -> String {
    if bytes == 0 { return String::new(); }
    format!("{:.2} MB", bytes as f64 / 1024.0 / 1024.0)
}
fn types_json(pairs: &[(&str, String)]) -> (Value, Value) {
    // 洛雪 musicInfo 同时带 types 数组和 _types 对象
    let types: Vec<Value> = pairs.iter()
        .map(|(t, size)| json!({ "type": t, "size": size })).collect();
    let mut map = serde_json::Map::new();
    for (t, size) in pairs {
        map.insert(t.to_string(), json!({ "size": size }));
    }
    (Value::Array(types), Value::Object(map))
}
fn make_song(platform: &str, id: String, title: String, artist: String,
             album: Option<String>, duration_secs: Option<u64>,
             cover_url: Option<String>, music_info: Value) -> Song {
    Song {
        id, source: platform.to_string(), title, artist, album,
        duration_secs, cover_url,
        extra: json!({
            "lxPlatform": platform,
            "lxMusicInfo": music_info,
        }),
    }
}

/// 酷我 kw：abslist[]，MUSICRID="MUSIC_123"，N_MINFO 带各音质大小。
pub fn parse_kw(v: &Value) -> Vec<Song> {
    let Some(list) = v["abslist"].as_array() else { return vec![] };
    list.iter().filter_map(|item| {
        let rid = s(&item["MUSICRID"]);
        let songmid = rid.strip_prefix("MUSIC_").unwrap_or(&rid).to_string();
        if songmid.is_empty() { return None; }
        let title = strip_tags(&s(&item["NAME"]));
        let artist = strip_tags(&s(&item["ARTIST"]));
        let album = strip_tags(&s(&item["ALBUM"]));
        let duration: u64 = s(&item["DURATION"]).parse().unwrap_or(0);
        let pic = s(&item["web_albumpic_short"]);
        let cover = if pic.is_empty() { None }
            else { Some(format!("https://img1.kuwo.cn/star/albumcover/{pic}")) };
        // N_MINFO: "level:ff,bitrate:128,format:mp3,size:3.54Mb;level:...,bitrate:320,..."
        let mut pairs: Vec<(&str, String)> = Vec::new();
        for part in s(&item["N_MINFO"]).split(';') {
            let mut bitrate = "";
            let mut size = "";
            for kv in part.split(',') {
                if let Some((k, val)) = kv.split_once(':') {
                    match k.trim() {
                        "bitrate" => bitrate = val.trim(),
                        "size" => size = val.trim(),
                        _ => {}
                    }
                }
            }
            let quality = match bitrate {
                "128" => Some("128k"),
                "320" => Some("320k"),
                "2000" => Some("flac"),
                "4000" => Some("flac24bit"),
                _ => None,
            };
            if let Some(q) = quality {
                if !pairs.iter().any(|(t, _)| *t == q) {
                    pairs.push((q, size.to_string()));
                }
            }
        }
        let (types, _types) = types_json(&pairs);
        let info = json!({
            "name": title, "singer": artist, "source": "kw",
            "songmid": songmid, "albumId": s(&item["ALBUMID"]),
            "interval": interval(duration), "albumName": album,
            "img": cover, "types": types, "_types": _types, "typeUrl": {},
        });
        Some(make_song("kw", songmid, title, artist,
            if album.is_empty() { None } else { Some(album) },
            if duration == 0 { None } else { Some(duration) }, cover, info))
    }).collect()
}

/// 酷狗 kg 双形态：
/// - mobilecdn（2026-12-27 实测主路径）：data.info[]，hash/320hash/sqhash、
///   filesize/320filesize/sqfilesize、songname/singername/album_name/album_id/
///   audio_id/duration(秒)，封面在 trans_param.union_cover（{size} 占位）。
/// - songsearch（备选）：data.lists[]，FileHash/HQFileHash/SQFileHash/ResFileHash。
pub fn parse_kg(v: &Value) -> Vec<Song> {
    if let Some(list) = v["data"]["info"].as_array() {
        return list.iter().filter_map(|item| {
            let hash = s(&item["hash"]);
            if hash.is_empty() { return None; }
            let title = strip_tags(&s(&item["songname"]));
            let artist = strip_tags(&s(&item["singername"]));
            let album = strip_tags(&s(&item["album_name"]));
            let duration = item["duration"].as_u64().unwrap_or(0);
            let img = s(&item["trans_param"]["union_cover"]).replace("{size}", "240");
            let cover = if img.is_empty() { None } else { Some(img) };
            let mut pairs: Vec<(&str, String)> = Vec::new();
            let mut type_hashes = serde_json::Map::new();
            for (q, hash_key, size_key) in [
                ("128k", "hash", "filesize"),
                ("320k", "320hash", "320filesize"),
                ("flac", "sqhash", "sqfilesize"),
            ] {
                let h = s(&item[hash_key]);
                if !h.is_empty() && h.chars().any(|c| c != '0') {
                    let size = size_str(item[size_key].as_u64().unwrap_or(0));
                    pairs.push((q, size.clone()));
                    type_hashes.insert(q.into(), json!({ "hash": h, "size": size }));
                }
            }
            let (types, _) = types_json(&pairs);
            let info = json!({
                "name": title, "singer": artist, "source": "kg",
                "songmid": item["audio_id"].clone(), "albumId": s(&item["album_id"]),
                "interval": interval(duration), "albumName": album,
                "img": cover, "hash": hash,
                "types": types, "_types": Value::Object(type_hashes), "typeUrl": {},
            });
            Some(make_song("kg", hash, title, artist,
                if album.is_empty() { None } else { Some(album) },
                if duration == 0 { None } else { Some(duration) }, cover, info))
        }).collect();
    }
    let Some(list) = v["data"]["lists"].as_array() else { return vec![] };
    list.iter().filter_map(|item| {
        let hash = s(&item["FileHash"]);
        if hash.is_empty() { return None; }
        let title = strip_tags(&s(&item["SongName"]));
        let artist = strip_tags(&s(&item["SingerName"]));
        let album = strip_tags(&s(&item["AlbumName"]));
        let duration = item["Duration"].as_u64().unwrap_or(0);
        let img = s(&item["Image"]).replace("{size}", "240");
        let cover = if img.is_empty() { None } else { Some(img) };
        let mut pairs: Vec<(&str, String)> = vec![
            ("128k", size_str(item["FileSize"].as_u64().unwrap_or(0)))];
        let mut type_hashes = serde_json::Map::new();
        type_hashes.insert("128k".into(), json!({
            "hash": hash, "size": size_str(item["FileSize"].as_u64().unwrap_or(0)) }));
        for (q, hash_key, size_key) in [
            ("320k", "HQFileHash", "HQFileSize"),
            ("flac", "SQFileHash", "SQFileSize"),
            ("flac24bit", "ResFileHash", "ResFileSize"),
        ] {
            let h = s(&item[hash_key]);
            if !h.is_empty() && h.chars().any(|c| c != '0') {
                let size = size_str(item[size_key].as_u64().unwrap_or(0));
                pairs.push((q, size.clone()));
                type_hashes.insert(q.into(), json!({ "hash": h, "size": size }));
            }
        }
        let (types, _) = types_json(&pairs);
        let info = json!({
            "name": title, "singer": artist, "source": "kg",
            "songmid": item["Audioid"].clone(), "albumId": s(&item["AlbumID"]),
            "interval": interval(duration), "albumName": album,
            "img": cover, "hash": hash,
            "types": types, "_types": Value::Object(type_hashes), "typeUrl": {},
        });
        Some(make_song("kg", hash, title, artist,
            if album.is_empty() { None } else { Some(album) },
            if duration == 0 { None } else { Some(duration) }, cover, info))
    }).collect()
}

/// QQ tx：data.song.list[]（new_json），mid / album.mid / file.media_mid。
pub fn parse_tx(v: &Value) -> Vec<Song> {
    let Some(list) = v["data"]["song"]["list"].as_array() else { return vec![] };
    list.iter().filter_map(|item| {
        let mid = s(&item["mid"]);
        if mid.is_empty() { return None; }
        let title = strip_tags(&s(&item["name"]));
        let singers = item["singer"].as_array().map(|a| {
            a.iter().map(|x| s(&x["name"])).collect::<Vec<_>>().join("、")
        }).unwrap_or_default();
        let album = strip_tags(&s(&item["album"]["name"]));
        let album_mid = s(&item["album"]["mid"]);
        let duration = item["interval"].as_u64().unwrap_or(0);
        let cover = if album_mid.is_empty() { None } else {
            Some(format!("https://y.gtimg.cn/music/photo_new/T002R300x300M000{album_mid}.jpg"))
        };
        let file = &item["file"];
        let mut pairs: Vec<(&str, String)> = Vec::new();
        for (q, key) in [("128k", "size_128mp3"), ("320k", "size_320mp3"),
                         ("flac", "size_flac"), ("flac24bit", "size_hires")] {
            let size = file[key].as_u64().unwrap_or(0);
            if size > 0 { pairs.push((q, size_str(size))); }
        }
        let (types, _types) = types_json(&pairs);
        let info = json!({
            "name": title, "singer": singers, "source": "tx",
            "songmid": mid, "albumId": item["album"]["id"].clone(),
            "albumMid": album_mid, "strMediaMid": s(&file["media_mid"]),
            "interval": interval(duration), "albumName": album,
            "img": cover, "types": types, "_types": _types, "typeUrl": {},
        });
        Some(make_song("tx", mid, title, singers,
            if album.is_empty() { None } else { Some(album) },
            if duration == 0 { None } else { Some(duration) }, cover, info))
    }).collect()
}

/// QQ smartbox 联想（主搜索为空时的退回）：data.song.itemlist[]，只有 mid/name/singer。
pub fn parse_tx_smartbox(v: &Value) -> Vec<Song> {
    let Some(list) = v["data"]["song"]["itemlist"].as_array() else { return vec![] };
    list.iter().filter_map(|item| {
        let mid = s(&item["mid"]);
        if mid.is_empty() { return None; }
        let title = strip_tags(&s(&item["name"]));
        let artist = strip_tags(&s(&item["singer"]));
        let info = json!({
            "name": title, "singer": artist, "source": "tx",
            "songmid": mid, "albumId": "", "albumMid": "", "strMediaMid": mid,
            "interval": "", "albumName": "", "img": Value::Null,
            "types": [], "_types": {}, "typeUrl": {},
        });
        Some(make_song("tx", mid, title, artist, None, None, None, info))
    }).collect()
}

/// 网易 wy 双形态（result.songs[]，id 数字）：
/// - cloudsearch/pc（2026-12-27 实测主路径）：ar[]/al/dt(毫秒)，
///   l=128k、h=320k、sq=flac、hr=flac24bit（m 为 192k 不映射）。
/// - search/get/web 旧形态：artists[]/album/duration(毫秒)，lMusic/mMusic/hMusic。
pub fn parse_wy(v: &Value) -> Vec<Song> {
    let Some(list) = v["result"]["songs"].as_array() else { return vec![] };
    list.iter().filter_map(|item| {
        let id = item["id"].as_i64()?;
        let title = strip_tags(&s(&item["name"]));
        let artist_list = item["artists"].as_array().or_else(|| item["ar"].as_array());
        let artists = artist_list.map(|a| {
            a.iter().map(|x| s(&x["name"])).collect::<Vec<_>>().join("、")
        }).unwrap_or_default();
        let album_obj = if item["album"].is_object() { &item["album"] } else { &item["al"] };
        let album = strip_tags(&s(&album_obj["name"]));
        let duration_ms = item["duration"].as_u64()
            .or_else(|| item["dt"].as_u64()).unwrap_or(0);
        let duration = duration_ms / 1000;
        let pic = s(&album_obj["picUrl"]);
        let cover = if pic.is_empty() { None } else { Some(pic) };
        let mut pairs: Vec<(&str, String)> = Vec::new();
        for (q, keys) in [("128k", ["lMusic", "l"]), ("320k", ["mMusic", "h"]),
                          ("flac", ["hMusic", "sq"]), ("flac24bit", ["", "hr"])] {
            let size = keys.iter()
                .filter(|k| !k.is_empty())
                .map(|k| item[k]["size"].as_u64().unwrap_or(0))
                .find(|n| *n > 0).unwrap_or(0);
            if size > 0 { pairs.push((q, size_str(size))); }
        }
        if pairs.is_empty() {
            pairs.push(("128k", String::new()));
        }
        let (types, _types) = types_json(&pairs);
        let info = json!({
            "name": title, "singer": artists, "source": "wy",
            "songmid": id, "id": id,
            "albumId": album_obj["id"].clone(),
            "interval": interval(duration), "albumName": album,
            "img": cover, "types": types, "_types": _types, "typeUrl": {},
        });
        Some(make_song("wy", id.to_string(), title, artists,
            if album.is_empty() { None } else { Some(album) },
            if duration == 0 { None } else { Some(duration) }, cover, info))
    }).collect()
}

/// 咪咕 mg 双形态：
/// - app.u song/item/search（2026-12-27 实测主路径）：裸数组，songName/
///   singerList[]/album(字符串)/duration(秒数)/img1-3(相对路径)/
///   audioFormats[](isize/asize 字符串)/contentId/copyrightId/songId/lrcUrl。
/// - search_all.do（备选）：songResultData.result[]（或 resultList 嵌套），
///   name/singers[]/imgItems[]/rateFormats[]。
pub fn parse_mg(v: &Value) -> Vec<Song> {
    // resultList 是 [[item,...],...] 嵌套，先拍平
    let flattened: Vec<Value> = v["songResultData"]["resultList"].as_array()
        .map(|groups| groups.iter()
            .filter_map(|g| g.as_array())
            .flatten().cloned().collect())
        .unwrap_or_default();
    let list = v.as_array()
        .or_else(|| v["songResultData"]["result"].as_array())
        .or_else(|| v["data"]["songResultData"]["result"].as_array())
        .or_else(|| v["data"].as_array())
        .or_else(|| if flattened.is_empty() { None } else { Some(&flattened) });
    let Some(list) = list else { return vec![] };
    list.iter().filter_map(|item| {
        let copyright_id = s(&item["copyrightId"]);
        let song_id = s(&item["songId"]);
        let id = if !copyright_id.is_empty() { copyright_id.clone() } else { song_id.clone() };
        if id.is_empty() { return None; }
        let title = strip_tags(&{
            let t = s(&item["name"]);
            if t.is_empty() { s(&item["songName"]) } else { t }
        });
        let singers = item["singers"].as_array()
            .or_else(|| item["singerList"].as_array())
            .map(|a| {
                a.iter().map(|x| s(&x["name"])).collect::<Vec<_>>().join("、")
            }).filter(|x| !x.is_empty()).unwrap_or_else(|| s(&item["singer"]));
        let album = strip_tags(&{
            let a = s(&item["album"]);
            if !a.is_empty() { a }
            else if !s(&item["albumName"]).is_empty() { s(&item["albumName"]) }
            else {
                item["albums"].as_array().and_then(|arr| arr.first())
                    .map(|x| s(&x["name"])).unwrap_or_default()
            }
        });
        // duration 可能是 "03:45" 或秒数
        let duration = {
            let d = s(&item["duration"]);
            if let Some((m, sec)) = d.split_once(':') {
                m.parse::<u64>().unwrap_or(0) * 60 + sec.parse::<u64>().unwrap_or(0)
            } else {
                d.parse::<u64>().unwrap_or(0)
            }
        };
        let cover = item["imgItems"].as_array()
            .and_then(|a| a.first())
            .map(|x| s(&x["img"]))
            .filter(|x| !x.is_empty())
            .or_else(|| {
                // app.u 形态 img1/img2/img3 是相对路径，挂 d.musicapp 域名
                // （与同响应 lrcUrl 的域名一致，2026-12-27 实测）。
                ["img2", "img1", "img3"].iter()
                    .map(|k| s(&item[k]))
                    .find(|x| !x.is_empty())
                    .map(|p| if p.starts_with("http") { p }
                             else { format!("https://d.musicapp.migu.cn{p}") })
            })
            .or_else(|| {
                let c = s(&item["cover"]);
                if c.is_empty() { None } else { Some(c) }
            });
        let mut pairs: Vec<(&str, String)> = Vec::new();
        let formats = item["rateFormats"].as_array()
            .or_else(|| item["newRateFormats"].as_array())
            .or_else(|| item["audioFormats"].as_array());
        if let Some(formats) = formats {
            for f in formats {
                let q = match s(&f["formatType"]).as_str() {
                    "PQ" => Some("128k"),
                    "HQ" => Some("320k"),
                    "SQ" => Some("flac"),
                    "ZQ" | "ZQ24" => Some("flac24bit"),
                    _ => None,
                };
                if let Some(q) = q {
                    if !pairs.iter().any(|(t, _)| *t == q) {
                        // 旧形态 size 数字；app.u 形态 isize/asize 字符串
                        let size = f["size"].as_u64()
                            .or_else(|| s(&f["size"]).parse().ok())
                            .or_else(|| s(&f["isize"]).parse().ok())
                            .or_else(|| s(&f["asize"]).parse().ok())
                            .unwrap_or(0);
                        pairs.push((q, size_str(size)));
                    }
                }
            }
        }
        let (types, _types) = types_json(&pairs);
        let info = json!({
            "name": title, "singer": singers, "source": "mg",
            "songmid": id, "id": song_id, "copyrightId": copyright_id,
            "contentId": s(&item["contentId"]),
            "albumId": s(&item["albumId"]),
            "interval": interval(duration), "albumName": album,
            "img": cover,
            "lrcUrl": s(&item["lrcUrl"]), "mrcUrl": s(&item["mrcUrl"]),
            "trcUrl": s(&item["trcUrl"]),
            "types": types, "_types": _types, "typeUrl": {},
        });
        Some(make_song("mg", id, title, singers,
            if album.is_empty() { None } else { Some(album) },
            if duration == 0 { None } else { Some(duration) }, cover, info))
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // 以下 fixture 是按各平台公开接口响应形态手写的合成样本（值是编的），
    // 只验解析器字段映射，不冒充真实接口返回。真实验证见 ignored 测试。

    #[test]
    fn parse_kw_fixture() {
        let v = json!({"abslist": [{
            "MUSICRID": "MUSIC_123456", "NAME": "晴天", "ARTIST": "周杰伦",
            "ALBUM": "叶惠美", "ALBUMID": "789", "DURATION": "269",
            "web_albumpic_short": "120/s4s/1.jpg",
            "N_MINFO": "level:ff,bitrate:128,format:mp3,size:4.21Mb;level:pp,bitrate:320,format:mp3,size:10.5Mb;level:zp,bitrate:2000,format:flac,size:28.1Mb"
        }]});
        let songs = parse_kw(&v);
        assert_eq!(songs.len(), 1);
        let s = &songs[0];
        assert_eq!(s.source, "kw");
        assert_eq!(s.id, "123456");
        assert_eq!(s.duration_secs, Some(269));
        assert_eq!(s.extra["lxPlatform"], "kw");
        assert_eq!(s.extra["lxMusicInfo"]["songmid"], "123456");
        assert_eq!(s.extra["lxMusicInfo"]["interval"], "04:29");
        let types = s.extra["lxMusicInfo"]["types"].as_array().unwrap();
        assert_eq!(types.len(), 3);
        assert_eq!(types[2]["type"], "flac");
    }

    #[test]
    fn parse_kg_fixture() {
        let v = json!({"data": {"lists": [{
            "FileHash": "ABC123", "HQFileHash": "DEF456", "SQFileHash": "0000",
            "SongName": "晴<em>天</em>", "SingerName": "周杰伦", "AlbumName": "叶惠美",
            "AlbumID": "111", "Audioid": 222, "Duration": 269,
            "Image": "http://imge.kugou.com/stdmusic/{size}/x.jpg",
            "FileSize": 4300000, "HQFileSize": 10700000
        }]}});
        let songs = parse_kg(&v);
        assert_eq!(songs.len(), 1);
        let s = &songs[0];
        assert_eq!(s.title, "晴天");
        assert_eq!(s.extra["lxMusicInfo"]["hash"], "ABC123");
        assert_eq!(s.extra["lxMusicInfo"]["_types"]["320k"]["hash"], "DEF456");
        assert!(s.extra["lxMusicInfo"]["_types"].get("flac").is_none());
        assert!(s.cover_url.as_ref().unwrap().contains("/240/"));
    }

    #[test]
    fn parse_tx_fixture() {
        let v = json!({"data": {"song": {"list": [{
            "mid": "0039MnYb0qxYhV", "name": "晴天",
            "singer": [{"mid": "0025NhlN2yWrP4", "name": "周杰伦"}],
            "album": {"mid": "000MkMni19ClKG", "name": "叶惠美", "id": 14325},
            "interval": 269,
            "file": {"media_mid": "0039MnYb0qxYhV", "size_128mp3": 4300000,
                     "size_320mp3": 10700000, "size_flac": 28000000}
        }]}}});
        let songs = parse_tx(&v);
        assert_eq!(songs.len(), 1);
        let s = &songs[0];
        assert_eq!(s.extra["lxMusicInfo"]["songmid"], "0039MnYb0qxYhV");
        assert_eq!(s.extra["lxMusicInfo"]["albumMid"], "000MkMni19ClKG");
        assert_eq!(s.extra["lxMusicInfo"]["strMediaMid"], "0039MnYb0qxYhV");
        assert_eq!(s.extra["lxMusicInfo"]["types"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn parse_wy_fixture() {
        let v = json!({"result": {"songs": [{
            "id": 186016, "name": "晴天",
            "artists": [{"id": 6452, "name": "周杰伦"}],
            "album": {"id": 34209, "name": "叶惠美", "picUrl": "https://p1.music.126.net/x.jpg"},
            "duration": 269000,
            "lMusic": {"bitrate": 128000, "size": 4300000},
            "mMusic": {"bitrate": 320000, "size": 10700000},
            "hMusic": {"bitrate": 999000, "size": 28000000}
        }]}});
        let songs = parse_wy(&v);
        assert_eq!(songs.len(), 1);
        let s = &songs[0];
        assert_eq!(s.id, "186016");
        assert_eq!(s.extra["lxMusicInfo"]["songmid"], 186016);
        assert_eq!(s.duration_secs, Some(269));
    }

    #[test]
    fn parse_mg_fixture() {
        let v = json!({"songResultData": {"result": [{
            "copyrightId": "60054701931", "songId": "114790", "name": "晴天",
            "singers": [{"id": "112", "name": "周杰伦"}],
            "album": "叶惠美", "albumId": "555", "duration": "04:29",
            "imgItems": [{"img": "https://cdnmusic.migu.cn/x.jpg"}],
            "lrcUrl": "https://cdnmusic.migu.cn/x.lrc",
            "rateFormats": [
                {"formatType": "PQ", "size": 4300000},
                {"formatType": "HQ", "size": 10700000},
                {"formatType": "SQ", "size": 28000000}
            ]
        }]}});
        let songs = parse_mg(&v);
        assert_eq!(songs.len(), 1);
        let s = &songs[0];
        assert_eq!(s.extra["lxMusicInfo"]["copyrightId"], "60054701931");
        assert_eq!(s.extra["lxMusicInfo"]["lrcUrl"], "https://cdnmusic.migu.cn/x.lrc");
        assert_eq!(s.duration_secs, Some(269));
        assert_eq!(s.extra["lxMusicInfo"]["types"].as_array().unwrap().len(), 3);
    }

    // 以下三组是 2026-12-27 真实接口响应裁剪后的字段形态（值取自实测第一首），
    // 只留解析用字段；完整真实验证见 ignored 测试。

    #[test]
    fn parse_kg_mobilecdn_real_shape() {
        let v = json!({"status": 1, "data": {"total": 480, "info": [{
            "hash": "b3a52a7a958bf0aed0ebfba2e9a818b7",
            "320hash": "1b56126a8a03924f1dd066259c095cbc",
            "sqhash": "0a69169202de95aaf24a9944ccf0730d",
            "filesize": 4317292, "320filesize": 10792943, "sqfilesize": 31633244,
            "songname": "晴天", "singername": "周杰伦", "album_name": "叶惠美",
            "album_id": "966846", "audio_id": 20505418, "duration": 269,
            "trans_param": {"union_cover":
                "http://imge.kugou.com/stdmusic/{size}/20230920/20230920142503632013.jpg"}
        }]}});
        let songs = parse_kg(&v);
        assert_eq!(songs.len(), 1);
        let s = &songs[0];
        assert_eq!(s.title, "晴天");
        assert_eq!(s.duration_secs, Some(269));
        assert_eq!(s.extra["lxMusicInfo"]["songmid"], 20505418);
        assert_eq!(s.extra["lxMusicInfo"]["_types"]["flac"]["hash"],
            "0a69169202de95aaf24a9944ccf0730d");
        assert!(s.cover_url.as_ref().unwrap().contains("/240/"));
    }

    #[test]
    fn parse_wy_cloudsearch_real_shape() {
        let v = json!({"code": 200, "result": {"songCount": 278, "songs": [{
            "id": 5257138, "name": "屋顶", "dt": 329000,
            "ar": [{"id": 6452, "name": "周杰伦"}, {"id": 1204, "name": "温岚"}],
            "al": {"id": 34209, "name": "周杰伦的床边故事",
                   "picUrl": "http://p1.music.126.net/x.jpg"},
            "l": {"br": 128000, "size": 5268000},
            "m": {"br": 192000, "size": 7902000},
            "h": {"br": 320000, "size": 13170000},
            "sq": {"br": 918368, "size": 37790000}
        }]}});
        let songs = parse_wy(&v);
        assert_eq!(songs.len(), 1);
        let s = &songs[0];
        assert_eq!(s.id, "5257138");
        assert_eq!(s.artist, "周杰伦、温岚");
        assert_eq!(s.duration_secs, Some(329));
        let types = s.extra["lxMusicInfo"]["types"].as_array().unwrap();
        assert_eq!(types.len(), 3); // 128k/320k/flac，192k 的 m 不映射
        assert_eq!(types[1]["type"], "320k");
    }

    #[test]
    fn parse_mg_appu_real_shape() {
        let v = json!([{
            "songId": "1140505222", "copyrightId": "60054704965",
            "contentId": "600929000000096577",
            "songName": "圣诞星（feat. 杨瑞代）",
            "singerList": [{"id": "112", "name": "周杰伦"}],
            "album": "圣诞星", "albumId": "1140505221", "duration": 182,
            "img2": "/data/oss/resource/00/5u/7q/x.webp",
            "lrcUrl": "https://d.musicapp.migu.cn/data/oss/resource/00/2t/1l/y",
            "audioFormats": [
                {"formatType": "PQ", "isize": "2925089"},
                {"formatType": "HQ", "isize": "7312407"},
                {"formatType": "SQ", "isize": "20022015"},
                {"formatType": "ZQ24", "isize": "37564009"},
                {"formatType": "AV3A", "isize": "19008764"}
            ]
        }]);
        let songs = parse_mg(&v);
        assert_eq!(songs.len(), 1);
        let s = &songs[0];
        assert_eq!(s.id, "60054704965");
        assert_eq!(s.duration_secs, Some(182));
        assert_eq!(s.extra["lxMusicInfo"]["contentId"], "600929000000096577");
        assert_eq!(s.cover_url.as_deref(),
            Some("https://d.musicapp.migu.cn/data/oss/resource/00/5u/7q/x.webp"));
        let types = s.extra["lxMusicInfo"]["types"].as_array().unwrap();
        assert_eq!(types.len(), 4); // AV3A 不映射
    }

    #[tokio::test]
    #[ignore]
    async fn real_search_all_platforms() {
        let r = music_search("周杰伦", 5).await.unwrap();
        println!("songs={} errors={:?}", r.songs.len(), r.errors);
        for (code,label) in PLATFORMS { println!("[{code} {label}] {}", r.songs.iter().filter(|x| x.source==code).count()); }
        assert!(!r.songs.is_empty());
    }
}
