use crate::language::t;
use crate::{app::*, book, manager_style as style, native_ui as ui};
use std::{path::PathBuf, ptr::null_mut};
use windows_sys::Win32::UI::Controls::{EM_SETLIMITTEXT, EM_SETSEL};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::*, UI::WindowsAndMessaging::*};

struct Dialog {
    dir: PathBuf,
    original: Option<String>,
    parent_group: String,
    name: String,
    field: HWND,
    font: HFONT,
    result: Option<String>,
}
unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        SetWindowLongPtrW(
            hwnd,
            GWLP_USERDATA,
            (*(l as *const CREATESTRUCTW)).lpCreateParams as isize,
        );
        return DefWindowProcW(hwnd, msg, w, l);
    }
    let pointer = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Dialog;
    if pointer.is_null() {
        return DefWindowProcW(hwnd, msg, w, l);
    }
    let d = &mut *pointer;
    match msg {
        WM_CREATE => {
            d.font = ui::font_named(17, false, "Microsoft JhengHei UI");
            style::dialog(hwnd, d.font);
            ui::label(hwnd, t("群組名稱", "Group name"), 20, 24, 85, d.font);
            d.field = ui::edit(hwnd, &d.name, 110, 20, 230, 100, false, d.font);
            SendMessageW(d.field, EM_SETLIMITTEXT, 80, 0);
            ui::button(hwnd, t("儲存", "Save"), 130, 76, 100, 1, d.font);
            ui::button(hwnd, t("取消", "Cancel"), 240, 76, 100, 2, d.font);
            style::children(hwnd);
            0
        }
        WM_COMMAND => match w & 0xffff {
            1 => {
                let name = ui::value(d.field).trim().to_owned();
                let outcome = match &d.original {
                    Some(old) => book::rename_group_id(&d.dir, old, &name),
                    None => book::create_group(&d.dir, &d.parent_group, &name),
                };
                match outcome {
                    Ok(id) => {
                        d.result = Some(id);
                        DestroyWindow(hwnd);
                    }
                    Err(error) => ui::message(t("群組設定", "Group settings"), &error),
                }
                0
            }
            2 => {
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
    dir: PathBuf,
    original: Option<String>,
    parent_group: String,
) -> Result<Option<String>, String> {
    unsafe {
        let name = original
            .as_ref()
            .and_then(|id| {
                book::read(&dir)
                    .ok()?
                    .group_nodes
                    .get(id)
                    .map(|g| g.name.clone())
            })
            .unwrap_or_default();
        ui::register("VncSuiteGroup", Some(procedure))?;
        let mut dialog = Box::new(Dialog {
            dir,
            original,
            parent_group,
            name,
            field: null_mut(),
            font: null_mut(),
            result: None,
        });
        ui::enable(parent, false);
        let hwnd = ui::window(
            "VncSuiteGroup",
            if dialog.original.is_some() {
                t("編輯群組", "Edit group")
            } else if !dialog.parent_group.is_empty() {
                t("新增子群組", "New subgroup")
            } else {
                t("新增群組", "New group")
            },
            360,
            130,
            parent,
            &mut *dialog as *mut _ as _,
        );
        if hwnd.is_null() {
            ui::enable(parent, true);
            DeleteObject(dialog.font);
            return Err(win_error("Create group dialog"));
        }
        SetFocus(dialog.field);
        SendMessageW(dialog.field, EM_SETSEL, 0, -1);
        ui::pump(hwnd);
        ui::enable(parent, true);
        SetForegroundWindow(parent);
        DeleteObject(dialog.font);
        Ok(dialog.result.take())
    }
}
