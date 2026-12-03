use std::ptr::null;
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::*};
use windows_sys::Win32::{
    Graphics::Dwm::DwmSetWindowAttribute,
    UI::{Controls::*, Shell::*, WindowsAndMessaging::*},
};

pub const TITLE: &str = "EZ_VNC-Viewer";
pub const BACKGROUND: COLORREF = 0x001a1411;
pub const SURFACE: COLORREF = 0x00241c17;
pub const SIDEBAR: COLORREF = 0x001f1814;
pub const INPUT: COLORREF = 0x002e241e;
pub const BORDER: COLORREF = 0x00473a30;
pub const TEXT: COLORREF = 0x00efe7e1;
pub const MUTED: COLORREF = 0x00a59588;
pub const ACCENT: COLORREF = 0x00e98b3f;
pub const SELECTED: COLORREF = 0x00623f23;
pub unsafe fn window(hwnd: HWND) {
    let enabled = 1i32;
    if DwmSetWindowAttribute(hwnd, 20, &enabled as *const _ as _, 4) < 0 {
        DwmSetWindowAttribute(hwnd, 19, &enabled as *const _ as _, 4);
    }
    for (attribute, value) in [(33, 1u32), (35, SURFACE), (36, TEXT), (34, BORDER)] {
        DwmSetWindowAttribute(hwnd, attribute, &value as *const _ as _, 4);
    }
}

