use crate::language::t;
use crate::{app::*, book::Entry, manager_style as style, native_ui as ui, security};
use std::ptr::null_mut;
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::*, UI::WindowsAndMessaging::*};
const SAVE: usize = 1;
const CANCEL: usize = 2;
const QUALITY_FIELD: usize = 107;
struct Dialog {
    font: HFONT,
    entry: Entry,
    fields: [HWND; 7],
    quality: HWND,
    result: Option<Entry>,
    parent: HWND,
    groups: Vec<crate::book::GroupChoice>,
}
unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        SetWindowLongPtrW(
            hwnd,
            GWLP_USERDATA,
            (*(l as *const CREATESTRUCTW)).lpCreateParams as isize,
        );
        return DefWindowProcW(hwnd, msg, w, l);
    }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Dialog;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, w, l);
    }
    let d = &mut *ptr;
    match msg {
        WM_CREATE => {
            d.font = ui::font_named(17, false, "Microsoft JhengHei UI");
            style::dialog(hwnd, d.font);
            let e = &d.entry;
            let values = [
                e.name.clone(),
                e.host.clone(),
                e.port.to_string(),
                e.group.clone(),
                e.proxy_host.clone(),
                e.proxy_port.to_string(),
                e.password.clone(),
            ];
            let labels = [
                t("名稱", "Name"),
                t("主機 IP／名稱", "Host or IP"),
                t("VNC 埠", "VNC port"),
                t("群組", "Group"),
                t("中繼主機", "Proxy host"),
                t("中繼埠", "Proxy port"),
                t("VNC 密碼", "VNC password"),
            ];
            for i in 0..7 {
                let y = 20 + i as i32 * 42;
                ui::label(hwnd, labels[i], 20, y + 4, 210, d.font);
                if i == 3 {
                    d.fields[i] = ui::control(
                        hwnd,
                        "COMBOBOX",
                        "",
                        WS_TABSTOP
                            | WS_VSCROLL
                            | CBS_DROPDOWNLIST as u32
                            | CBS_OWNERDRAWFIXED as u32
                            | CBS_HASSTRINGS as u32,
                        234,
                        y,
                        286,
                        240,
                        100 + i,
                        d.font,
                    );
                    SendMessageW(
                        d.fields[i],
                        CB_ADDSTRING,
                        0,
                        wide(t(crate::book::HOME, "Home")).as_ptr() as isize,
                    );
                    let mut selected = 0;
                    for (index, group) in d.groups.iter().enumerate() {
                        SendMessageW(
                            d.fields[i],
                            CB_ADDSTRING,
                            0,
                            wide(&group.label).as_ptr() as isize,
                        );
                        if group.id == e.group {
                            selected = index + 1;
                        }
                    }
                    SendMessageW(d.fields[i], CB_SETCURSEL, selected, 0);
                } else {
                    d.fields[i] = ui::edit(hwnd, &values[i], 234, y, 286, 100 + i, false, d.font);
                }
            }
            SendMessageW(d.fields[6], 197, 255, 0);
            ui::label(
                hwnd,
                t("畫面傳輸", "Display transport"),
                20,
                318,
                210,
                d.font,
            );
            d.quality = ui::control(
                hwnd,
                "COMBOBOX",
                "",
                WS_TABSTOP
                    | CBS_DROPDOWNLIST as u32
                    | CBS_OWNERDRAWFIXED as u32
                    | CBS_HASSTRINGS as u32,
                234,
                314,
                286,
                120,
                QUALITY_FIELD,
                d.font,
            );
            for caption in [
                t("標準", "Standard"),
                t("低頻寬模式（停用音訊）", "Low bandwidth (audio off)"),
            ] {
                SendMessageW(d.quality, CB_ADDSTRING, 0, wide(caption).as_ptr() as isize);
            }
            SendMessageW(d.quality, CB_SETCURSEL, usize::from(e.low_bandwidth), 0);
            ui::button(hwnd, t("儲存", "Save"), 300, 382, 100, SAVE, d.font);
            ui::button(hwnd, t("取消", "Cancel"), 420, 382, 100, CANCEL, d.font);
            style::children(hwnd);
            0
        }
        WM_COMMAND => match w & 0xffff {
            SAVE => {
                let outcome = (|| -> Result<Entry, String> {
                    let mut entry = d.entry.clone();
                    entry.name = ui::value(d.fields[0]).trim().into();
                    entry.host = security::validate_host(&ui::value(d.fields[1]))?;
                    entry.port = ui::value(d.fields[2])
                        .trim()
                        .parse()
                        .map_err(|_| "Invalid VNC port")?;
                    let index = SendMessageW(d.fields[3], CB_GETCURSEL, 0, 0);
                    entry.group = if index > 0 {
                        d.groups
                            .get(index as usize - 1)
                            .map(|g| g.id.clone())
                            .unwrap_or_default()
                    } else {
                        String::new()
                    };
                    entry.password = ui::value(d.fields[6]);
                    entry.low_bandwidth = SendMessageW(d.quality, CB_GETCURSEL, 0, 0) == 1;
                    entry.proxy_host = ui::value(d.fields[4]).trim().into();
                    entry.proxy_port = ui::value(d.fields[5])
                        .trim()
                        .parse()
                        .map_err(|_| "Invalid proxy port")?;
                    if entry.host != d.entry.host
                        || entry.port != d.entry.port
                        || entry.proxy_host != d.entry.proxy_host
                        || entry.proxy_port != d.entry.proxy_port
                    {
                        entry.server_pin.clear();
                        entry.audio_supported = None;
                    }
                    entry.validate()?;
                    Ok(entry)
                })();
                match outcome {
                    Ok(entry) => {
                        d.result = Some(entry);
                        DestroyWindow(hwnd);
                    }
                    Err(error) => ui::message(t("連線設定", "Connection settings"), &error),
                };
                0
            }
            CANCEL => {
                DestroyWindow(hwnd);
                0
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        },
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}
pub fn edit(
    parent: HWND,
    entry: Entry,
    groups: &[crate::book::GroupChoice],
) -> Result<Option<Entry>, String> {
    unsafe {
        ui::register("VncSuiteEntry", Some(proc))?;
        let mut dialog = Box::new(Dialog {
            font: null_mut(),
            entry,
            fields: [null_mut(); 7],
            quality: null_mut(),
            result: None,
            parent,
            groups: groups.to_vec(),
        });
        ui::enable(parent, false);
        let hwnd = ui::window(
            "VncSuiteEntry",
            t("VNC 連線設定", "VNC connection settings"),
            540,
            434,
            parent,
            &mut *dialog as *mut _ as _,
        );
        if hwnd.is_null() {
            ui::enable(parent, true);
            return Err(win_error("Create connection dialog"));
        }
        ui::pump(hwnd);
        ui::enable(parent, true);
        SetForegroundWindow(parent);
        DeleteObject(dialog.font);
        Ok(dialog.result.take())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_group_dropdown_defaults_and_saves_selection_without_changing_password() {
        unsafe {
            ui::register("VncSuiteEntryGroupTest", Some(proc)).unwrap();
            for (group, index, save_index, expected) in [
                ("", 0, 2, "機房"),
                ("研發", 1, 0, ""),
                ("removed", 0, 0, ""),
                ("child-id", 3, 3, "child-id"),
            ] {
                let mut d = Box::new(Dialog {
                    font: null_mut(),
                    entry: Entry {
                        id: "one".into(),
                        name: "PC".into(),
                        host: "localhost".into(),
                        port: 5900,
                        proxy_port: 5901,
                        group: group.into(),
                        password: "????".into(),
                        ..Entry::default()
                    },
                    fields: [null_mut(); 7],
                    quality: null_mut(),
                    result: None,
                    parent: null_mut(),
                    groups: ["研發", "機房"]
                        .into_iter()
                        .map(|g| crate::book::GroupChoice {
                            id: g.into(),
                            name: g.into(),
                            parent: String::new(),
                            label: g.into(),
                        })
                        .collect(),
                });
                d.groups.push(crate::book::GroupChoice {
                    id: "child-id".into(),
                    name: "測試".into(),
                    parent: "研發".into(),
                    label: "研發 / 測試".into(),
                });
                let hwnd = ui::window(
                    "VncSuiteEntryGroupTest",
                    "Test",
                    540,
                    434,
                    null_mut(),
                    &mut *d as *mut _ as _,
                );
                assert!(!hwnd.is_null());
                crate::viewer_ui::tests::preview(hwnd, 540, 434);
                assert_eq!(ui::value(hwnd), "Test");
                assert_eq!(SendMessageW(d.fields[3], CB_GETCOUNT, 0, 0), 4);
                assert_eq!(SendMessageW(d.fields[3], CB_GETCURSEL, 0, 0), index);
                let mut text = [0u16; 32];
                SendMessageW(d.fields[3], CB_GETLBTEXT, 0, text.as_mut_ptr() as isize);
                assert_eq!(String::from_utf16_lossy(&text[..2]), crate::book::HOME);
                assert_eq!(
                    (GetWindowLongPtrW(d.fields[3], GWL_STYLE) as u32) & CBS_DROPDOWNLIST as u32,
                    CBS_DROPDOWNLIST as u32
                );
                SendMessageW(d.fields[3], CB_SETCURSEL, save_index, 0);
                assert_eq!(SendMessageW(d.quality, CB_GETCURSEL, 0, 0), 0);
                SendMessageW(d.quality, CB_SETCURSEL, 1, 0);
                SendMessageW(hwnd, WM_COMMAND, SAVE, 0);
                let result = d.result.take().unwrap();
                assert_eq!(result.group, expected);
                assert_eq!(result.password, "????");
                assert!(result.low_bandwidth);
                assert_eq!(result.id, "one");
                DeleteObject(d.font);
            }
        }
    }
}
