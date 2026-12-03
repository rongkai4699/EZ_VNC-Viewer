//! Portable display-language preference shared by the VNC application windows.
use crate::app::wide;
use std::{
    cell::Cell,
    fs::{self, OpenOptions},
    io::{self, Write},
    path::Path,
    sync::atomic::{AtomicU32, Ordering},
};
use windows_sys::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{SendMessageW, CB_ADDSTRING, CB_GETCURSEL, CB_SETCURSEL},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Language {
    #[default]
    TraditionalChinese,
    English,
}

thread_local! {
    static CURRENT: Cell<Language> = const { Cell::new(Language::TraditionalChinese) };
}
static SAVE_SEQUENCE: AtomicU32 = AtomicU32::new(0);
const SETTINGS: &str = "ui-language.txt";
pub const SELECTOR_ID: usize = 0x4501;

pub fn current() -> Language {
    CURRENT.get()
}

pub fn set_current(language: Language) {
    CURRENT.set(language);
}

pub fn t<'a>(zh: &'a str, en: &'a str) -> &'a str {
    match current() {
        Language::TraditionalChinese => zh,
        Language::English => en,
    }
}

pub fn load(dir: &Path) -> Language {
    match fs::read_to_string(dir.join("Data").join(SETTINGS)).as_deref() {
        Ok(value) if value.trim() == "en" => Language::English,
        _ => Language::TraditionalChinese,
    }
}

pub fn initialize(dir: &Path) {
    set_current(load(dir));
}

fn save(dir: &Path, language: Language) -> io::Result<()> {
    let folder = dir.join("Data");
    fs::create_dir_all(&folder)?;
    let sequence = SAVE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let temporary = folder.join(format!(
        ".ui-language-{}-{sequence}.tmp",
        std::process::id()
    ));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)?;
    let value = match language {
        Language::TraditionalChinese => b"zh-TW\n".as_slice(),
        Language::English => b"en\n".as_slice(),
    };
    let result = file.write_all(value).and_then(|_| file.sync_all());
    drop(file);
    let result = result.and_then(|_| fs::rename(&temporary, folder.join(SETTINGS)));
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

unsafe fn show_selection(selector: HWND) {
    let index = usize::from(current() == Language::English);
    SendMessageW(selector, CB_SETCURSEL, index, 0);
}

pub unsafe fn initialize_selector(selector: HWND) {
    for name in ["繁體中文", "English"] {
        SendMessageW(selector, CB_ADDSTRING, 0, wide(name).as_ptr() as isize);
    }
    show_selection(selector);
}

pub unsafe fn change_selection(dir: &Path, selector: HWND) -> io::Result<bool> {
    let selected = match SendMessageW(selector, CB_GETCURSEL, 0, 0) {
        0 => Language::TraditionalChinese,
        1 => Language::English,
        _ => return Ok(false),
    };
    if selected == current() {
        return Ok(false);
    }
    if let Err(error) = save(dir, selected) {
        show_selection(selector);
        return Err(error);
    }
    set_current(selected);
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_to_chinese_and_remembers_both_selections() {
        let dir = std::env::temp_dir().join(format!(
            "vnc-language-{}-{}",
            std::process::id(),
            SAVE_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        assert_eq!(load(&dir), Language::TraditionalChinese);
        save(&dir, Language::English).unwrap();
        initialize(&dir);
        assert_eq!(t("啟動", "Start"), "Start");
        save(&dir, Language::TraditionalChinese).unwrap();
        initialize(&dir);
        assert_eq!(t("啟動", "Start"), "啟動");
        fs::write(dir.join("Data").join(SETTINGS), "unknown").unwrap();
        assert_eq!(load(&dir), Language::TraditionalChinese);
        fs::remove_dir_all(dir).unwrap();
    }
}
