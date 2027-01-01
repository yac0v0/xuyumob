use std::path::Path;

use serde::Serialize;
use tauri::State;
use xuyu_engine::keystore::{status_of, validate_key_ref, SecretStatus};

use crate::keystore_bridge;
use crate::state::{append_log, read_log_export, sanitize_log_message, AppState};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub version: String,
    pub version_code: u32,
    pub data_format_version: String,
    pub schema_version: i64,
    pub platform: String,
    pub keystore_backend: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DbStatus {
    pub schema_version: i64,
    pub table_count: usize,
    pub business_table_count: usize,
    pub fts_enabled: bool,
    pub journal_mode: String,
    pub db_bytes: u64,
    /// M5 修复轮 P1-24：坏库自愈说明（None=正常；Some=已重建空库需从备份恢复）。
    pub recovery: Option<String>,
}

/// 应用版本与数据版本信息（关于页 / 诊断用）。
#[tauri::command]
pub fn app_info(state: State<'_, AppState>) -> Result<AppInfo, String> {
    let db = crate::state::lock_recover(&state.db);
    let schema_version = db.schema_version().map_err(|e| e.to_string())?;
    let data_format_version = db
        .get_meta("data_format_version")
        .map_err(|e| e.to_string())?
        .unwrap_or_else(|| "0".to_string());
    let backend = keystore_bridge::backend().map(|b| b.backend_name().to_string())?;
    Ok(AppInfo {
        version: env!("CARGO_PKG_VERSION").to_string(),
        version_code: env!("XUYU_VERSION_CODE").parse::<u32>().unwrap_or(0),
        data_format_version,
        schema_version,
        platform: std::env::consts::OS.to_string(),
        keystore_backend: backend,
    })
}

/// M4 审计④ P10：状态栏/导航栏图标明暗随深色。
#[tauri::command]
pub fn system_set_appearance(dark: bool) -> Result<(), String> {
    crate::system_ui_bridge::set_appearance(dark)
}

fn theme_bg_key(friend_id: Option<String>) -> Result<String, String> {
    let key = friend_id
        .map(|k| k.trim().to_string())
        .filter(|k| !k.is_empty())
        .unwrap_or_else(|| "global".to_string());
    if key.len() > 128
        || !key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err("背景图归属标识非法".to_string());
    }
    Ok(key)
}

