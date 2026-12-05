use crate::language::t;
use crate::{app::*, security};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    os::windows::io::AsRawHandle,
    path::{Path, PathBuf},
};
use windows_sys::Win32::{Storage::FileSystem::*, System::IO::OVERLAPPED};
#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub password: String,
    pub group: String,
    pub proxy_host: String,
    pub proxy_port: u16,
    pub low_bandwidth: bool,
    pub audio_supported: Option<bool>,
    #[serde(alias = "audio_pin")]
    // Last observed fingerprint, retained for profile compatibility/information.
    // Certificate changes never reject a connection under the trust-all policy.
    pub server_pin: String,
    pub last_connected: u64,
}
impl Entry {
    pub fn validate(&self) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err("Name is required".into());
        }
        security::validate_host(&self.host)?;
        if self.port == 0 {
            return Err("VNC port is required".into());
        }
        if !self.password.is_empty() {
            if self.password.len() > 255
                || !self
                    .password
                    .bytes()
                    .all(|b| b.is_ascii_graphic() || b == b' ')
            {
                return Err(
                    "VNC Viewer password must be at most 255 printable ASCII characters".into(),
                );
            }
        }
        if !self.proxy_host.is_empty() {
            security::validate_host(&self.proxy_host)?;
            if self.proxy_port == 0 {
                return Err("Proxy port is required".into());
            }
        }
        Ok(())
    }
}
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Book {
    pub entries: Vec<Entry>,
    pub groups: Vec<String>,
    #[serde(default)]
    pub group_nodes: std::collections::BTreeMap<String, GroupNode>,
}
#[derive(Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(default)]
pub struct GroupNode {
    pub name: String,
    pub parent: String,
}
#[derive(Clone, PartialEq, Eq)]
pub struct GroupChoice {
    pub id: String,
    pub name: String,
    pub parent: String,
    pub label: String,
}
pub const HOME: &str = "首頁";
impl Book {
    fn normalize(&mut self) {
        let mut groups: Vec<String> = Vec::new();
        for value in &self.groups {
            let name = value.trim();
            if validate_group(name).is_ok()
                && !groups
                    .iter()
                    .any(|g| g.to_lowercase() == name.to_lowercase())
            {
                groups.push(name.to_owned());
            }
        }
        groups.sort_by_key(|a| a.to_lowercase());
        self.groups = groups;
        let mut nodes = std::collections::BTreeMap::new();
        for id in &self.groups {
            let mut node = self
                .group_nodes
                .get(id)
                .cloned()
                .unwrap_or_else(|| GroupNode {
                    name: id.clone(),
                    parent: String::new(),
                });
            node.name = node.name.trim().into();
            if validate_group(&node.name).is_err() {
                node.name = id.clone();
            }
            node.parent = self
                .groups
                .iter()
                .find(|g| g.eq_ignore_ascii_case(node.parent.trim()))
                .cloned()
                .unwrap_or_default();
            nodes.insert(id.clone(), node);
        }
        // Preserve groups and memberships when recovering a malformed parent or
        // cycle. Promoting a node to Home breaks the cycle without losing data.
        for id in &self.groups {
            let mut seen = std::collections::HashSet::new();
            let mut cursor = id.as_str();
            while !cursor.is_empty() {
                if !seen.insert(cursor.to_owned()) {
                    nodes.get_mut(id).unwrap().parent.clear();
                    break;
                }
                cursor = &nodes[cursor].parent;
            }
        }
        self.group_nodes = nodes;
        for entry in &mut self.entries {
            entry.group = self
                .groups
                .iter()
                .find(|g| g.to_lowercase() == entry.group.trim().to_lowercase())
                .cloned()
                .unwrap_or_default();
        }
    }
    pub fn visible(&self, group: &str, search: &str) -> Vec<Entry> {
        let group = if self.groups.iter().any(|g| g == group) {
            group
        } else {
            ""
        };
        let filter = search.to_lowercase();
        let mut entries: Vec<_> = self
            .entries
            .iter()
            .filter(|e| {
                e.group == group
                    && format!("{} {} {}", e.name, e.host, e.group)
                        .to_lowercase()
                        .contains(&filter)
            })
            .cloned()
            .collect();
        entries.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.id.cmp(&b.id))
        });
        entries
    }
    pub fn all_entries(&self) -> Vec<Entry> {
        let mut entries = self.entries.clone();
        entries.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.id.cmp(&b.id))
        });
        entries
    }
    pub fn subtree_entries(&self, group: &str) -> Vec<Entry> {
        let mut entries = self.all_entries();
        self.retain_subtree(group, &mut entries);
        entries
    }
    pub fn retain_subtree(&self, group: &str, entries: &mut Vec<Entry>) {
        if group.is_empty() || !self.groups.iter().any(|id| id == group) {
            return;
        }
        let mut included = std::collections::HashSet::from([group.to_owned()]);
        // Choices are in parent-before-child order; IDs are unrelated to labels.
        for choice in self.group_choices() {
            if included.contains(&choice.parent) {
                included.insert(choice.id);
            }
        }
        entries.retain(|entry| included.contains(&entry.group));
    }
    pub fn group_choices(&self) -> Vec<GroupChoice> {
        let mut children: std::collections::BTreeMap<String, Vec<GroupChoice>> = Default::default();
        for id in &self.groups {
            let node = self
                .group_nodes
                .get(id)
                .cloned()
                .unwrap_or_else(|| GroupNode {
                    name: id.clone(),
                    parent: String::new(),
                });
            children
                .entry(node.parent.clone())
                .or_default()
                .push(GroupChoice {
                    id: id.clone(),
                    name: node.name,
                    parent: node.parent,
                    label: String::new(),
                });
        }
        for list in children.values_mut() {
            list.sort_by_key(|g| (g.name.to_lowercase(), g.id.clone()));
        }
        let mut stack: Vec<_> = children
            .remove("")
            .unwrap_or_default()
            .into_iter()
            .rev()
            .collect();
        let mut result = Vec::new();
        while let Some(mut choice) = stack.pop() {
            if choice.label.is_empty() {
                choice.label = choice.name.clone();
            }
            if let Some(list) = children.remove(&choice.id) {
                for mut child in list.into_iter().rev() {
                    child.label = format!("{} / {}", choice.label, child.name);
                    stack.push(child);
                }
            }
            result.push(choice);
        }
        result
    }
    pub fn group_label(&self, id: &str) -> String {
        self.group_choices()
            .into_iter()
            .find(|g| g.id == id)
            .map(|g| g.label)
            .unwrap_or_else(|| HOME.into())
    }
}
pub fn validate_group(name: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(t("請輸入群組名稱。", "Enter a group name.").into());
    }
    if name == HOME {
        return Err(t(
            "「首頁」為固定根節點，請使用其他群組名稱。",
            "Home is reserved. Choose another group name.",
        )
        .into());
    }
    if name.chars().count() > 80 || name.chars().any(char::is_control) {
        return Err(t(
            "群組名稱須在 80 個字元以內，且不能包含控制字元。",
            "Group names must be 80 characters or fewer and cannot contain control characters.",
        )
        .into());
    }
    Ok(())
}
pub fn add_group(dir: &Path, name: &str) -> Result<(), String> {
    create_group(dir, "", name).map(|_| ())
}
pub fn create_group(dir: &Path, parent: &str, name: &str) -> Result<String, String> {
    validate_group(name)?;
    let name = name.trim();
    update(dir, |book| {
        if !parent.is_empty() && !book.groups.iter().any(|id| id == parent) {
            return Err(t(
                "上層群組已不存在，請重新選擇。",
                "The parent group no longer exists. Select another group.",
            )
            .into());
        }
        if book
            .group_nodes
            .values()
            .any(|g| g.parent == parent && g.name.to_lowercase() == name.to_lowercase())
        {
            return Err(t("此群組名稱已存在。", "That group name already exists.").into());
        }
        let id = if parent.is_empty()
            && !book
                .groups
                .iter()
                .any(|g| g.to_lowercase() == name.to_lowercase())
        {
            name.to_owned()
        } else {
            format!("group-{}", &security::random_key()[..24])
        };
        book.groups.push(id.clone());
        book.group_nodes.insert(
            id.clone(),
            GroupNode {
                name: name.into(),
                parent: parent.into(),
            },
        );
        Ok(id)
    })
}
pub fn rename_group(dir: &Path, old: &str, name: &str) -> Result<(), String> {
    rename_group_id(dir, old, name).map(|_| ())
}
pub fn rename_group_id(dir: &Path, old: &str, name: &str) -> Result<String, String> {
    if old.is_empty() || old == HOME {
        return Err(t("首頁不能編輯或刪除。", "Home cannot be edited or deleted.").into());
    }
    validate_group(name)?;
    let name = name.trim();
    update(dir, |book| {
        let index = book
            .groups
            .iter()
            .position(|g| g == old)
            .ok_or(t("此群組已不存在。", "That group no longer exists."))?;
        let node = book
            .group_nodes
            .get(old)
            .cloned()
            .ok_or(t("此群組已不存在。", "That group no longer exists."))?;
        if book.group_nodes.iter().any(|(id, g)| {
            id != old && g.parent == node.parent && g.name.to_lowercase() == name.to_lowercase()
        }) {
            return Err(t("此群組名稱已存在。", "That group name already exists.").into());
        }
        let id = if node.parent.is_empty()
            && old == node.name
            && !book
                .groups
                .iter()
                .any(|g| g != old && g.to_lowercase() == name.to_lowercase())
        {
            name.to_owned()
        } else {
            old.to_owned()
        };
        book.groups[index] = id.clone();
        book.group_nodes.remove(old);
        for child in book.group_nodes.values_mut() {
            if child.parent == old {
                child.parent = id.clone();
            }
        }
        book.group_nodes.insert(
            id.clone(),
            GroupNode {
                name: name.into(),
                parent: node.parent,
            },
        );
        for entry in &mut book.entries {
            if entry.group == old {
                entry.group = id.clone();
            }
        }
        Ok(id)
    })
}
pub fn delete_group(dir: &Path, name: &str) -> Result<(), String> {
    if name.is_empty() || name == HOME {
        return Err(t("首頁不能編輯或刪除。", "Home cannot be edited or deleted.").into());
    }
    update(dir, |book| {
        let mut removed: std::collections::HashSet<String> =
            [name.to_owned()].into_iter().collect();
        loop {
            let next: Vec<_> = book
                .group_nodes
                .iter()
                .filter(|(id, g)| !removed.contains(*id) && removed.contains(&g.parent))
                .map(|(id, _)| id.clone())
                .collect();
            if next.is_empty() {
                break;
            }
            removed.extend(next);
        }
        book.groups.retain(|g| !removed.contains(g));
        book.group_nodes.retain(|id, _| !removed.contains(id));
        for entry in &mut book.entries {
            if removed.contains(&entry.group) {
                entry.group.clear();
            }
        }
        Ok(())
    })
}
pub fn move_entries(dir: &Path, ids: &[String], group: &str) -> Result<usize, String> {
    let ids: std::collections::HashSet<_> = ids.iter().map(String::as_str).collect();
    update(dir, |book| {
        if !group.is_empty() && !book.groups.iter().any(|g| g == group) {
            return Err(t(
                "目標群組已不存在，請重新選擇群組。",
                "The target group no longer exists. Select another group.",
            )
            .into());
        }
        let mut changed = 0;
        // Read the latest records under the address-book lock. Never replace
        // credentials or session metadata with a stale gallery snapshot.
        for entry in &mut book.entries {
            if ids.contains(entry.id.as_str()) && entry.group != group {
                entry.group = group.into();
                changed += 1;
            }
        }
        Ok(changed)
    })
}
fn path(dir: &Path) -> PathBuf {
    dir.join("Data/connections.json")
}
pub fn read(dir: &Path) -> Result<Book, String> {
    let path = path(dir);
    if !path.exists() {
        return Ok(Book::default());
    }
    let mut book: Book = serde_json::from_slice(&fs::read(path).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    book.normalize();
    Ok(book)
}
struct Guard {
    file: fs::File,
    overlap: OVERLAPPED,
}
pub fn inspect_available<T>(
    dir: &Path,
    inspect: impl FnOnce(&Book) -> Result<T, String>,
) -> Result<Option<T>, String> {
    fs::create_dir_all(dir.join("Data")).map_err(|e| e.to_string())?;
    let file = fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(dir.join("Data/connections.lock"))
        .map_err(|e| e.to_string())?;
    let mut overlap = unsafe { std::mem::zeroed() };
    // Previews share a read lease; they never wait behind an address-book edit.
    if unsafe {
        LockFileEx(
            file.as_raw_handle() as _,
            LOCKFILE_FAIL_IMMEDIATELY,
            0,
            1,
            0,
            &mut overlap,
        )
    } == 0
    {
        if unsafe { windows_sys::Win32::Foundation::GetLastError() } == 33 {
            return Ok(None);
        }
        return Err(win_error("Read address book for preview"));
    }
    let _guard = Guard { file, overlap };
    inspect(&read(dir)?).map(Some)
}
impl Drop for Guard {
    fn drop(&mut self) {
        unsafe {
            UnlockFileEx(self.file.as_raw_handle() as _, 0, 1, 0, &mut self.overlap);
        }
    }
}
pub fn update<T>(
    dir: &Path,
    modify: impl FnOnce(&mut Book) -> Result<T, String>,
) -> Result<T, String> {
    fs::create_dir_all(dir.join("Data")).map_err(|e| e.to_string())?;
    let file = fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(dir.join("Data/connections.lock"))
        .map_err(|e| e.to_string())?;
    let mut overlap = unsafe { std::mem::zeroed() };
    if unsafe {
        LockFileEx(
            file.as_raw_handle() as _,
            LOCKFILE_EXCLUSIVE_LOCK,
            0,
            1,
            0,
            &mut overlap,
        )
    } == 0
    {
        return Err(win_error("Lock address book"));
    }
    let _guard = Guard { file, overlap };
    let original = fs::read(path(dir)).ok().filter(|bytes| {
        serde_json::from_slice::<serde_json::Value>(bytes)
            .is_ok_and(|v| v.get("group_nodes").is_none())
    });
    let mut book = read(dir)?;
    let result = modify(&mut book)?;
    book.normalize();
    if let Some(bytes) = original {
        use std::io::Write;
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(dir.join("Data/connections.before-subgroups.json"))
        {
            Ok(mut backup) => backup.write_all(&bytes).map_err(|e| e.to_string())?,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.to_string()),
        }
    }
    let temp = dir.join(format!("Data/book-{}.tmp", std::process::id()));
    fs::write(&temp, serde_json::to_vec_pretty(&book).unwrap()).map_err(|e| e.to_string())?;
    fs::rename(temp, path(dir)).map_err(|e| e.to_string())?;
    Ok(result)
}
pub fn save(dir: &Path, entry: Entry) -> Result<(), String> {
    entry.validate()?;
    update(dir, |book| {
        if let Some(old) = book.entries.iter_mut().find(|e| e.id == entry.id) {
            *old = entry;
        } else {
            book.entries.push(entry)
        }
        Ok(())
    })
}
pub fn delete(dir: &Path, id: &str) -> Result<(), String> {
    update(dir, |book| {
        book.entries.retain(|e| e.id != id);
        Ok(())
    })
}
pub fn delete_entries(dir: &Path, ids: &[String]) -> Result<Vec<Entry>, String> {
    let ids: std::collections::HashSet<_> = ids.iter().map(String::as_str).collect();
    update(dir, |book| {
        let removed = book
            .entries
            .iter()
            .filter(|e| ids.contains(e.id.as_str()))
            .cloned()
            .collect();
        book.entries.retain(|e| !ids.contains(e.id.as_str()));
        Ok(removed)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nested_groups_rename_delete_and_home_membership_preserve_profiles() {
        let dir = std::env::temp_dir().join(format!("vnc-nested-{}", security::random_key()));
        add_group(&dir, "總部").unwrap();
        add_group(&dir, "分部").unwrap();
        let child = create_group(&dir, "總部", "機房").unwrap();
        let other = create_group(&dir, "分部", "機房").unwrap();
        let deep = create_group(&dir, &child, "測試").unwrap();
        assert!(create_group(&dir, "總部", "機房").is_err());
        assert!(create_group(&dir, "不存在", "機房").is_err());
        for (id, group) in [
            ("home", ""),
            ("child", child.as_str()),
            ("deep", deep.as_str()),
            ("other", other.as_str()),
        ] {
            save(
                &dir,
                Entry {
                    id: id.into(),
                    name: id.into(),
                    host: "localhost".into(),
                    port: 5900,
                    password: "????".into(),
                    group: group.into(),
                    ..Entry::default()
                },
            )
            .unwrap();
        }
        let b = read(&dir).unwrap();
        assert_eq!(
            b.visible("", "")
                .iter()
                .map(|e| e.id.as_str())
                .collect::<Vec<_>>(),
            ["home"]
        );
        assert_eq!(b.visible(&child, "").len(), 1);
        assert_eq!(b.group_label(&deep), "總部 / 機房 / 測試");
        rename_group(&dir, "總部", "新總部").unwrap();
        assert_eq!(
            read(&dir).unwrap().group_label(&deep),
            "新總部 / 機房 / 測試"
        );
        assert_eq!(rename_group_id(&dir, &child, "主機室").unwrap(), child);
        let before = read(&dir).unwrap();
        move_entries(&dir, &["home".into()], &deep).unwrap();
        assert!(read(&dir).unwrap().visible("", "").is_empty());
        delete_group(&dir, "新總部").unwrap();
        let after = read(&dir).unwrap();
        assert_eq!(after.visible("", "").len(), 3);
        assert!(after.groups.contains(&other));
        assert!(!after.groups.contains(&deep));
        for entry in &after.entries {
            assert_eq!(entry.password, "????");
        }
        let stale = before
            .entries
            .iter()
            .find(|e| e.id == "deep")
            .unwrap()
            .clone();
        save(&dir, stale).unwrap();
        assert!(read(&dir)
            .unwrap()
            .entries
            .iter()
            .find(|e| e.id == "deep")
            .unwrap()
            .group
            .is_empty());
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn legacy_names_remain_literal_and_bad_parent_cycles_recover_without_loss() {
        let dir =
            std::env::temp_dir().join(format!("vnc-group-migrate-{}", security::random_key()));
        fs::create_dir_all(dir.join("Data")).unwrap();
        let old =
            serde_json::to_vec(&serde_json::json!({"groups":["IT/Dev","A","B"],"entries":[]}))
                .unwrap();
        fs::write(path(&dir), &old).unwrap();
        let b = read(&dir).unwrap();
        assert_eq!(b.group_label("IT/Dev"), "IT/Dev");
        assert!(b.group_nodes["IT/Dev"].parent.is_empty());
        update(&dir, |b| {
            b.group_nodes.get_mut("A").unwrap().parent = "B".into();
            b.group_nodes.get_mut("B").unwrap().parent = "A".into();
            Ok(())
        })
        .unwrap();
        assert_eq!(read(&dir).unwrap().group_choices().len(), 3);
        assert_eq!(
            fs::read(dir.join("Data/connections.before-subgroups.json")).unwrap(),
            old
        );
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn bulk_delete_only_removes_requested_existing_ids() {
        let dir = std::env::temp_dir().join(format!("vnc-delete-{}", security::random_key()));
        add_group(&dir, "保留群組").unwrap();
        for id in ["a", "b", "other"] {
            save(
                &dir,
                Entry {
                    id: id.into(),
                    name: id.into(),
                    host: "localhost".into(),
                    port: 5900,
                    password: "????".into(),
                    group: "保留群組".into(),
                    ..Entry::default()
                },
            )
            .unwrap();
        }
        let ids = vec!["a".into(), "b".into(), "a".into(), "missing".into()];
        let removed = delete_entries(&dir, &ids).unwrap();
        assert_eq!(removed.len(), 2);
        assert!(removed.iter().all(|e| e.password == "????"));
        let book = read(&dir).unwrap();
        assert_eq!(book.groups, vec!["保留群組"]);
        assert_eq!(book.entries.len(), 1);
        assert_eq!(book.entries[0].id, "other");
        assert!(delete_entries(&dir, &ids).unwrap().is_empty());
        assert!(dir
            .canonicalize()
            .unwrap()
            .starts_with(std::env::temp_dir().canonicalize().unwrap()));
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn bulk_group_move_is_atomic_and_preserves_current_records() {
        let dir = std::env::temp_dir().join(format!("vnc-move-{}", security::random_key()));
        for group in ["來源", "目標"] {
            add_group(&dir, group).unwrap();
        }
        for id in ["one", "two", "other", "deleted"] {
            save(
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
        let ids = vec!["one".into(), "two".into(), "one".into(), "deleted".into()];
        delete(&dir, "deleted").unwrap();
        update(&dir, |book| {
            book.entries[0].last_connected = 456;
            book.entries[0].password = "newpass".into();
            Ok(())
        })
        .unwrap();
        let before = read(&dir).unwrap();
        assert_eq!(move_entries(&dir, &ids, "目標").unwrap(), 2);
        let after = read(&dir).unwrap();
        assert_eq!(after.groups, before.groups);
        for (old, new) in before.entries.iter().zip(&after.entries) {
            let mut expected = serde_json::to_value(old).unwrap();
            if ids.contains(&old.id) {
                expected["group"] = "目標".into();
            }
            assert_eq!(serde_json::to_value(new).unwrap(), expected);
        }
        assert_eq!(move_entries(&dir, &ids, "目標").unwrap(), 0);
        let bytes = fs::read(path(&dir)).unwrap();
        assert!(move_entries(&dir, &ids, "removed").is_err());
        assert_eq!(
            fs::read(path(&dir)).unwrap(),
            bytes,
            "Rejected drops must not partially save"
        );
        assert_eq!(move_entries(&dir, &ids, "").unwrap(), 2);
        assert_eq!(
            read(&dir)
                .unwrap()
                .entries
                .iter()
                .filter(|e| e.group.is_empty())
                .count(),
            2
        );
        delete_group(&dir, "目標").unwrap();
        assert!(move_entries(&dir, &ids, "目標").is_err());
        assert_eq!(read(&dir).unwrap().entries.len(), 3);
        assert!(dir
            .canonicalize()
            .unwrap()
            .starts_with(std::env::temp_dir().canonicalize().unwrap()));
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn legacy_missing_and_removed_groups_fall_back_to_home() {
        let dir = std::env::temp_dir().join(format!("vnc-group-{}", security::random_key()));
        fs::create_dir_all(dir.join("Data")).unwrap();
        fs::write(path(&dir), br#"{"entries":[{"id":"old","name":"Old PC","host":"localhost","port":5900,"password":"????","group":"missing"}]}"#).unwrap();
        let book = read(&dir).unwrap();
        assert!(book.groups.is_empty());
        assert!(book.entries[0].group.is_empty());
        assert_eq!(book.entries[0].password, "????");
        assert_eq!(book.visible("missing", "").len(), 1);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn groups_persist_empty_and_rename_delete_preserve_credentials_and_profiles() {
        let dir = std::env::temp_dir().join(format!("vnc-group-{}", security::random_key()));
        add_group(&dir, "研發").unwrap();
        add_group(&dir, "空群組").unwrap();
        save(
            &dir,
            Entry {
                id: "one".into(),
                name: "PC".into(),
                host: "localhost".into(),
                port: 5900,
                password: "????".into(),
                group: "研發".into(),
                server_pin: "observed".into(),
                last_connected: 123,
                ..Entry::default()
            },
        )
        .unwrap();
        rename_group(&dir, "研發", "開發部").unwrap();
        let book = read(&dir).unwrap();
        assert!(book.groups.iter().any(|g| g == "空群組"));
        assert_eq!(book.entries[0].group, "開發部");
        assert_eq!(book.visible("開發部", "pc").len(), 1);
        assert!(book.visible("空群組", "").is_empty());
        assert!(book.visible("", "").is_empty());
        let stale = book.entries[0].clone();
        delete_group(&dir, "開發部").unwrap();
        save(&dir, stale).unwrap(); // an already-open editor cannot resurrect a deleted group
        let book = read(&dir).unwrap();
        assert_eq!(book.entries.len(), 1);
        assert!(book.entries[0].group.is_empty());
        assert_eq!(book.entries[0].password, "????");
        assert_eq!(book.entries[0].server_pin, "observed");
        assert_eq!(book.entries[0].last_connected, 123);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn home_is_reserved_and_group_names_are_unique() {
        let dir = std::env::temp_dir().join(format!("vnc-group-{}", security::random_key()));
        add_group(&dir, "Office").unwrap();
        add_group(&dir, "Factory").unwrap();
        assert!(add_group(&dir, " office ").is_err());
        assert!(rename_group(&dir, "Factory", "Office").is_err());
        assert!(add_group(&dir, HOME).is_err());
        assert!(add_group(&dir, " \n ").is_err());
        assert!(rename_group(&dir, "", "Anything").is_err());
        assert!(delete_group(&dir, "").is_err());
        assert!(delete_group(&dir, HOME).is_err());
        assert_eq!(read(&dir).unwrap().groups.len(), 2);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn saved_password_survives_profile_updates_and_can_be_cleared() {
        let dir =
            std::env::temp_dir().join(format!("vnc-password-book-{}", security::random_key()));
        save(
            &dir,
            Entry {
                id: "one".into(),
                name: "PC".into(),
                host: "localhost".into(),
                port: 5900,
                password: "????".into(),
                ..Entry::default()
            },
        )
        .unwrap();
        update(&dir, |book| {
            book.entries[0].last_connected = 123;
            Ok(())
        })
        .unwrap();
        let mut entry = read(&dir).unwrap().entries.remove(0);
        assert_eq!(entry.password, "????");
        entry.password.clear();
        save(&dir, entry).unwrap();
        assert!(read(&dir).unwrap().entries[0].password.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn concurrent_updates_preserve_other_connections() {
        let dir = std::env::temp_dir().join(format!("vnc-book-{}", security::random_key()));
        add_group(&dir, "Group A").unwrap();
        let threads: Vec<_> = (0..8)
            .map(|i| {
                let dir = dir.clone();
                std::thread::spawn(move || {
                    save(
                        &dir,
                        Entry {
                            id: i.to_string(),
                            name: format!("PC {i}"),
                            host: "localhost".into(),
                            port: 5900,
                            ..Entry::default()
                        },
                    )
                    .unwrap()
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
        assert_eq!(read(&dir).unwrap().entries.len(), 8);
        delete(&dir, "3").unwrap();
        let book = read(&dir).unwrap();
        assert_eq!(book.groups, vec!["Group A"]);
        assert_eq!(book.entries.len(), 7);
        assert!(!book.entries.iter().any(|e| e.id == "3"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
