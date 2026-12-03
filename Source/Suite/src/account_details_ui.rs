//! In-client account modal: no top-level window and no nested message pump.
use crate::{app::*, manager_style as style, native_ui as ui, sso::UserInfo};
use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Controls::*,
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::{GetFocus, SetFocus, VK_ESCAPE, VK_RETURN, VK_TAB},
        WindowsAndMessaging::*,
    },
};

pub const DISMISS: u32 = WM_APP + 22;
pub const SIGN_OUT: u32 = WM_APP + 23;
const LOGOUT_BUTTON: usize = 101;
const LABELS: [&str; 4] = ["AD", "ID", "Name", "IP"];

pub struct Panel {
    hwnd: HWND,
    parent: HWND,
    font: HFONT,
    background: HBRUSH,
    values: [String; 4],
    fields: [HWND; 4],
    logout: HWND,
    dpi: u32,
    card: RECT,
}
impl Drop for Panel {
    fn drop(&mut self) {
        unsafe {
            if !self.hwnd.is_null() && IsWindow(self.hwnd) != 0 {
                DestroyWindow(self.hwnd);
            }
            for object in [self.font, self.background] {
                if !object.is_null() {
                    DeleteObject(object);
                }
            }
        }
    }
}
impl Panel {
    pub fn show(parent: HWND, user: &UserInfo) -> Result<Box<Self>, String> {
        unsafe {
            ui::register("VncSsoAccountModal", Some(procedure))?;
            let dpi = GetDpiForWindow(parent).max(96);
            let mut panel = Box::new(Self {
                hwnd: null_mut(),
                parent,
                font: null_mut(),
                background: null_mut(),
                values: user.summary(),
                fields: [null_mut(); 4],
                logout: null_mut(),
                dpi,
                card: std::mem::zeroed(),
            });
            let hwnd = CreateWindowExW(
                WS_EX_CONTROLPARENT,
                wide("VncSsoAccountModal").as_ptr(),
                wide("").as_ptr(),
                WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS | WS_TABSTOP,
                0,
                0,
                1,
                1,
                parent,
                null_mut(),
                GetModuleHandleW(null()),
                &mut *panel as *mut _ as _,
            );
            if hwnd.is_null() {
                return Err(win_error("Create account modal"));
            }
            panel.hwnd = hwnd;
            panel.resize();
            ShowWindow(hwnd, SW_SHOW);
            RedrawWindow(
                hwnd,
                null(),
                null_mut(),
                RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN | RDW_UPDATENOW,
            );
            SetFocus(hwnd);
            Ok(panel)
        }
    }
    pub unsafe fn resize(&self) {
        let mut client: RECT = std::mem::zeroed();
        GetClientRect(self.parent, &mut client);
        SetWindowPos(
            self.hwnd,
            HWND_TOP,
            0,
            0,
            client.right,
            client.bottom,
            SWP_NOACTIVATE,
        );
    }
    pub unsafe fn filter(&self, message: &MSG) -> bool {
        if message.message == WM_NCLBUTTONDOWN || message.message == WM_NCRBUTTONDOWN {
            PostMessageW(self.parent, DISMISS, 0, 0);
            return false;
        }
        if message.message == WM_KEYDOWN {
            if message.wParam == VK_ESCAPE as usize {
                PostMessageW(self.parent, DISMISS, 0, 0);
                return true;
            }
            if message.wParam == VK_TAB as usize {
                SetFocus(if GetFocus() == self.logout {
                    self.hwnd
                } else {
                    self.logout
                });
                return true;
            }
            if message.wParam == VK_RETURN as usize {
                if GetFocus() == self.logout {
                    PostMessageW(self.parent, SIGN_OUT, 0, 0);
                }
                return true;
            }
        }
        (WM_KEYFIRST..=WM_KEYLAST).contains(&message.message)
            && message.hwnd != self.hwnd
            && IsChild(self.hwnd, message.hwnd) == 0
    }
}
unsafe fn layout(hwnd: HWND, panel: &mut Panel) {
    let mut client: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut client);
    let width = style::px(440, panel.dpi)
        .min(client.right - style::px(32, panel.dpi))
        .max(1);
    let height = style::px(296, panel.dpi)
        .min(client.bottom - style::px(24, panel.dpi))
        .max(1);
    let left = (client.right - width) / 2;
    let top = (client.bottom - height) / 2;
    panel.card = RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    };
    let gap = style::px(24, panel.dpi);
    let label = style::px(64, panel.dpi);
    for (index, field) in panel.fields.iter().enumerate() {
        MoveWindow(
            *field,
            left + gap + label,
            top + style::px(58 + index as i32 * 38, panel.dpi),
            (width - gap * 2 - label).max(1),
            style::px(28, panel.dpi),
            1,
        );
    }
    MoveWindow(
        panel.logout,
        left + gap,
        top + height - gap - style::px(36, panel.dpi),
        (width - gap * 2).max(1),
        style::px(36, panel.dpi),
        1,
    );
    InvalidateRect(hwnd, null(), 1);
}
unsafe fn paint(hwnd: HWND, panel: &Panel, dc: HDC) {
    let mut client: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut client);
    style::fill(dc, &client, 0x00100d0b);
    style::fill(dc, &panel.card, style::SURFACE);
    let brush = CreateSolidBrush(style::BORDER);
    FrameRect(dc, &panel.card, brush);
    DeleteObject(brush);
    let saved = SaveDC(dc);
    SelectObject(dc, panel.font);
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, style::TEXT);
    let mut title = RECT {
        left: panel.card.left + style::px(24, panel.dpi),
        top: panel.card.top + style::px(18, panel.dpi),
        right: panel.card.right,
        bottom: panel.card.top + style::px(44, panel.dpi),
    };
    DrawTextW(
        dc,
        wide("詳細資訊").as_ptr(),
        -1,
        &mut title,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
    SetTextColor(dc, style::MUTED);
    for (index, label) in LABELS.iter().enumerate() {
        let top = panel.card.top + style::px(58 + index as i32 * 38, panel.dpi);
        let mut row = RECT {
            left: title.left,
            top,
            right: title.left + style::px(60, panel.dpi),
            bottom: top + style::px(28, panel.dpi),
        };
        DrawTextW(
            dc,
            wide(label).as_ptr(),
            -1,
            &mut row,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
    }
    RestoreDC(dc, saved);
}
unsafe extern "system" fn procedure(hwnd: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if message == WM_NCCREATE {
        SetWindowLongPtrW(
            hwnd,
            GWLP_USERDATA,
            (*(l as *const CREATESTRUCTW)).lpCreateParams as isize,
        );
        return DefWindowProcW(hwnd, message, w, l);
    }
    let pointer = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Panel;
    if pointer.is_null() {
        return DefWindowProcW(hwnd, message, w, l);
    }
    let panel = &mut *pointer;
    match message {
        WM_CREATE => {
            panel.font = ui::font_named(style::px(16, panel.dpi), false, "Microsoft JhengHei UI");
            panel.background = CreateSolidBrush(style::SURFACE);
            for (index, value) in panel.values.iter().enumerate() {
                panel.fields[index] = ui::control(
                    hwnd,
                    "EDIT",
                    value,
                    WS_TABSTOP | ES_READONLY as u32 | ES_AUTOHSCROLL as u32,
                    0,
                    0,
                    1,
                    1,
                    200 + index,
                    panel.font,
                );
            }
            panel.logout = ui::control(
                hwnd,
                "BUTTON",
                "登出",
                WS_TABSTOP | BS_OWNERDRAW as u32,
                0,
                0,
                1,
                1,
                LOGOUT_BUTTON,
                panel.font,
            );
            style::children(hwnd);
            0
        }
        WM_SIZE => {
            layout(hwnd, panel);
            0
        }
        WM_ERASEBKGND => {
            paint(hwnd, panel, w as HDC);
            1
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            paint(hwnd, panel, dc);
            EndPaint(hwnd, &ps);
            0
        }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
            let point = POINT {
                x: l as u16 as i16 as i32,
                y: ((l as usize >> 16) as u16 as i16) as i32,
            };
            if PtInRect(&panel.card, point) == 0 {
                PostMessageW(panel.parent, DISMISS, 0, 0);
            }
            0
        }
        WM_KEYDOWN if w == VK_ESCAPE as usize => {
            PostMessageW(panel.parent, DISMISS, 0, 0);
            0
        }
        WM_COMMAND if w & 0xffff == LOGOUT_BUTTON => {
            PostMessageW(panel.parent, SIGN_OUT, 0, 0);
            0
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT => {
            SetTextColor(w as HDC, style::TEXT);
            SetBkColor(w as HDC, style::SURFACE);
            panel.background as isize
        }
        WM_DRAWITEM => {
            let item = &*(l as *const DRAWITEMSTRUCT);
            if item.hwndItem == panel.logout {
                style::button(
                    item.hDC,
                    &item.rcItem,
                    "登出",
                    panel.font,
                    panel.dpi,
                    true,
                    false,
                    item.itemState & ODS_SELECTED != 0,
                    item.itemState & ODS_FOCUS != 0,
                    false,
                );
                return 1;
            }
            0
        }
        WM_DESTROY => {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            0
        }
        _ => DefWindowProcW(hwnd, message, w, l),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_account_modal_stays_inside_manager_dismisses_outside_and_posts_logout() {
        unsafe {
            ui::register("VncAccountModalFixture", Some(DefWindowProcW)).unwrap();
            let parent = ui::resizable_window("VncAccountModalFixture", "Test", 1000, 600, null());
            let user = UserInfo {
                name: "測試者".into(),
                credentials: None,
                details: serde_json::json!({"MemAD":"OA\\tester","MemID":"1234","MemName":"測試者","ClientIP":"192.0.2.10","Ignored":"hidden"}),
            };
            let panel = Panel::show(parent, &user).unwrap();
            assert_eq!(GetParent(panel.hwnd), parent);
            assert_ne!(
                GetWindowLongPtrW(panel.hwnd, GWL_STYLE) as u32 & WS_CHILD,
                0
            );
            assert_eq!(
                GetWindowLongPtrW(panel.hwnd, GWL_STYLE) as u32 & WS_CAPTION,
                0
            );
            for (field, value) in
                panel
                    .fields
                    .iter()
                    .zip(["OA\\tester", "1234", "測試者", "192.0.2.10"])
            {
                assert_eq!(ui::value(*field), value);
            }
            for (width, height) in [(720, 400), (1400, 800)] {
                SetWindowPos(
                    parent,
                    null_mut(),
                    0,
                    0,
                    width,
                    height,
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
                panel.resize();
                let mut client: RECT = std::mem::zeroed();
                GetClientRect(panel.hwnd, &mut client);
                assert!(
                    panel.card.left >= 0
                        && panel.card.right <= client.right
                        && panel.card.top >= 0
                        && panel.card.bottom <= client.bottom
                );
            }
            SendMessageW(
                panel.hwnd,
                WM_LBUTTONDOWN,
                0,
                ((panel.card.top + 5) << 16 | (panel.card.left + 5)) as isize,
            );
            let mut msg: MSG = std::mem::zeroed();
            assert_eq!(
                PeekMessageW(&mut msg, parent, DISMISS, DISMISS, PM_REMOVE),
                0
            );
            SendMessageW(panel.hwnd, WM_LBUTTONDOWN, 0, 0);
            assert_ne!(
                PeekMessageW(&mut msg, parent, DISMISS, DISMISS, PM_REMOVE),
                0
            );
            SendMessageW(panel.hwnd, WM_COMMAND, LOGOUT_BUTTON, 0);
            assert_ne!(
                PeekMessageW(&mut msg, parent, SIGN_OUT, SIGN_OUT, PM_REMOVE),
                0
            );
            assert!(panel.filter(&MSG {
                hwnd: panel.fields[0],
                message: WM_KEYDOWN,
                wParam: VK_ESCAPE as usize,
                ..std::mem::zeroed()
            }));
            assert_ne!(
                PeekMessageW(&mut msg, parent, DISMISS, DISMISS, PM_REMOVE),
                0
            );
            drop(panel);
            assert_ne!(IsWindow(parent), 0);
            DestroyWindow(parent);
        }
    }
}
