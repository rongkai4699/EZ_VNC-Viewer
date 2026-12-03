use crate::{app::wide, language::t};
use std::{
    cell::Cell,
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{Controls::DRAWITEMSTRUCT, Input::KeyboardAndMouse::SetFocus, WindowsAndMessaging::*},
};

const TEMPLATE: usize = 101;
const PRODUCT: i32 = 1001;
const VERSION: i32 = 1002;
const AUTHOR: i32 = 1003;
const LICENSE: i32 = 1004;
const REPOSITORY: i32 = 1005;

pub(super) struct Theme {
    pub background: COLORREF,
    pub input: COLORREF,
    pub text: COLORREF,
    pub frame: unsafe fn(HWND),
    pub button: unsafe fn(&DRAWITEMSTRUCT, HFONT),
}

struct Dialog<'a> {
    product: &'a str,
    theme: Theme,
    background: HBRUSH,
    input: HBRUSH,
    heading: Cell<HFONT>,
}

pub(super) unsafe fn show(owner: HWND, product: &str, theme: Theme) -> bool {
    let dialog = Dialog {
        product,
        background: CreateSolidBrush(theme.background),
        input: CreateSolidBrush(theme.input),
        theme,
        heading: Cell::new(null_mut()),
    };
    let result = DialogBoxParamW(
        GetModuleHandleW(null()),
        TEMPLATE as *const u16,
        owner,
        Some(procedure),
        &dialog as *const Dialog<'_> as LPARAM,
    );
    let heading = dialog.heading.get();
    if !heading.is_null() {
        DeleteObject(heading);
    }
    DeleteObject(dialog.input);
    DeleteObject(dialog.background);
    result != -1
}

unsafe fn initialize(hwnd: HWND, dialog: &Dialog<'_>) {
    (dialog.theme.frame)(hwnd);
    let title = format!("{} {}", t("關於", "About"), dialog.product);
    SetWindowTextW(hwnd, wide(&title).as_ptr());
    let details = [
        (PRODUCT, dialog.product.to_owned()),
        (
            VERSION,
            format!("{} {}", t("版本：", "Version:"), env!("CARGO_PKG_VERSION")),
        ),
        (
            AUTHOR,
            format!(
                "{} rongkai (rongkai4699)",
                t("原始專案作者：", "Original author:")
            ),
        ),
        (LICENSE, format!("{} GPL-3.0-only", t("授權：", "License:"))),
        (
            REPOSITORY,
            format!("https://github.com/rongkai4699/{}", dialog.product),
        ),
        (IDOK, t("關閉", "Close").to_owned()),
    ];
    for (id, value) in details {
        SetDlgItemTextW(hwnd, id, wide(value).as_ptr());
    }

    let heading = GetDlgItem(hwnd, PRODUCT);
    let font = SendMessageW(heading, WM_GETFONT, 0, 0) as HFONT;
    let mut style: LOGFONTW = zeroed();
    if GetObjectW(
        font,
        size_of::<LOGFONTW>() as i32,
        &mut style as *mut _ as _,
    ) != 0
    {
        style.lfHeight = style.lfHeight * 3 / 2;
        style.lfWeight = FW_SEMIBOLD as i32;
        let large = CreateFontIndirectW(&style);
        if !large.is_null() {
            dialog.heading.set(large);
            SendMessageW(heading, WM_SETFONT, large as usize, 0);
        }
    }
    SendMessageW(hwnd, DM_SETDEFID, IDOK as usize, 0);
    SetFocus(GetDlgItem(hwnd, IDOK));
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> isize {
    if msg == WM_INITDIALOG {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, l);
        initialize(hwnd, &*(l as *const Dialog<'_>));
        return 0;
    }
    let Some(dialog) = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Dialog<'_>).as_ref()
    else {
        return 0;
    };
    match msg {
        WM_ERASEBKGND => {
            let mut client = zeroed();
            GetClientRect(hwnd, &mut client);
            FillRect(w as HDC, &client, dialog.background);
            1
        }
        WM_CTLCOLORDLG => dialog.background as isize,
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT => {
            let dc = w as HDC;
            let input = GetDlgCtrlID(l as HWND) == REPOSITORY;
            SetTextColor(dc, dialog.theme.text);
            if input {
                SetBkColor(dc, dialog.theme.input);
                dialog.input as isize
            } else {
                SetBkMode(dc, TRANSPARENT as i32);
                dialog.background as isize
            }
        }
        WM_DRAWITEM if w == IDOK as usize => {
            let item = &*(l as *const DRAWITEMSTRUCT);
            let font = SendMessageW(item.hwndItem, WM_GETFONT, 0, 0) as HFONT;
            (dialog.theme.button)(item, font);
            1
        }
        WM_COMMAND if (w & 0xffff) as i32 == IDOK || (w & 0xffff) as i32 == IDCANCEL => {
            EndDialog(hwnd, 0);
            1
        }
        WM_CLOSE => {
            EndDialog(hwnd, 0);
            1
        }
        _ => 0,
    }
}