struct MenuItem {
    text: String,
    separator: bool,
}
const MENU_TAG: usize = 0x564e4344;
pub unsafe fn dark_menu(menu: HMENU) {
    let info = MENUINFO {
        cbSize: std::mem::size_of::<MENUINFO>() as u32,
        fMask: MIM_BACKGROUND | MIM_MENUDATA,
        hbrBack: CreateSolidBrush(SURFACE),
        dwMenuData: MENU_TAG,
        ..std::mem::zeroed()
    };
    SetMenuInfo(menu, &info);
    for index in 0..GetMenuItemCount(menu) {
        let mut text = [0u16; 256];
        let mut item = MENUITEMINFOW {
            cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
            fMask: MIIM_FTYPE | MIIM_STRING,
            dwTypeData: text.as_mut_ptr(),
            cch: 255,
            ..std::mem::zeroed()
        };
        GetMenuItemInfoW(menu, index as u32, 1, &mut item);
        let separator = item.fType & MFT_SEPARATOR != 0;
        let data = Box::new(MenuItem {
            text: String::from_utf16_lossy(&text[..item.cch as usize]),
            separator,
        });
        item.fMask = MIIM_FTYPE | MIIM_DATA;
        item.fType |= MFT_OWNERDRAW;
        item.dwItemData = Box::into_raw(data) as usize;
        if SetMenuItemInfoW(menu, index as u32, 1, &item) == 0 {
            drop(Box::from_raw(item.dwItemData as *mut MenuItem));
        }
    }
}
pub unsafe fn destroy_menu(menu: HMENU) {
    let mut info = MENUINFO {
        cbSize: std::mem::size_of::<MENUINFO>() as u32,
        fMask: MIM_BACKGROUND | MIM_MENUDATA,
        ..std::mem::zeroed()
    };
    GetMenuInfo(menu, &mut info);
    if info.dwMenuData == MENU_TAG {
        for index in 0..GetMenuItemCount(menu) {
            let mut item = MENUITEMINFOW {
                cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
                fMask: MIIM_DATA,
                ..std::mem::zeroed()
            };
            if GetMenuItemInfoW(menu, index as u32, 1, &mut item) != 0 && item.dwItemData != 0 {
                drop(Box::from_raw(item.dwItemData as *mut MenuItem));
            }
        }
        DestroyMenu(menu);
        DeleteObject(info.hbrBack);
    } else {
        DestroyMenu(menu);
    }
}
pub unsafe fn measure_menu(hwnd: HWND, item: &mut MEASUREITEMSTRUCT, font: HFONT, dpi: u32) {
    if item.itemData == 0 {
        return;
    }
    let data = &*(item.itemData as *const MenuItem);
    let dc = GetDC(hwnd);
    let old = SelectObject(dc, font);
    let text = crate::app::wide(&data.text.replace('\t', "        "));
    let mut size: SIZE = std::mem::zeroed();
    GetTextExtentPoint32W(dc, text.as_ptr(), text.len() as i32 - 1, &mut size);
    SelectObject(dc, old);
    ReleaseDC(hwnd, dc);
    item.itemWidth = (size.cx + px(48, dpi)).max(px(180, dpi)) as u32;
    item.itemHeight = px(if data.separator { 8 } else { 34 }, dpi) as u32;
}
pub unsafe fn draw_menu(item: &DRAWITEMSTRUCT, font: HFONT, dpi: u32) {
    if item.itemData == 0 {
        return;
    }
    let data = &*(item.itemData as *const MenuItem);
    let dc = item.hDC;
    let saved = SaveDC(dc);
    let selected = item.itemState & ODS_SELECTED != 0;
    fill(dc, &item.rcItem, if selected { SELECTED } else { SURFACE });
    if data.separator {
        let y = (item.rcItem.top + item.rcItem.bottom) / 2;
        fill(
            dc,
            &RECT {
                left: item.rcItem.left + px(10, dpi),
                right: item.rcItem.right - px(10, dpi),
                top: y,
                bottom: y + 1,
            },
            BORDER,
        );
    } else {
        let mut parts = data.text.splitn(2, '\t');
        let text = crate::app::wide(parts.next().unwrap_or(""));
        let shortcut = crate::app::wide(parts.next().unwrap_or(""));
        SetBkMode(dc, TRANSPARENT as i32);
        SelectObject(dc, font);
        SetTextColor(
            dc,
            if item.itemState & ODS_DISABLED != 0 {
                MUTED
            } else {
                TEXT
            },
        );
        let mut rect = inset(item.rcItem, px(14, dpi), 0);
        DrawTextW(
            dc,
            text.as_ptr(),
            -1,
            &mut rect,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        SetTextColor(dc, MUTED);
        DrawTextW(
            dc,
            shortcut.as_ptr(),
            -1,
            &mut rect,
            DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
    }
    RestoreDC(dc, saved);
}

struct DialogTheme {
    font: HFONT,
    background: HBRUSH,
    input: HBRUSH,
}
pub unsafe fn dialog(hwnd: HWND, font: HFONT) {
    window(hwnd);
    let data = Box::new(DialogTheme {
        font,
        background: CreateSolidBrush(BACKGROUND),
        input: CreateSolidBrush(INPUT),
    });
    SetWindowSubclass(hwnd, Some(dialog_proc), 99, Box::into_raw(data) as usize);
}
pub unsafe fn children(hwnd: HWND) {
    EnumChildWindows(hwnd, Some(theme_child), 0);
}
unsafe extern "system" fn theme_child(hwnd: HWND, _: LPARAM) -> BOOL {
    let mut name = [0u16; 64];
    let count = GetClassNameW(hwnd, name.as_mut_ptr(), 64);
    let name = String::from_utf16_lossy(&name[..count as usize]);
    SetWindowTheme(
        hwnd,
        crate::app::wide(if name == "ComboBox" {
            "DarkMode_CFD"
        } else {
            "DarkMode_Explorer"
        })
        .as_ptr(),
        null(),
    );
    if name == "Button" {
        let value = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        SetWindowLongPtrW(
            hwnd,
            GWL_STYLE,
            ((value & !BS_TYPEMASK as u32) | BS_OWNERDRAW as u32) as isize,
        );
    } else if name == "ComboBox" {
        SetWindowSubclass(hwnd, Some(combo_proc), 55, 0);
    }
    1
}
unsafe extern "system" fn combo_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    if matches!(msg, WM_PAINT | WM_PRINT | WM_PRINTCLIENT) {
        let result = DefSubclassProc(hwnd, msg, w, l);
        let selection = SendMessageW(hwnd, CB_GETCURSEL, 0, 0);
        let length = SendMessageW(hwnd, CB_GETLBTEXTLEN, selection as usize, 0);
        if selection >= 0 && (0..4096).contains(&length) {
            let mut text = vec![0u16; length as usize + 1];
            SendMessageW(
                hwnd,
                CB_GETLBTEXT,
                selection as usize,
                text.as_mut_ptr() as isize,
            );
            let mut info = COMBOBOXINFO {
                cbSize: std::mem::size_of::<COMBOBOXINFO>() as u32,
                ..std::mem::zeroed()
            };
            if GetComboBoxInfo(hwnd, &mut info) != 0 {
                let dc = if msg == WM_PAINT {
                    GetDC(hwnd)
                } else {
                    w as HDC
                };
                if !dc.is_null() {
                    let saved = SaveDC(dc);
                    fill(dc, &info.rcItem, INPUT);
                    SetBkMode(dc, TRANSPARENT as i32);
                    SetTextColor(dc, TEXT);
                    SelectObject(dc, SendMessageW(hwnd, WM_GETFONT, 0, 0) as HFONT);
                    let mut rect = inset(info.rcItem, 4, 0);
                    DrawTextW(
                        dc,
                        text.as_ptr(),
                        -1,
                        &mut rect,
                        DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
                    );
                    RestoreDC(dc, saved);
                    if msg == WM_PAINT {
                        ReleaseDC(hwnd, dc);
                    }
                }
            }
        }
        return result;
    }
    if msg == WM_NCDESTROY {
        RemoveWindowSubclass(hwnd, Some(combo_proc), id);
    }
    DefSubclassProc(hwnd, msg, w, l)
}
unsafe extern "system" fn dialog_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    reference: usize,
) -> LRESULT {
    let data = &*(reference as *const DialogTheme);
    match msg {
        WM_ERASEBKGND | WM_PRINTCLIENT => {
            let mut rect: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rect);
            FillRect(w as HDC, &rect, data.background);
            return 1;
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX | WM_CTLCOLORBTN => {
            let input = msg == WM_CTLCOLOREDIT || msg == WM_CTLCOLORLISTBOX;
            SetTextColor(w as HDC, TEXT);
            SetBkColor(w as HDC, if input { INPUT } else { BACKGROUND });
            return if input { data.input } else { data.background } as isize;
        }
        WM_MEASUREITEM => {
            let item = &mut *(l as *mut MEASUREITEMSTRUCT);
            if item.CtlType == ODT_COMBOBOX {
                item.itemHeight = 26;
                return 1;
            }
        }
        WM_DRAWITEM => {
            let item = &*(l as *const DRAWITEMSTRUCT);
            if item.CtlType == ODT_BUTTON {
                let mut text = [0u16; 128];
                let length = GetWindowTextW(item.hwndItem, text.as_mut_ptr(), 128);
                button(
                    item.hDC,
                    &item.rcItem,
                    &String::from_utf16_lossy(&text[..length as usize]),
                    data.font,
                    96,
                    item.CtlID == 1,
                    false,
                    item.itemState & ODS_SELECTED != 0,
                    item.itemState & ODS_FOCUS != 0,
                    item.itemState & ODS_DISABLED != 0,
                );
                return 1;
            }
            if item.CtlType == ODT_COMBOBOX {
                fill(
                    item.hDC,
                    &item.rcItem,
                    if item.itemState & ODS_SELECTED != 0 {
                        SELECTED
                    } else {
                        INPUT
                    },
                );
                if item.itemID != u32::MAX {
                    let length =
                        SendMessageW(item.hwndItem, CB_GETLBTEXTLEN, item.itemID as usize, 0);
                    if (0..4096).contains(&length) {
                        let mut text = vec![0u16; length as usize + 1];
                        SendMessageW(
                            item.hwndItem,
                            CB_GETLBTEXT,
                            item.itemID as usize,
                            text.as_mut_ptr() as isize,
                        );
                        let saved = SaveDC(item.hDC);
                        SetBkMode(item.hDC, TRANSPARENT as i32);
                        SetTextColor(item.hDC, TEXT);
                        SelectObject(item.hDC, data.font);
                        let mut rect = inset(item.rcItem, 6, 0);
                        DrawTextW(
                            item.hDC,
                            text.as_ptr(),
                            -1,
                            &mut rect,
                            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                        );
                        RestoreDC(item.hDC, saved);
                    }
                }
                return 1;
            }
        }
        WM_NCDESTROY => {
            RemoveWindowSubclass(hwnd, Some(dialog_proc), id);
            let data = Box::from_raw(reference as *mut DialogTheme);
            DeleteObject(data.background);
            DeleteObject(data.input);
        }
        _ => {}
    }
    DefSubclassProc(hwnd, msg, w, l)
}
pub fn px(value: i32, dpi: u32) -> i32 {
    ((value as i64 * dpi as i64 + 48) / 96) as i32
}
pub struct Layout {
    pub buttons: [RECT; 6],
    pub search_frame: RECT,
    pub search: RECT,
    pub tree_frame: RECT,
    pub tree: RECT,
    pub gallery_frame: RECT,
    pub gallery: RECT,
    pub header_bottom: i32,
}
pub struct TileLayout {
    pub card: RECT,
    pub focus: RECT,
    pub image: RECT,
    pub label: RECT,
}
pub fn tile_layout(bounds: RECT, icon: RECT, width: i32, height: i32, dpi: u32) -> TileLayout {
    let card = inset(bounds, px(6, dpi), 0);
    let focus = inset(card, 1, 1);
    let left = (icon.left + icon.right - width) / 2;
    // Keep the full image inside the one-pixel focus stroke. Native label
    // space supplies the extra room; do not shift the frame over the bitmap.
    let top = icon.top.max(focus.top + 1);
    let image = RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    };
    let label = RECT {
        left: focus.left + px(4, dpi),
        right: focus.right - px(4, dpi),
        top: (icon.bottom + px(4, dpi)).max(image.bottom + 2),
        bottom: focus.bottom - 1,
    };
    TileLayout {
        card,
        focus,
        image,
        label,
    }
}
fn inset(mut r: RECT, x: i32, y: i32) -> RECT {
    r.left += x;
    r.top += y;
    r.right -= x;
    r.bottom -= y;
    r
}
impl Layout {
    pub fn new(width: i32, height: i32, dpi: u32) -> Self {
        let p = |n| px(n, dpi);
        let mut x = p(8);
        let buttons = [64, 60, 60, 76, 100, 60].map(|w| {
            let r = RECT {
                left: x,
                top: p(8),
                right: x + p(w),
                bottom: p(44),
            };
            x = r.right + p(6);
            r
        });
        let search_frame = RECT {
            left: x + p(6),
            top: p(8),
            right: width - p(8),
            bottom: p(44),
        };
        let tree_frame = RECT {
            left: 0,
            top: p(52),
            right: p(192),
            bottom: height,
        };
        let gallery_frame = RECT {
            left: p(192),
            top: p(52),
            right: width,
            bottom: height,
        };
        Self {
            buttons,
            search: inset(search_frame, p(10), p(7)),
            search_frame,
            tree: RECT {
                right: tree_frame.right - 1,
                ..tree_frame
            },
            tree_frame,
            gallery: inset(gallery_frame, 0, p(12)),
            gallery_frame,
            header_bottom: p(52),
        }
    }
}
pub unsafe fn fill(dc: HDC, rect: &RECT, color: COLORREF) {
    let brush = CreateSolidBrush(color);
    FillRect(dc, rect, brush);
    DeleteObject(brush);
}
unsafe fn panel(dc: HDC, rect: &RECT, color: COLORREF, border: COLORREF) {
    let pen = CreatePen(PS_SOLID, 1, border);
    let brush = CreateSolidBrush(color);
    let old_pen = SelectObject(dc, pen);
    let old_brush = SelectObject(dc, brush);
    Rectangle(dc, rect.left, rect.top, rect.right, rect.bottom);
    SelectObject(dc, old_pen);
    SelectObject(dc, old_brush);
    DeleteObject(pen);
    DeleteObject(brush);
}
pub unsafe fn background(dc: HDC, client: &RECT, layout: &Layout, _dpi: u32, search_focus: bool) {
    fill(dc, client, BACKGROUND);
    fill(
        dc,
        &RECT {
            left: 0,
            top: 0,
            right: client.right,
            bottom: layout.header_bottom,
        },
        SURFACE,
    );
    fill(
        dc,
        &RECT {
            left: 0,
            top: layout.header_bottom - 1,
            right: client.right,
            bottom: layout.header_bottom,
        },
        BORDER,
    );
    fill(dc, &layout.tree_frame, SIDEBAR);
    fill(dc, &layout.gallery_frame, SURFACE);
    fill(
        dc,
        &RECT {
            left: layout.tree_frame.right - 1,
            ..layout.tree_frame
        },
        BORDER,
    );
    panel(
        dc,
        &layout.search_frame,
        INPUT,
        if search_focus { ACCENT } else { BORDER },
    );
}
pub unsafe fn button(
    dc: HDC,
    rect: &RECT,
    text: &str,
    font: HFONT,
    dpi: u32,
    primary: bool,
    hover: bool,
    pressed: bool,
    focused: bool,
    disabled: bool,
) {
    let saved = SaveDC(dc);
    fill(dc, rect, SURFACE);
    let color = if disabled {
        SURFACE
    } else if primary {
        if pressed {
            0x009b521d
        } else if hover {
            0x00db7a34
        } else {
            ACCENT
        }
    } else if pressed {
        0x0048372c
    } else if hover {
        0x00372b23
    } else {
        SURFACE
    };
    panel(
        dc,
        rect,
        color,
        if primary && !disabled { color } else { BORDER },
    );
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, if disabled { 0x0079685a } else { TEXT });
    SelectObject(dc, font);
    let mut bounds = *rect;
    DrawTextW(
        dc,
        crate::app::wide(text).as_ptr(),
        -1,
        &mut bounds,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
    if focused {
        let r = inset(*rect, px(4, dpi), px(4, dpi));
        DrawFocusRect(dc, &r);
    }
    RestoreDC(dc, saved);
}