/// M4 审计④ P10：聊天背景落文件存储（localStorage data URL 会静默失败）。
/// 写入 data_dir/chat-bg/<key>.img（临时文件+rename 原子写），返回绝对路径。
#[tauri::command]
pub fn theme_bg_save(
    state: State<'_, AppState>,
    friend_id: Option<String>,
    b64: String,
) -> Result<String, String> {
    use base64::Engine;
    let clean = b64
        .strip_prefix("data:")
        .and_then(|s| s.split_once(',').map(|(_, b)| b))
        .unwrap_or(&b64);
    if clean.len() > 12_000_000 {
        return Err("背景图过大（超过 12MB 编码上限），请换更小的图".to_string());
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(clean)
        .map_err(|e| format!("背景图编码无效: {e}"))?;
    if bytes.is_empty() {
        return Err("背景图内容为空".to_string());
    }
    // 内容魔数校验：只收 JPEG/PNG/WebP/GIF（扩展名 .img 不代表是图片）。
    let is_image = bytes.starts_with(&[0xFF, 0xD8, 0xFF])
        || bytes.starts_with(&[0x89, b'P', b'N', b'G'])
        || bytes.starts_with(b"GIF8")
        || (bytes.len() > 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP");
    if !is_image {
        return Err("背景图格式不支持（仅 JPG/PNG/WebP/GIF）".to_string());
    }
    let key = theme_bg_key(friend_id)?;
    let dir = state.data_dir.join("chat-bg");
    std::fs::create_dir_all(&dir).map_err(|e| format!("背景目录创建失败: {e}"))?;
    let path = dir.join(format!("{key}.img"));
    let tmp = dir.join(format!("{key}.img.tmp"));
    std::fs::write(&tmp, &bytes).map_err(|e| format!("背景图写入失败: {e}"))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("背景图落盘失败: {e}"))?;
    Ok(path.to_string_lossy().to_string())
}

/// 删除聊天背景文件（清空背景）。
#[tauri::command]
pub fn theme_bg_remove(
    state: State<'_, AppState>,
    friend_id: Option<String>,
) -> Result<(), String> {
    let key = theme_bg_key(friend_id)?;
    let path = state.data_dir.join("chat-bg").join(format!("{key}.img"));
    let _ = std::fs::remove_file(path);
    Ok(())
}

/// M5 修复轮 P1-29：聊天背景改 data URL 回读（asset 协议保持禁用，缩小攻击面）。
/// 仅读取 chat-bg/ 内按键名寻址的文件，不做任意路径读取。
#[tauri::command]
pub fn theme_bg_load(
    state: State<'_, AppState>,
    friend_id: Option<String>,
) -> Result<Option<String>, String> {
    use base64::Engine;
    let key = theme_bg_key(friend_id)?;
    let path = state.data_dir.join("chat-bg").join(format!("{key}.img"));
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(_) => return Ok(None),
    };
    if bytes.len() > 12_000_000 {
        return Err("背景图文件异常过大".to_string());
    }
    Ok(Some(format!(
        "data:image/jpeg;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    )))
}

/// 数据库地基自检：表数量、FTS 是否就绪、日志模式与文件大小（不返回任何业务数据）。
#[tauri::command]
pub fn db_status(state: State<'_, AppState>) -> Result<DbStatus, String> {
    let db = crate::state::lock_recover(&state.db);
    let conn = db.conn();
    let schema_version = db.schema_version().map_err(|e| e.to_string())?;
    let table_count: i64 = conn
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
            [],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    let business_table_count: i64 = conn
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'
               AND name NOT LIKE '%_fts%' AND name NOT LIKE 'schema_%'",
            [],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    let fts_enabled = conn
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name IN ('messages_fts', 'friends_fts')",
            [],
            |r| r.get::<_, i64>(0),
        )
        .map_err(|e| e.to_string())?
        == 2;
    let journal_mode: String = conn
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    let db_bytes = std::fs::metadata(&state.db_path)
        .map(|m| m.len())
        .unwrap_or(0);
    Ok(DbStatus {
        schema_version,
        table_count: table_count as usize,
        business_table_count: business_table_count as usize,
        fts_enabled,
        journal_mode,
        db_bytes,
        recovery: state.db_recovery.clone(),
    })
}

/// Keystore 存：前端提交明文 Key → Rust 交给 Keystore 后端加密保管；只回掩码状态。
#[tauri::command]
pub fn keystore_store(
    state: State<'_, AppState>,
    key_ref: String,
    secret: String,
) -> Result<SecretStatus, String> {
    validate_key_ref(&key_ref).map_err(|e| e.to_string())?;
    // 命名空间限制：只允许 provider:<id>，防任意 ref 覆盖其他用途的密钥。
    let ns_ok = key_ref
        .strip_prefix("provider:")
        .map(|id| {
            !id.is_empty()
                && id.len() <= 128
                && id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        })
        .unwrap_or(false);
    if !ns_ok {
        return Err("key_ref 命名空间非法（仅 provider:<id>）".to_string());
    }
    if secret.len() > 8192 {
        return Err("API Key 过长".to_string());
    }
    let backend = keystore_bridge::backend()?;
    backend.put(&key_ref, &secret).map_err(|e| e.to_string())?;
    let status = status_of(backend.as_ref(), &key_ref).map_err(|e| e.to_string())?;
    // 日志只记 key_ref 与掩码，不碰明文；同时走一遍脱敏兜底
    state.log(
        "INFO",
        &format!(
            "[keystore] store key_ref={} masked={} backend={}",
            status.key_ref,
            status.masked.as_deref().unwrap_or(""),
            status.backend
        ),
    );
    Ok(status)
}

/// Keystore 取：只返回是否存在与掩码，明文永不离开 Rust 层。
#[tauri::command]
pub fn keystore_get(key_ref: String) -> Result<SecretStatus, String> {
    validate_key_ref(&key_ref).map_err(|e| e.to_string())?;
    let backend = keystore_bridge::backend()?;
    status_of(backend.as_ref(), &key_ref).map_err(|e| e.to_string())
}

/// Keystore 删：删除后返回已不存在的状态。
#[tauri::command]
pub fn keystore_delete(
    state: State<'_, AppState>,
    key_ref: String,
) -> Result<SecretStatus, String> {
    validate_key_ref(&key_ref).map_err(|e| e.to_string())?;
    let backend = keystore_bridge::backend()?;
    let removed = backend.delete(&key_ref).map_err(|e| e.to_string())?;
    let status = status_of(backend.as_ref(), &key_ref).map_err(|e| e.to_string())?;
    state.log(
        "INFO",
        &format!("[keystore] delete key_ref={key_ref} removed={removed}"),
    );
    Ok(status)
}

/// Android 系统栏 / 输入法 insets（CSS px）；桌面返回全 0。
#[tauri::command]
pub fn system_insets() -> crate::system_ui_bridge::Insets {
    crate::system_ui_bridge::current_insets()
}

/// 写一条诊断日志（自动脱敏形似 Key 的长串）；不自动上传，只落本地。
#[tauri::command]
pub fn log_line(state: State<'_, AppState>, level: String, message: String) -> Result<(), String> {
    let level = match level.to_ascii_uppercase().as_str() {
        "DEBUG" => "DEBUG",
        "WARN" => "WARN",
        "ERROR" => "ERROR",
        _ => "INFO",
    };
    let message: String = message.chars().take(8192).collect();
    append_log(Path::new(&state.log_dir), level, &message).map_err(|e| e.to_string())
}

/// 读取最近 N 行本地日志（诊断导出用；写入时已脱敏，读出再打码一遍）。
#[tauri::command]
pub fn log_tail(state: State<'_, AppState>, max_lines: usize) -> Result<String, String> {
    let path = Path::new(&state.log_dir).join("app.log");
    let content = std::fs::read_to_string(&path).unwrap_or_default();
    let lines: Vec<&str> = content.lines().collect();
    let start = lines.len().saturating_sub(max_lines.min(200));
    Ok(lines[start..]
        .iter()
        .map(|l| sanitize_log_message(l))
        .collect::<Vec<_>>()
        .join("\n"))
}

/// 全量日志导出（设置页「导出日志」）：轮转+当前文件合并，逐行二次打码，
/// 超 4MiB 只留尾部。前端再拼前端环形缓冲并整体打码后分享/保存。
#[tauri::command]
pub fn log_export(state: State<'_, AppState>) -> Result<String, String> {
    Ok(read_log_export(Path::new(&state.log_dir)))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogExportSaved {
    pub file_name: String,
    pub saved_path: String,
    pub size_bytes: usize,
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogExportEntry {
    pub name: String,
    pub text: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogExportZip {
    pub file_name: String,
    pub base64: String,
    pub size_bytes: usize,
}

/// CRC-32（IEEE）手写实现：日志包用 stored（不压缩）ZIP，不引新依赖。
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in bytes {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// stored ZIP（method=0）：条目名已白名单校验，时间固定 1980-01-01 防元数据泄漏。
pub fn build_stored_zip(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    let mut central: Vec<u8> = Vec::new();
    for (name, data) in entries {
        let name_bytes = name.as_bytes();
        let crc = crc32(data);
        let offset = out.len() as u32;
        let size = data.len() as u32;
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 flag
        out.extend_from_slice(&0u16.to_le_bytes()); // stored
        out.extend_from_slice(&0u16.to_le_bytes()); // time
        out.extend_from_slice(&0x21u16.to_le_bytes()); // date 1980-01-01
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);

        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes()); // version made by
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0x0800u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0x21u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes()); // extra
        central.extend_from_slice(&0u16.to_le_bytes()); // comment
        central.extend_from_slice(&0u16.to_le_bytes()); // disk
        central.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
        central.extend_from_slice(&0u32.to_le_bytes()); // external attrs
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name_bytes);
    }
    let central_offset = out.len() as u32;
    let central_size = central.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&central_size.to_le_bytes());
    out.extend_from_slice(&central_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // comment len
    out
}

fn valid_entry_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.contains("..")
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

/// 前端条目净化：名白名单、逐行再打码、总上限，打包 ZIP。
fn prepare_log_zip(entries: Vec<LogExportEntry>) -> Result<Vec<u8>, String> {
    const MAX_BYTES: usize = 8 * 1024 * 1024;
    if entries.is_empty() || entries.len() > 12 {
        return Err("日志导出条目异常，已取消".to_string());
    }
    let mut total = 0usize;
    let mut prepared: Vec<(String, Vec<u8>)> = Vec::new();
    for entry in entries {
        if !valid_entry_name(&entry.name) {
            return Err("日志导出条目名异常，已取消".to_string());
        }
        total += entry.text.len();
        if total > MAX_BYTES {
            return Err("日志导出文本过大，已取消".to_string());
        }
        let clean = entry
            .text
            .lines()
            .map(sanitize_log_message)
            .collect::<Vec<_>>()
            .join("\n");
        prepared.push((entry.name, clean.into_bytes()));
    }
    Ok(build_stored_zip(&prepared))
}

fn log_zip_file_name() -> String {
    format!("xuyu-logs-{}.zip", xuyu_engine::time::now_ms())
}

/// 分享用：回 ZIP base64，前端拼 File 走系统分享。
#[tauri::command]
pub fn log_export_zip(
    _state: State<'_, AppState>,
    entries: Vec<LogExportEntry>,
) -> Result<LogExportZip, String> {
    use base64::Engine as _;
    let bytes = prepare_log_zip(entries)?;
    Ok(LogExportZip {
        file_name: log_zip_file_name(),
        size_bytes: bytes.len(),
        base64: base64::engine::general_purpose::STANDARD.encode(bytes),
    })
}

/// 可看目录候选（实机反馈：应用私有目录文件管理器看不了）：
/// Android 先公共 Download/Xuyu，再应用外部目录 Android/data/<包名>/files/Xuyu
/// （文件管理器/USB 可见），最后才回退私有 exports/ 并如实回路径。
fn log_export_dirs(state: &AppState) -> Vec<std::path::PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(custom) = std::env::var("XUYU_LOG_EXPORT_DIR") {
        if !custom.trim().is_empty() {
            dirs.push(std::path::PathBuf::from(custom));
        }
    }
    #[cfg(target_os = "android")]
    {
        dirs.push(std::path::PathBuf::from(
            "/storage/emulated/0/Download/Xuyu",
        ));
        dirs.push(std::path::PathBuf::from(
            "/storage/emulated/0/Android/data/app.xuyu.mobile/files/Xuyu",
        ));
    }
    #[cfg(not(target_os = "android"))]
    if let Some(home) = std::env::var_os("HOME") {
        dirs.push(
            std::path::PathBuf::from(home)
                .join("Downloads")
                .join("Xuyu"),
        );
    }
    dirs.push(state.data_dir.join("exports"));
    dirs
}

/// 日志导出保存为 ZIP 到可看目录：逐个候选目录尝试原子落盘
/// （tmp create_new + sync + rename），符号链接目录拒绝；全失败才报错。
#[tauri::command]
pub fn log_export_save(
    state: State<'_, AppState>,
    entries: Vec<LogExportEntry>,
) -> Result<LogExportSaved, String> {
    let bytes = prepare_log_zip(entries)?;
    let file_name = log_zip_file_name();
    let mut last_err = String::new();
    for dir in log_export_dirs(&state) {
        if std::fs::symlink_metadata(&dir)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false)
        {
            last_err = "导出目录是符号链接，已拒绝".to_string();
            continue;
        }
        if let Err(e) = std::fs::create_dir_all(&dir) {
            last_err = e.to_string();
            continue;
        }
        let path = dir.join(&file_name);
        let tmp = dir.join(format!(".{file_name}.tmp"));
        let _ = std::fs::remove_file(&tmp);
        let write_result = (|| -> Result<(), String> {
            use std::io::Write as _;
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&tmp)
                .map_err(|e| e.to_string())?;
            f.write_all(&bytes).map_err(|e| e.to_string())?;
            f.sync_all().map_err(|e| e.to_string())
        })();
        if let Err(e) = write_result {
            let _ = std::fs::remove_file(&tmp);
            last_err = e;
            continue;
        }
        match std::fs::rename(&tmp, &path) {
            Ok(()) => {
                return Ok(LogExportSaved {
                    file_name,
                    saved_path: path.to_string_lossy().to_string(),
                    size_bytes: bytes.len(),
                });
            }
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                last_err = e.to_string();
            }
        }
    }
    Err(format!("日志 ZIP 保存失败：{last_err}"))
}

