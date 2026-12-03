use serde_json::{json, Value};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
};

fn read(dir: &Path) -> Result<Value, String> {
    let file = match fs::File::open(dir.join("Data/viewer-settings.json")) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(json!({})),
        Err(error) => return Err(format!("無法讀取顯示設定：{error}")),
    };
    let mut data = Vec::new();
    file.take(65537)
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    if data.len() > 65536 {
        return Err("顯示設定檔過大。".into());
    }
    let value: Value = serde_json::from_slice(&data).map_err(|_| "顯示設定檔格式錯誤。")?;
    if !value.is_object() {
        return Err("顯示設定檔格式錯誤。".into());
    }
    Ok(value)
}
pub fn show_all(dir: &Path) -> Result<bool, String> {
    match read(dir)?.get("ShowAllDescendants") {
        None => Ok(true),
        Some(value) => value
            .as_bool()
            .ok_or_else(|| "顯示所有設定必須是開啟或關閉。".into()),
    }
}
pub fn save_show_all(dir: &Path, enabled: bool) -> Result<(), String> {
    let mut value = read(dir)?;
    value["ShowAllDescendants"] = enabled.into();
    let data = dir.join("Data");
    fs::create_dir_all(&data).map_err(|e| e.to_string())?;
    let temp = data.join(format!(
        "viewer-settings-{}.tmp",
        crate::security::random_key()
    ));
    let result = (|| {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .map_err(|e| e.to_string())?;
        file.write_all(&serde_json::to_vec_pretty(&value).unwrap())
            .and_then(|_| file.sync_all())
            .map_err(|e| e.to_string())?;
        drop(file);
        fs::rename(&temp, data.join("viewer-settings.json")).map_err(|e| e.to_string())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_other_settings_and_never_overwrites_invalid_settings() {
        let dir =
            std::env::temp_dir().join(format!("vnc-view-prefs-{}", crate::security::random_key()));
        fs::create_dir_all(dir.join("Data")).unwrap();
        let path = dir.join("Data/viewer-settings.json");
        fs::write(&path, br#"{"FutureOption":{"value":42}}"#).unwrap();
        save_show_all(&dir, false).unwrap();
        assert!(!show_all(&dir).unwrap());
        assert_eq!(read(&dir).unwrap()["FutureOption"]["value"], 42);
        fs::write(&path, b"broken-json").unwrap();
        assert!(show_all(&dir).is_err());
        assert!(save_show_all(&dir, true).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"broken-json");
        assert_eq!(fs::read_dir(dir.join("Data")).unwrap().count(), 1);
        assert!(dir
            .canonicalize()
            .unwrap()
            .starts_with(std::env::temp_dir().canonicalize().unwrap()));
        fs::remove_dir_all(dir).unwrap();
    }
}
