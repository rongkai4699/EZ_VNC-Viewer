use crate::{
    book::{self, Entry},
    security, thumbnails,
};
use std::path::Path;

// Application-local profiles: never replace the Windows text clipboard with
// saved VNC passwords. Cut holds identities; copy holds a snapshot.
#[derive(Default)]
pub enum Clipboard {
    #[default]
    Empty,
    Cut(Vec<String>),
    Copy(Vec<Entry>),
}
impl Clipboard {
    pub fn available(&self) -> bool {
        match self {
            Self::Empty => false,
            Self::Cut(ids) => !ids.is_empty(),
            Self::Copy(entries) => !entries.is_empty(),
        }
    }
    pub fn cut_ids(&self) -> &[String] {
        if let Self::Cut(ids) = self {
            ids
        } else {
            &[]
        }
    }
    pub fn cancel_cut(&mut self) -> bool {
        if matches!(self, Self::Cut(_)) {
            *self = Self::Empty;
            true
        } else {
            false
        }
    }
    pub fn capture(&mut self, dir: &Path, ids: &[String], cut: bool) -> Result<(), String> {
        let book = book::read(dir)?;
        let entries: Vec<_> = book
            .entries
            .into_iter()
            .filter(|e| ids.contains(&e.id))
            .collect();
        if !entries.is_empty() {
            *self = if cut {
                Self::Cut(entries.into_iter().map(|e| e.id).collect())
            } else {
                Self::Copy(entries)
            };
        }
        Ok(())
    }
    pub fn paste(&mut self, dir: &Path, group: &str) -> Result<Vec<String>, String> {
        match self {
            Self::Empty => Ok(Vec::new()),
            Self::Cut(ids) => {
                book::move_entries(dir, ids, group)?;
                let ids = std::mem::take(ids);
                *self = Self::Empty;
                Ok(ids)
            }
            Self::Copy(entries) => {
                let copies = book::update(dir, |book| {
                    if !group.is_empty() && !book.groups.iter().any(|g| g == group) {
                        return Err("目標群組已不存在，請重新選擇群組。".into());
                    }
                    let mut copies = Vec::new();
                    for source in entries.iter() {
                        let mut copy = source.clone();
                        loop {
                            copy.id = security::random_key()[..16].into();
                            if !book.entries.iter().any(|e| e.id == copy.id) {
                                break;
                            }
                        }
                        copy.group = group.into();
                        let mut suffix = 0;
                        while book.entries.iter().any(|e| {
                            e.group == group && e.name.to_lowercase() == copy.name.to_lowercase()
                        }) {
                            suffix += 1;
                            copy.name = if suffix == 1 {
                                format!("{}（複本）", source.name)
                            } else {
                                format!("{}（複本 {}）", source.name, suffix)
                            };
                        }
                        copy.validate()?;
                        book.entries.push(copy.clone());
                        copies.push((source.clone(), copy));
                    }
                    Ok(copies)
                })?;
                for (source, copy) in &copies {
                    thumbnails::copy_cached(dir, source, copy);
                }
                Ok(copies.into_iter().map(|(_, copy)| copy.id).collect())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn setup() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("vnc-clipboard-{}", security::random_key()));
        for group in ["來源", "目標"] {
            book::add_group(&dir, group).unwrap();
        }
        for id in ["a", "b", "other"] {
            book::save(
                &dir,
                Entry {
                    id: id.into(),
                    name: id.into(),
                    host: "localhost".into(),
                    port: 5900,
                    password: "????".into(),
                    group: "來源".into(),
                    proxy_host: "relay".into(),
                    proxy_port: 5901,
                    low_bandwidth: false,
                    audio_supported: Some(true),
                    server_pin: "observed".into(),
                    last_connected: 123,
                },
            )
            .unwrap();
        }
        dir
    }
    fn cleanup(dir: std::path::PathBuf) {
        assert!(dir
            .canonicalize()
            .unwrap()
            .starts_with(std::env::temp_dir().canonicalize().unwrap()));
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn copy_creates_independent_ids_in_destination_and_preserves_cache() {
        let dir = setup();
        let mut clipboard = Clipboard::default();
        let source = book::read(&dir).unwrap().entries[0].clone();
        let cache = thumbnails::path(&dir, &source);
        std::fs::create_dir_all(cache.parent().unwrap()).unwrap();
        std::fs::write(&cache, b"cached preview fixture").unwrap();
        clipboard
            .capture(&dir, &["a".into(), "b".into()], false)
            .unwrap();
        let first = clipboard.paste(&dir, "目標").unwrap();
        assert_eq!(first.len(), 2);
        let book = book::read(&dir).unwrap();
        let copy = book.entries.iter().find(|e| e.id == first[0]).unwrap();
        let mut expected = serde_json::to_value(&source).unwrap();
        expected["id"] = copy.id.clone().into();
        expected["group"] = "目標".into();
        assert_eq!(serde_json::to_value(copy).unwrap(), expected);
        assert_eq!(
            std::fs::read(thumbnails::path(&dir, copy)).unwrap(),
            b"cached preview fixture"
        );
        assert_eq!(
            book.entries.iter().find(|e| e.id == "a").unwrap().group,
            "來源"
        );
        let second = clipboard.paste(&dir, "目標").unwrap();
        assert!(clipboard.available());
        let book = book::read(&dir).unwrap();
        assert!(book
            .entries
            .iter()
            .filter(|e| second.contains(&e.id))
            .all(|e| e.name.contains("複本")));
        let third = clipboard.paste(&dir, "目標").unwrap();
        assert!(book::read(&dir)
            .unwrap()
            .entries
            .iter()
            .filter(|e| third.contains(&e.id))
            .all(|e| e.name.contains("複本 2")));
        let home = clipboard.paste(&dir, "").unwrap();
        assert!(book::read(&dir)
            .unwrap()
            .entries
            .iter()
            .filter(|e| home.contains(&e.id))
            .all(|e| e.group.is_empty()));
        let before = std::fs::read(dir.join("Data/connections.json")).unwrap();
        assert!(clipboard.paste(&dir, "removed").is_err());
        assert!(clipboard.available());
        assert_eq!(
            std::fs::read(dir.join("Data/connections.json")).unwrap(),
            before
        );
        cleanup(dir);
    }
    #[test]
    fn cut_defers_move_until_paste_and_keeps_latest_records() {
        let dir = setup();
        let mut clipboard = Clipboard::default();
        let before = std::fs::read(dir.join("Data/connections.json")).unwrap();
        clipboard
            .capture(&dir, &["a".into(), "b".into()], true)
            .unwrap();
        assert_eq!(
            std::fs::read(dir.join("Data/connections.json")).unwrap(),
            before
        );
        assert_eq!(clipboard.cut_ids().len(), 2);
        book::update(&dir, |book| {
            book.entries[0].password = "fresh".into();
            book.entries[0].last_connected = 456;
            Ok(())
        })
        .unwrap();
        book::delete_entries(&dir, &["b".into()]).unwrap();
        assert!(clipboard.paste(&dir, "removed").is_err());
        assert!(clipboard.available());
        clipboard.paste(&dir, "目標").unwrap();
        assert!(!clipboard.available());
        let saved = book::read(&dir).unwrap();
        assert_eq!(saved.entries.len(), 2);
        let a = saved.entries.iter().find(|e| e.id == "a").unwrap();
        assert_eq!(a.group, "目標");
        assert_eq!(a.password, "fresh");
        assert_eq!(a.last_connected, 456);
        clipboard.capture(&dir, &["a".into()], true).unwrap();
        assert!(clipboard.cancel_cut());
        assert_eq!(book::read(&dir).unwrap().entries[0].group, "目標");
        clipboard.capture(&dir, &["a".into()], false).unwrap();
        assert!(!clipboard.cancel_cut());
        cleanup(dir);
    }
}