#[cfg(test)]
mod log_zip_tests {
    use super::*;

    #[test]
    fn stored_zip_has_local_and_central_headers() {
        let zip = build_stored_zip(&[
            ("README.txt".to_string(), b"hello".to_vec()),
            ("diagnostics.json".to_string(), b"{}".to_vec()),
        ]);
        assert_eq!(&zip[0..4], &0x0403_4b50u32.to_le_bytes());
        assert!(zip.windows(4).any(|w| w == 0x0201_4b50u32.to_le_bytes()));
        assert!(zip.windows(4).any(|w| w == 0x0605_4b50u32.to_le_bytes()));
        assert!(zip.windows(5).any(|w| w == b"hello"));
        // CRC32 已知向量："123456789" -> 0xCBF43926
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn entry_name_whitelist() {
        assert!(valid_entry_name("frontend.log"));
        assert!(!valid_entry_name("../evil.log"));
        assert!(!valid_entry_name("a/b.log"));
        assert!(!valid_entry_name(""));
    }
}

/// 音核五平台聚合搜索（只查元数据，不取播放地址）。
#[tauri::command]
pub async fn music_search(query: String) -> Result<xuyu_engine::music_search::MusicSearchResult, String> {
    xuyu_engine::music_search::music_search(&query, 10).await
}

/// 拉取用户音源链接文本（导入 MusicFree 插件/洛雪脚本/订阅）。
#[tauri::command]
pub async fn music_fetch_source(url: String) -> Result<String, String> {
    xuyu_engine::music_search::fetch_source_text(&url).await
}

/// 音源取链：执行用户导入的 MusicFree 插件/洛雪脚本解析播放地址。
#[tauri::command]
pub async fn music_resolve_url(
    sources: Vec<xuyu_engine::music_resolve::ResolveSource>,
    song: xuyu_engine::music_resolve::ResolveSong,
) -> Result<String, String> {
    xuyu_engine::music_resolve::music_resolve_url(sources, song).await
}
