use crate::language::t;
use crate::{
    book::{Book, Entry},
    security,
};
use std::net::Ipv4Addr;
pub const CUE: &str = "VNC Server IP 搜尋";
pub enum Target {
    Saved(Entry),
    Direct(String),
}
pub fn visible(book: &Book, group: &str, input: &str) -> Vec<Entry> {
    let filter = input.trim().to_lowercase();
    if filter.is_empty() {
        return book.visible(group, "");
    }
    let exact_ip = filter.parse::<Ipv4Addr>().ok();
    book.all_entries()
        .into_iter()
        .filter(|entry| match exact_ip {
            Some(ip) => entry.host.trim().parse::<Ipv4Addr>().ok() == Some(ip),
            None => entry.host.to_lowercase().contains(&filter),
        })
        .collect()
}
pub fn resolve(
    book: &Book,
    group: &str,
    selected: Option<&str>,
    input: &str,
) -> Result<Target, String> {
    let ip = input.trim().parse::<Ipv4Addr>().map_err(|_| {
        t(
            "請輸入完整、有效的 IPv4 位址。",
            "Enter a complete, valid IPv4 address.",
        )
    })?;
    let mut matches: Vec<_> = book
        .entries
        .iter()
        .filter(|entry| entry.host.trim().parse::<Ipv4Addr>().ok() == Some(ip))
        .collect();
    // Resolve duplicate-IP presets without dropping a saved port/proxy/password.
    matches.sort_by(|a, b| {
        let rank = |entry: &&Entry| {
            (
                selected == Some(entry.id.as_str()),
                entry.group == group,
                entry.last_connected,
            )
        };
        rank(b)
            .cmp(&rank(a))
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.id.cmp(&b.id))
    });
    Ok(match matches.first() {
        Some(entry) => Target::Saved((*entry).clone()),
        None => Target::Direct(ip.to_string()),
    })
}
pub fn direct_entry(input: &str, port: u16) -> Result<Entry, String> {
    let host = input
        .trim()
        .parse::<Ipv4Addr>()
        .map_err(|_| {
            t(
                "請輸入完整、有效的 IPv4 位址。",
                "Enter a complete, valid IPv4 address.",
            )
        })?
        .to_string();
    let entry = Entry {
        id: format!("direct-{}", security::random_key()),
        name: host.clone(),
        host,
        port,
        proxy_port: 5901,
        ..Entry::default()
    };
    entry.validate()?;
    Ok(entry)
}
#[cfg(test)]
mod tests {
    use super::*;
    fn book() -> Book {
        Book {
            groups: vec!["來源".into(), "目標".into()],
            group_nodes: Default::default(),
            entries: vec![
                Entry {
                    id: "a".into(),
                    name: "a".into(),
                    host: "192.0.2.10".into(),
                    port: 5902,
                    password: "????".into(),
                    group: "來源".into(),
                    proxy_host: "relay".into(),
                    proxy_port: 5901,
                    server_pin: "observed".into(),
                    last_connected: 100,
                    ..Entry::default()
                },
                Entry {
                    id: "b".into(),
                    name: "b".into(),
                    host: "192.0.2.10".into(),
                    port: 5910,
                    password: "fresh".into(),
                    group: "目標".into(),
                    last_connected: 200,
                    ..Entry::default()
                },
                Entry {
                    id: "c".into(),
                    name: "192.0.2.10".into(),
                    host: "198.51.100.1".into(),
                    port: 5900,
                    ..Entry::default()
                },
            ],
        }
    }
    #[test]
    fn live_ip_filter_crosses_groups_and_resolves_full_saved_parameters() {
        let book = book();
        assert_eq!(visible(&book, "來源", " 192.0.2. ").len(), 2);
        assert_eq!(visible(&book, "來源", "").len(), 1);
        assert_eq!(
            visible(&book, "", "192.0.2.10").len(),
            2,
            "Names must not create false IP matches"
        );
        for (group, selected, expected) in [
            ("來源", None, "a"),
            ("", None, "b"),
            ("來源", Some("b"), "b"),
        ] {
            let Target::Saved(entry) = resolve(&book, group, selected, " 192.0.2.10 ").unwrap()
            else {
                panic!("Saved preset lost")
            };
            assert_eq!(entry.id, expected);
            assert_eq!(
                serde_json::to_value(&entry).unwrap(),
                serde_json::to_value(book.entries.iter().find(|e| e.id == expected).unwrap())
                    .unwrap()
            );
        }
    }
    #[test]
    fn unsaved_ip_uses_direct_defaults_and_invalid_input_is_rejected() {
        let Target::Direct(host) = resolve(&book(), "", None, "203.0.113.9").unwrap() else {
            panic!("Unexpected preset")
        };
        let entry = direct_entry(&host, 5900).unwrap();
        assert_eq!(entry.host, "203.0.113.9");
        assert_eq!(entry.port, 5900);
        assert!(entry.password.is_empty() && entry.proxy_host.is_empty() && entry.group.is_empty());
        for input in [
            "",
            "192.0.2.",
            "999.1.2.3",
            "192.0.2.1:5901",
            "192.0.2.1 & bad",
            "host",
        ] {
            assert!(resolve(&book(), "", None, input).is_err());
        }
        assert!(direct_entry("203.0.113.9", 0).is_err());
    }
}
