mod about;

use crate::app::*;
use std::ptr::{null, null_mut};

use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{Input::KeyboardAndMouse::EnableWindow, Shell::*, WindowsAndMessaging::*},
};
pub fn message(title: &str, value: &str) {
    let title = crate::l10n::message(title);
    let value = crate::l10n::message(value);
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(value.as_ref()).as_ptr(),
            wide(title.as_ref()).as_ptr(),
            MB_OK | MB_ICONINFORMATION | MB_SETFOREGROUND,
        );
    }
}
pub unsafe fn show_about(owner: HWND, product: &str) {
    use crate::{language::t, manager_style as style};
    use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;

    if !about::show(
        owner,
        product,
        about::Theme {
            background: style::BACKGROUND,
            input: style::INPUT,
            text: style::TEXT,
            frame: style::window,
            button: |item, font| {
                use windows_sys::Win32::UI::Controls::*;
                style::button(
                    item.hDC,
                    &item.rcItem,
                    &value(item.hwndItem),
                    font,
                    GetDpiForWindow(item.hwndItem).max(96),
                    false,
                    false,
                    item.itemState & ODS_SELECTED != 0,
                    item.itemState & ODS_FOCUS != 0,
                    item.itemState & ODS_DISABLED != 0,
                );
            },
        },
    ) {
        message(
            t("關於", "About"),
            t("無法開啟關於視窗。", "Could not open the About dialog."),
        );
    }
}
pub fn ask(title: &str, value: &str) -> bool {
    let title = crate::l10n::message(title);
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(value).as_ptr(),
            wide(title.as_ref()).as_ptr(),
            MB_YESNO | MB_ICONQUESTION | MB_SETFOREGROUND | MB_TOPMOST,
        ) == IDYES
    }
}
pub unsafe fn control(
    parent: HWND,
    class: &str,
    value: &str,
    style: u32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: usize,
    font: HFONT,
) -> HWND {
    let hwnd = CreateWindowExW(
        0,
        wide(class).as_ptr(),
        wide(value).as_ptr(),
        WS_CHILD | WS_VISIBLE | style,
        x,
        y,
        w,
        h,
        parent,
        id as _,
        GetModuleHandleW(null()),
        null(),
    );
    SendMessageW(hwnd, WM_SETFONT, font as usize, 1);
    hwnd
}
pub unsafe fn label(parent: HWND, text: &str, x: i32, y: i32, w: i32, font: HFONT) -> HWND {
    control(parent, "STATIC", text, 0, x, y, w, 24, 0, font)
}
pub unsafe fn edit(
    parent: HWND,
    text: &str,
    x: i32,
    y: i32,
    w: i32,
    id: usize,
    password: bool,
    font: HFONT,
) -> HWND {
    control(
        parent,
        "EDIT",
        text,
        WS_BORDER
            | WS_TABSTOP
            | ES_AUTOHSCROLL as u32
            | if password { ES_PASSWORD as u32 } else { 0 },
        x,
        y,
        w,
        28,
        id,
        font,
    )
}
pub unsafe fn button(
    parent: HWND,
    text: &str,
    x: i32,
    y: i32,
    w: i32,
    id: usize,
    font: HFONT,
) -> HWND {
    control(parent, "BUTTON", text, WS_TABSTOP, x, y, w, 34, id, font)
}
pub unsafe fn set(hwnd: HWND, value: &str) {
    SetWindowTextW(hwnd, wide(value).as_ptr());
}
pub unsafe fn value(hwnd: HWND) -> String {
    let size = GetWindowTextLengthW(hwnd).clamp(0, 4096);
    let mut data = vec![0u16; size as usize + 1];
    let n = GetWindowTextW(hwnd, data.as_mut_ptr(), data.len() as i32);
    String::from_utf16_lossy(&data[..n.max(0) as usize])
}
pub unsafe fn checked(hwnd: HWND) -> bool {
    SendMessageW(hwnd, 0x00f0, 0, 0) == 1
}
pub unsafe fn check(hwnd: HWND, value: bool) {
    SendMessageW(hwnd, 0x00f1, usize::from(value), 0);
}
pub unsafe fn enable(hwnd: HWND, value: bool) {
    EnableWindow(hwnd, if value { 1 } else { 0 });
}
pub unsafe fn font(size: i32, bold: bool) -> HFONT {
    font_named(size, bold, "Segoe UI")
}
pub unsafe fn font_named(size: i32, bold: bool, face: &str) -> HFONT {
    CreateFontW(
        -size,
        0,
        0,
        0,
        if bold { 600 } else { 400 },
        0,
        0,
        0,
        DEFAULT_CHARSET as u32,
        0,
        0,
        CLEARTYPE_QUALITY as u32,
        0,
        wide(face).as_ptr(),
    )
}
pub unsafe fn register(name: &str, proc: WNDPROC) -> Result<(), String> {
    let class_name = wide(name);
    let wc = WNDCLASSW {
        lpfnWndProc: proc,
        hInstance: GetModuleHandleW(null()),
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        hIcon: application_icon(false),
        hbrBackground: GetStockObject(WHITE_BRUSH) as _,
        lpszClassName: class_name.as_ptr(),
        ..std::mem::zeroed()
    };
    if RegisterClassW(&wc) == 0 && windows_sys::Win32::Foundation::GetLastError() != 1410 {
        return Err(win_error("Register window"));
    }
    Ok(())
}
pub(crate) unsafe fn application_icon(small: bool) -> HICON {
    let (width, height) = if small {
        (SM_CXSMICON, SM_CYSMICON)
    } else {
        (SM_CXICON, SM_CYICON)
    };
    let icon = LoadImageW(
        GetModuleHandleW(null()),
        1usize as *const u16,
        IMAGE_ICON,
        GetSystemMetrics(width),
        GetSystemMetrics(height),
        LR_SHARED,
    );
    if icon.is_null() {
        LoadIconW(null_mut(), IDI_APPLICATION)
    } else {
        icon
    }
}
pub unsafe fn window(
    class: &str,
    title: &str,
    w: i32,
    h: i32,
    parent: HWND,
    data: *const core::ffi::c_void,
) -> HWND {
    let style =
        WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | if parent.is_null() { WS_MINIMIZEBOX } else { 0 };
    window_with_style(class, title, w, h, parent, data, style)
}
pub unsafe fn resizable_window(
    class: &str,
    title: &str,
    w: i32,
    h: i32,
    data: *const core::ffi::c_void,
) -> HWND {
    owned_resizable_window(class, title, w, h, null_mut(), data)
}
pub unsafe fn owned_resizable_window(
    class: &str,
    title: &str,
    w: i32,
    h: i32,
    owner: HWND,
    data: *const core::ffi::c_void,
) -> HWND {
    window_with_style(
        class,
        title,
        w,
        h,
        owner,
        data,
        WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
    )
}
unsafe fn window_with_style(
    class: &str,
    title: &str,
    w: i32,
    h: i32,
    parent: HWND,
    data: *const core::ffi::c_void,
    style: u32,
) -> HWND {
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: w,
        bottom: h,
    };
    AdjustWindowRectEx(&mut rect, style, 0, 0);
    let hwnd = CreateWindowExW(
        0,
        wide(class).as_ptr(),
        wide(title).as_ptr(),
        style,
        CW_USEDEFAULT,
        CW_USEDEFAULT,
        rect.right - rect.left,
        rect.bottom - rect.top,
        parent,
        null_mut(),
        GetModuleHandleW(null()),
        data,
    );
    if !hwnd.is_null() {
        SendMessageW(
            hwnd,
            WM_SETICON,
            ICON_BIG as usize,
            application_icon(false) as isize,
        );
        SendMessageW(
            hwnd,
            WM_SETICON,
            ICON_SMALL as usize,
            application_icon(true) as isize,
        );
    }
    hwnd
}
pub unsafe fn pump(hwnd: HWND) {
    pump_with_filter(hwnd, |_| false);
}
pub unsafe fn pump_with_filter(hwnd: HWND, mut filter: impl FnMut(&MSG) -> bool) {
    pump_impl(hwnd, true, &mut filter);
}
pub unsafe fn pump_hidden(hwnd: HWND) {
    pump_impl(hwnd, false, |_| false);
}
unsafe fn pump_impl(hwnd: HWND, show: bool, mut filter: impl FnMut(&MSG) -> bool) {
    if show {
        ShowWindow(hwnd, SW_SHOWNORMAL);
    }
    UpdateWindow(hwnd);
    let mut message: MSG = std::mem::zeroed();
    while IsWindow(hwnd) != 0 {
        let result = GetMessageW(&mut message, null_mut(), 0, 0);
        if result <= 0 {
            break;
        }
        if !filter(&message) && IsDialogMessageW(hwnd, &message) == 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}
pub fn open_logs(spec: &AppSpec) {
    let path = spec.dir.join("Logs");
    let _ = std::fs::create_dir_all(&path);
    unsafe {
        ShellExecuteW(
            null_mut(),
            wide("open").as_ptr(),
            wide(path).as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        );
    }
}