#[cfg(test)]
pub unsafe fn menu_preview(menu: HMENU) {
    let Some(folder) = std::env::var_os("VNC_MANAGER_RENDER_DIR") else {
        return;
    };
    let folder = std::path::PathBuf::from(folder);
    std::fs::create_dir_all(&folder).unwrap();
    let font = crate::native_ui::font_named(17, false, "Microsoft JhengHei UI");
    let mut rows = Vec::new();
    let mut width = 0;
    let mut height = 0;
    for index in 0..GetMenuItemCount(menu) {
        let mut item = MENUITEMINFOW {
            cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
            fMask: MIIM_DATA | MIIM_STATE,
            ..std::mem::zeroed()
        };
        GetMenuItemInfoW(menu, index as u32, 1, &mut item);
        let mut measure = MEASUREITEMSTRUCT {
            CtlType: ODT_MENU,
            itemData: item.dwItemData,
            ..std::mem::zeroed()
        };
        measure_menu(std::ptr::null_mut(), &mut measure, font, 96);
        width = width.max(measure.itemWidth as i32);
        height += measure.itemHeight as i32;
        rows.push((item, measure.itemHeight as i32));
    }
    let mut info: BITMAPINFO = std::mem::zeroed();
    info.bmiHeader = BITMAPINFOHEADER {
        biSize: 40,
        biWidth: width,
        biHeight: -height,
        biPlanes: 1,
        biBitCount: 32,
        ..std::mem::zeroed()
    };
    let mut pixels = std::ptr::null_mut();
    let bitmap = CreateDIBSection(
        std::ptr::null_mut(),
        &info,
        DIB_RGB_COLORS,
        &mut pixels,
        std::ptr::null_mut(),
        0,
    );
    assert!(!bitmap.is_null());
    let dc = CreateCompatibleDC(std::ptr::null_mut());
    let old = SelectObject(dc, bitmap);
    let mut top = 0;
    for (index, (item, row_height)) in rows.into_iter().enumerate() {
        let draw = DRAWITEMSTRUCT {
            CtlType: ODT_MENU,
            itemData: item.dwItemData,
            hDC: dc,
            rcItem: RECT {
                left: 0,
                top,
                right: width,
                bottom: top + row_height,
            },
            itemState: if item.fState & MFS_DISABLED != 0 {
                ODS_DISABLED
            } else if index == 5 {
                ODS_SELECTED
            } else {
                0
            },
            ..std::mem::zeroed()
        };
        draw_menu(&draw, font, 96);
        top += row_height;
    }
    GdiFlush();
    let size = (width * height * 4) as usize;
    let mut bytes = b"BM".to_vec();
    bytes.extend((54 + size as u32).to_le_bytes());
    bytes.extend([0; 4]);
    bytes.extend(54u32.to_le_bytes());
    bytes.extend(std::slice::from_raw_parts(
        &info.bmiHeader as *const _ as *const u8,
        40,
    ));
    bytes.extend(std::slice::from_raw_parts(pixels as *const u8, size));
    std::fs::write(folder.join("context-menu.bmp"), bytes).unwrap();
    SelectObject(dc, old);
    DeleteDC(dc);
    DeleteObject(bitmap);
    DeleteObject(font);
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn responsive_controls_fit_narrow_wide_and_scaled_windows() {
        for dpi in [96, 144, 192] {
            for width in [720, 1100, 1450] {
                let l = Layout::new(px(width, dpi), px(580, dpi), dpi);
                assert_eq!(l.search_frame.left - l.buttons[5].right, px(12, dpi));
                for buttons in l.buttons.windows(2) {
                    assert_eq!(buttons[1].left - buttons[0].right, px(6, dpi));
                }
                assert!(l.search.right - l.search.left >= px(180, dpi));
                assert_eq!(l.tree_frame.right, l.gallery_frame.left);
                assert_eq!(l.tree_frame.top, l.header_bottom);
                assert_eq!(l.gallery_frame.top, l.header_bottom);
                assert_eq!(l.tree_frame.left, 0);
                assert_eq!(l.gallery_frame.right, px(width, dpi));
                assert_eq!(l.gallery_frame.bottom, px(580, dpi));
                assert_eq!(l.gallery.top - l.gallery_frame.top, px(12, dpi));
                assert_eq!(l.gallery_frame.bottom - l.gallery.bottom, px(12, dpi));
                assert!(l.gallery.right - l.gallery.left >= px(264, dpi));
                assert!(l.gallery.bottom > l.gallery.top + px(174, dpi));
                for y in [0, -53] {
                    let bounds = RECT {
                        left: 0,
                        top: y,
                        right: px(280, dpi),
                        bottom: y + px(163, dpi),
                    };
                    let icon = RECT {
                        bottom: y + px(135, dpi),
                        ..bounds
                    };
                    let tile = tile_layout(bounds, icon, px(240, dpi), px(135, dpi), dpi);
                    assert!(
                        tile.image.left > tile.focus.left && tile.image.right < tile.focus.right
                    );
                    assert!(
                        tile.image.top > tile.focus.top && tile.image.bottom < tile.focus.bottom
                    );
                    assert!(
                        tile.label.top >= tile.image.bottom
                            && tile.label.bottom <= tile.focus.bottom
                    );
                }
            }
        }
    }
}
