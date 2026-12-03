use crate::{
    app::now,
    book::{self, Entry},
};
use std::{io::Read, path::Path};
pub fn read_password(path: &Path) -> Result<Option<zeroize::Zeroizing<String>>, String> {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(_) => return Ok(None),
    };
    let mut bytes = zeroize::Zeroizing::new(Vec::new());
    if file.take(268).read_to_end(&mut bytes).is_err() {
        return Ok(None);
    }
    decode(&bytes).map(|value| value.map(zeroize::Zeroizing::new))
}
fn decode(bytes: &[u8]) -> Result<Option<String>, String> {
    if bytes.len() < 12 {
        return Ok(None);
    }
    if &bytes[..8] != b"VNSAVE01" {
        return Err("Invalid native session receipt".into());
    }
    let length = u32::from_le_bytes(bytes[8..12].try_into().unwrap());
    if length == u32::MAX {
        return Err("This authentication method cannot export a reusable VNC password".into());
    }
    if length > 255 {
        return Err("Invalid native session credential length".into());
    }
    let end = 12 + length as usize;
    if bytes.len() < end {
        return Ok(None);
    }
    if bytes.len() != end {
        return Err("Invalid native session receipt size".into());
    }
    let password =
        std::str::from_utf8(&bytes[12..end]).map_err(|_| "Unsupported password encoding")?;
    if !password.bytes().all(|b| b.is_ascii_graphic() || b == b' ') {
        return Err("Unsupported password characters".into());
    }
    Ok(Some(password.into()))
}
pub fn save_profile(dir: &Path, entry: &Entry, password: &str) -> Result<Entry, String> {
    let mut saved = entry.clone();
    saved.name = entry.host.clone();
    saved.group.clear();
    saved.password = password.into();
    saved.last_connected = now();
    saved.validate()?;
    book::update(dir, |book| {
        if let Some(existing) = book.entries.iter().find(|e| {
            e.host.trim().parse::<std::net::Ipv4Addr>().ok()
                == saved.host.parse::<std::net::Ipv4Addr>().ok()
                && e.port == saved.port
                && e.proxy_host == saved.proxy_host
                && (e.proxy_host.is_empty() || e.proxy_port == saved.proxy_port)
        }) {
            return Ok(existing.clone());
        }
        book.entries.push(saved.clone());
        Ok(saved)
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn incomplete_or_unsupported_receipts_do_not_supply_a_password() {
        assert!(decode(&[]).unwrap().is_none());
        let mut receipt = b"VNSAVE01".to_vec();
        receipt.extend(4u32.to_le_bytes());
        assert!(decode(&receipt).unwrap().is_none());
        receipt.extend(b"????");
        assert_eq!(decode(&receipt).unwrap().unwrap(), "????");
        assert_eq!(
            decode(&[b"VNSAVE01".as_slice(), &0u32.to_le_bytes()].concat())
                .unwrap()
                .unwrap(),
            ""
        );
        assert!(decode(&[b"VNSAVE01".as_slice(), &u32::MAX.to_le_bytes()].concat()).is_err());
        receipt.push(0);
        assert!(decode(&receipt).is_err());
    }
    #[test]
    fn success_creates_ip_named_home_profile_once_and_preserves_existing_settings() {
        let dir =
            std::env::temp_dir().join(format!("vnc-auto-save-{}", crate::security::random_key()));
        let entry = crate::quick_connect::direct_entry("192.0.2.9", 5900).unwrap();
        assert!(!dir.join("Data/connections.json").exists());
        let saved = save_profile(&dir, &entry, "good-password").unwrap();
        assert_eq!(saved.name, "192.0.2.9");
        assert_eq!(saved.password, "good-password");
        assert!(saved.group.is_empty());
        assert!(saved.last_connected > 0);
        book::update(&dir, |book| {
            book.groups.push("手動群組".into());
            book.entries[0].name = "已命名".into();
            book.entries[0].group = "手動群組".into();
            book.entries[0].password = "edited".into();
            Ok(())
        })
        .unwrap();
        let mut workers = Vec::new();
        for _ in 0..8 {
            let dir = dir.clone();
            let entry = entry.clone();
            workers.push(std::thread::spawn(move || {
                save_profile(&dir, &entry, "other").unwrap()
            }));
        }
        for worker in workers {
            let saved = worker.join().unwrap();
            assert_eq!(saved.name, "已命名");
            assert_eq!(saved.password, "edited");
        }
        let book = book::read(&dir).unwrap();
        assert_eq!(book.entries.len(), 1);
        assert_eq!(book.entries[0].group, "手動群組");
        assert!(dir
            .canonicalize()
            .unwrap()
            .starts_with(std::env::temp_dir().canonicalize().unwrap()));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
