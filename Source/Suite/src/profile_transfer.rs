use crate::{
    book::{self, Entry},
    security,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs::{self, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};
pub const EXTENSION: &str = "vncx";
const FORMAT: &str = "vnc-viewer-connection";
const MAX_FILE: u64 = 1024 * 1024;
const MAX_IMPORT: usize = 10000;
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    format: String,
    version: u32,
    connection: Settings,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    name: String,
    host: String,
    port: u16,
    #[serde(default)]
    password: String,
    #[serde(default)]
    proxy_host: String,
    #[serde(default = "proxy_port")]
    proxy_port: u16,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    low_bandwidth: bool,
    #[serde(default)]
    audio_supported: Option<bool>,
    #[serde(default)]
    server_pin: String,
}
fn proxy_port() -> u16 {
    5901
}
impl From<&Entry> for Settings {
    fn from(entry: &Entry) -> Self {
        Self {
            name: entry.name.clone(),
            host: entry.host.clone(),
            port: entry.port,
            password: entry.password.clone(),
            proxy_host: entry.proxy_host.clone(),
            proxy_port: entry.proxy_port,
            low_bandwidth: entry.low_bandwidth,
            audio_supported: entry.audio_supported,
            server_pin: entry.server_pin.clone(),
        }
    }
}
impl Settings {
    fn entry(self) -> Entry {
        Entry {
            name: self.name,
            host: self.host,
            port: self.port,
            password: self.password,
            proxy_host: self.proxy_host,
            proxy_port: self.proxy_port,
            low_bandwidth: self.low_bandwidth,
            audio_supported: self.audio_supported,
            server_pin: self.server_pin,
            ..Entry::default()
        }
    }
}
fn subtree(book: &book::Book, group: &str) -> Result<HashSet<String>, String> {
    if group.is_empty() {
        return Ok(book
            .groups
            .iter()
            .cloned()
            .chain(std::iter::once(String::new()))
            .collect());
    }
    if !book.groups.iter().any(|id| id == group) {
        return Err("匯出群組已不存在，請重新選擇。".into());
    }
    let mut ids = HashSet::from([group.to_owned()]);
    loop {
        let children = book
            .group_nodes
            .iter()
            .filter(|(id, node)| !ids.contains(*id) && ids.contains(&node.parent))
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>();
        if children.is_empty() {
            break;
        }
        ids.extend(children);
    }
    Ok(ids)
}
fn basename(name: &str) -> String {
    let mut result = String::new();
    let mut length = 0;
    for ch in name.chars() {
        let ch = if ch.is_control() || "<>:\"/\\|?*".contains(ch) {
            '_'
        } else {
            ch
        };
        length += ch.len_utf16();
        if length > 120 {
            break;
        }
        result.push(ch);
    }
    let mut result = result.trim_matches([' ', '.']).to_owned();
    if result.is_empty() {
        result = "連線".into();
    }
    let first = result
        .split('.')
        .next()
        .unwrap()
        .trim_end()
        .to_ascii_uppercase();
    let numbered = first
        .strip_prefix("COM")
        .or_else(|| first.strip_prefix("LPT"))
        .is_some_and(|n| {
            matches!(
                n,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        });
    if numbered || matches!(first.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CLOCK$") {
        result.insert(0, '_');
    }
    result
}
pub fn export(dir: &Path, group: &str, destination: &Path) -> Result<usize, String> {
    if !destination.is_dir() {
        return Err("請選擇有效的匯出資料夾。".into());
    }
    let book = book::read(dir)?;
    let groups = subtree(&book, group)?;
    let entries = book
        .all_entries()
        .into_iter()
        .filter(|entry| groups.contains(&entry.group))
        .collect::<Vec<_>>();
    let mut documents = Vec::new();
    for entry in entries {
        entry
            .validate()
            .map_err(|_| format!("連線「{}」設定無效，無法匯出。", entry.name))?;
        let data = serde_json::to_vec_pretty(&Document {
            format: FORMAT.into(),
            version: 1,
            connection: Settings::from(&entry),
        })
        .map_err(|_| "無法產生連線設定檔。")?;
        if data.len() as u64 > MAX_FILE {
            return Err("連線設定過大，無法匯出。".into());
        }
        documents.push((basename(&entry.name), data));
    }
    let mut count = 0;
    for (name, data) in documents {
        let mut written = false;
        for suffix in 1..=10000 {
            let filename = if suffix == 1 {
                format!("{name}.{EXTENSION}")
            } else {
                format!("{name} ({suffix}).{EXTENSION}")
            };
            let path = destination.join(filename);
            let file = OpenOptions::new().write(true).create_new(true).open(&path);
            match file {
                Ok(mut file) => {
                    if let Err(error) = file.write_all(&data).and_then(|_| file.sync_all()) {
                        drop(file);
                        let _ = fs::remove_file(&path);
                        return Err(format!("已匯出 {count} 筆；寫入設定檔失敗：{error}"));
                    }
                    count += 1;
                    written = true;
                    break;
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(format!("已匯出 {count} 筆；建立設定檔失敗：{error}")),
            }
        }
        if !written {
            return Err(format!(
                "已匯出 {count} 筆；同名檔案過多，請選擇其他資料夾。"
            ));
        }
    }
    Ok(count)
}
pub fn import(dir: &Path, group: &str, files: &[PathBuf]) -> Result<Vec<String>, String> {
    if files.is_empty() {
        return Ok(Vec::new());
    }
    if files.len() > MAX_IMPORT {
        return Err(format!("單次最多匯入 {MAX_IMPORT} 個設定檔。"));
    }
    let mut entries = Vec::new();
    for path in files {
        let label = path.file_name().unwrap_or_default().to_string_lossy();
        if !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION))
        {
            return Err(format!("「{label}」不是 .{EXTENSION} 連線設定檔。"));
        }
        let file = fs::File::open(path).map_err(|_| format!("無法讀取「{label}」。"))?;
        let mut data = Vec::new();
        file.take(MAX_FILE + 1)
            .read_to_end(&mut data)
            .map_err(|_| format!("無法讀取「{label}」。"))?;
        if data.len() as u64 > MAX_FILE {
            return Err(format!("「{label}」設定檔過大。"));
        }
        let data = data.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&data);
        let document: Document = serde_json::from_slice(data)
            .map_err(|_| format!("「{label}」的連線設定格式不正確。"))?;
        if document.format != FORMAT || document.version != 1 {
            return Err(format!("「{label}」不是支援版本的 VNC 連線設定檔。"));
        }
        let entry = document.connection.entry();
        entry
            .validate()
            .map_err(|_| format!("「{label}」的連線參數無效。"))?;
        entries.push(entry);
    }
    book::update(dir, move |book| {
        if !group.is_empty() && !book.groups.iter().any(|id| id == group) {
            return Err("匯入群組已不存在，請重新選擇。".into());
        }
        let mut ids = Vec::new();
        for mut entry in entries {
            loop {
                entry.id = security::random_key()[..16].into();
                if !book.entries.iter().any(|old| old.id == entry.id) {
                    break;
                }
            }
            entry.group = group.into();
            let name = entry.name.clone();
            let mut suffix = 1;
            while book.entries.iter().any(|old| {
                old.group == group && old.name.to_lowercase() == entry.name.to_lowercase()
            }) {
                suffix += 1;
                entry.name = format!("{name}（匯入 {suffix}）");
            }
            ids.push(entry.id.clone());
            book.entries.push(entry);
        }
        Ok(ids)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn setup() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("vnc-transfer-{}", security::random_key()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }
    fn clean(dir: PathBuf) {
        assert_eq!(dir.parent(), Some(std::env::temp_dir().as_path()));
        fs::remove_dir_all(dir).unwrap();
    }
    fn add(dir: &Path, id: &str, name: &str, group: &str) {
        book::save(
            dir,
            Entry {
                id: id.into(),
                name: name.into(),
                host: "192.0.2.25".into(),
                port: 5905,
                password: "????".into(),
                group: group.into(),
                proxy_host: "relay.example".into(),
                proxy_port: 5901,
                low_bandwidth: true,
                audio_supported: Some(true),
                server_pin: "observed".into(),
                last_connected: 123,
            },
        )
        .unwrap();
    }
    #[test]
    fn subtree_roundtrip_preserves_settings_with_new_ids_and_destination_group() {
        let dir = setup();
        book::add_group(&dir, "來源").unwrap();
        let child = book::create_group(&dir, "來源", "子群組").unwrap();
        book::add_group(&dir, "其他").unwrap();
        book::add_group(&dir, "目標").unwrap();
        add(&dir, "a", "第一台", "來源");
        add(&dir, "b", "第二台", &child);
        add(&dir, "c", "其他台", "其他");
        add(&dir, "h", "首頁台", "");
        let out = dir.join("export");
        fs::create_dir(&out).unwrap();
        assert_eq!(export(&dir, "來源", &out).unwrap(), 2);
        let mut files = fs::read_dir(&out)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect::<Vec<_>>();
        files.sort();
        assert!(files.iter().all(|p| p.extension().unwrap() == EXTENSION));
        assert!(out.join("第一台.vncx").exists());
        let imported = import(&dir, "目標", &files).unwrap();
        assert_eq!(imported.len(), 2);
        let book = book::read(&dir).unwrap();
        assert_eq!(book.entries.len(), 6);
        for entry in book
            .entries
            .iter()
            .filter(|entry| imported.contains(&entry.id))
        {
            assert_eq!(entry.group, "目標");
            assert_eq!(entry.password, "????");
            assert_eq!(entry.proxy_host, "relay.example");
            assert_eq!(entry.port, 5905);
            assert_eq!(entry.proxy_port, 5901);
            assert!(entry.low_bandwidth);
            assert_eq!(entry.audio_supported, Some(true));
            assert_eq!(entry.server_pin, "observed");
            assert_eq!(entry.last_connected, 0);
            assert!(!["a", "b"].contains(&entry.id.as_str()));
        }
        assert_eq!(
            book.entries.iter().find(|e| e.id == "a").unwrap().group,
            "來源"
        );
        let again = import(&dir, "目標", &files).unwrap();
        assert!(book::read(&dir)
            .unwrap()
            .entries
            .iter()
            .filter(|e| again.contains(&e.id))
            .all(|e| e.name.contains("匯入 2")));
        let home = dir.join("home");
        fs::create_dir(&home).unwrap();
        assert_eq!(export(&dir, "", &home).unwrap(), 8);
        clean(dir);
    }
    #[test]
    fn filenames_are_safe_unique_and_existing_files_are_preserved() {
        let dir = setup();
        for (i, name) in [
            "../危險\\電腦:*?",
            "CON",
            "con",
            "AUX.txt",
            "...",
            "Case",
            "case",
        ]
        .iter()
        .enumerate()
        {
            add(&dir, &i.to_string(), name, "");
        }
        let out = dir.join("export");
        fs::create_dir(&out).unwrap();
        fs::write(out.join("Case.vncx"), b"existing").unwrap();
        assert_eq!(export(&dir, "", &out).unwrap(), 7);
        assert_eq!(fs::read(out.join("Case.vncx")).unwrap(), b"existing");
        let paths = fs::read_dir(&out)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect::<Vec<_>>();
        assert_eq!(paths.len(), 8);
        assert!(paths.iter().all(|p| p.parent() == Some(out.as_path())));
        assert!(out.join("_CON.vncx").exists());
        assert!(out.join("_AUX.txt.vncx").exists());
        assert!(!dir.join("危險").exists());
        clean(dir);
    }
    #[test]
    fn import_invalid_batch_is_atomic_and_foreign_group_and_runtime_fields_are_rejected() {
        let dir = setup();
        add(&dir, "a", "原連線", "");
        let out = dir.join("export");
        fs::create_dir(&out).unwrap();
        export(&dir, "", &out).unwrap();
        let valid = out.join("原連線.vncx");
        let invalid = out.join("bad.vncx");
        fs::write(&invalid, b"invalid-json").unwrap();
        assert!(import(&dir, "", &[valid.clone(), invalid.clone()]).is_err());
        assert_eq!(book::read(&dir).unwrap().entries.len(), 1);
        let mut value: serde_json::Value =
            serde_json::from_slice(&fs::read(&valid).unwrap()).unwrap();
        value["connection"]["id"] = "original-id".into();
        value["connection"]["group"] = "foreign".into();
        fs::write(&invalid, serde_json::to_vec(&value).unwrap()).unwrap();
        assert!(import(&dir, "", &[invalid]).is_err());
        assert!(import(&dir, "missing-group", &[valid.clone()]).is_err());
        let ids = import(&dir, "", &[valid]).unwrap();
        assert_eq!(
            book::read(&dir)
                .unwrap()
                .entries
                .iter()
                .find(|e| e.id == ids[0])
                .unwrap()
                .group,
            ""
        );
        clean(dir);
    }
}
