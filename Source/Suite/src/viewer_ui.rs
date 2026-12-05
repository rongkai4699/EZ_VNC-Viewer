use crate::language::t;
use crate::{
    account_details_ui,
    app::*,
    book::{self, Entry},
    entry_ui, group_ui, language, manager_style as style, native_ui as ui,
    profile_clipboard::Clipboard,
    quick_connect, security, sso, thumbnails, transfer_ui,
    viewer_launch::{self, Event as LaunchEvent},
};
use std::{
    collections::{HashMap, HashSet},
    os::windows::process::CommandExt,
    ptr::null_mut,
    sync::mpsc,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    UI::{Controls::*, HiDpi::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
};
const ADD: usize = 101;
const EDIT: usize = 102;
const DELETE: usize = 103;
const CONNECT: usize = 104;
const SEARCH: usize = 105;
const LOG: usize = 106;
const CUT: usize = 107;
const COPY: usize = 108;
const PASTE: usize = 109;
const QUICK_CONNECT: usize = 110;
const ACCOUNT: usize = 111;
const SIGN_OUT: usize = 112;
const ABOUT: usize = 113;
const CLEAR_SEARCH: usize = 114;
const GROUP_ADD: usize = 301;
const GROUP_EDIT: usize = 302;
const GROUP_DELETE: usize = 303;
const SHOW_ALL: usize = 304;
const IMPORT: usize = 305;
const EXPORT: usize = 306;
const REFRESH: u32 = WM_APP + 20;
const DRAG_TIMER: usize = 2;
struct DragState {
    ids: Vec<String>,
    target: Option<String>,
}
struct Form {
    spec: AppSpec,
    font: HFONT,
    dpi: u32,
    surface: HBRUSH,
    buttons: [HWND; 6],
    account: HWND,
    login_user: Option<sso::UserInfo>,
    account_panel: Option<Box<account_details_ui::Panel>>,
    sso: Option<sso::Client>,
    sso_pending: bool,
    list: HWND,
    search: HWND,
    clear_search: HWND,
    language_selector: HWND,
    about: HWND,
    entries: Vec<Entry>,
    images: HIMAGELIST,
    stamps: Vec<Option<u64>>,
    previews: crate::gallery_cache::Cache,
    rendered_cut: Vec<String>,
    tree: HWND,
    tree_root: HTREEITEM,
    tree_groups: Vec<String>,
    tree_choices: Vec<book::GroupChoice>,
    tree_items: Vec<HTREEITEM>,
    tree_search_expansion: Option<HashSet<String>>,
    group: String,
    show_all: bool,
    syncing_tree: bool,
    drag: Option<DragState>,
    clipboard: Clipboard,
    transfer: Option<transfer_ui::Job>,
    log_window: Option<crate::viewer_log::Window>,
    launch_sender: mpsc::Sender<(usize, LaunchEvent)>,
    launch_updates: mpsc::Receiver<(usize, LaunchEvent)>,
    launches: HashMap<usize, viewer_launch::Window>,
    next_launch: usize,
}
impl Form {
    fn new(spec: AppSpec) -> Box<Self> {
        let previews = crate::gallery_cache::Cache::new(spec.dir.clone());
        let show_all = crate::viewer_preferences::show_all(&spec.dir).unwrap_or_else(|error| {
            spec.log(&format!("Display preferences: {error}"));
            true
        });
        let (launch_sender, launch_updates) = mpsc::channel();
        Box::new(Self {
            spec,
            font: null_mut(),
            dpi: 96,
            surface: null_mut(),
            buttons: [null_mut(); 6],
            account: null_mut(),
            login_user: None,
            account_panel: None,
            sso: None,
            sso_pending: false,
            list: null_mut(),
            search: null_mut(),
            clear_search: null_mut(),
            language_selector: null_mut(),
            about: null_mut(),
            entries: Vec::new(),
            images: 0,
            stamps: Vec::new(),
            previews,
            rendered_cut: Vec::new(),
            tree: null_mut(),
            tree_root: 0,
            tree_groups: Vec::new(),
            tree_choices: Vec::new(),
            tree_items: Vec::new(),
            tree_search_expansion: None,
            group: String::new(),
            show_all,
            syncing_tree: false,
            drag: None,
            clipboard: Clipboard::default(),
            transfer: None,
            log_window: None,
            launch_sender,
            launch_updates,
            launches: HashMap::new(),
            next_launch: 0,
        })
    }
    fn new_entry(&self) -> Entry {
        Entry {
            id: security::random_key()[..16].into(),
            name: String::new(),
            host: String::new(),
            port: 5900,
            group: self.group.clone(),
            proxy_port: 5901,
            ..Entry::default()
        }
    }
}
impl Drop for Form {
    fn drop(&mut self) {
        unsafe {
            if self.images != 0 {
                ImageList_Destroy(self.images);
            }
            for object in [self.font, self.surface] {
                if !object.is_null() {
                    DeleteObject(object);
                }
            }
        }
    }
}
const HEADER_RIGHT_WIDTH: i32 = 208;
const ACCOUNT_WIDTH: i32 = 150;

fn minimum_width() -> i32 {
    800 + if is_ad_viewer() { ACCOUNT_WIDTH } else { 0 }
}

fn manager_layout(width: i32, height: i32, dpi: u32) -> style::Layout {
    let mut layout = style::Layout::new(width, height, dpi);
    layout.search_frame.right -= style::px(HEADER_RIGHT_WIDTH, dpi);
    layout.search.right -= style::px(HEADER_RIGHT_WIDTH, dpi);
    if is_ad_viewer() {
        let space = style::px(ACCOUNT_WIDTH, dpi);
        layout.search_frame.right -= space;
        layout.search.right -= space;
    }
    layout
}

unsafe fn account_caption(f: &Form) {
    ui::set(
        f.account,
        f.login_user
            .as_ref()
            .map(|user| user.name.as_str())
            .unwrap_or(if f.sso_pending {
                t("登入中…", "Signing in…")
            } else {
                t("登入", "Sign in")
            }),
    );
    InvalidateRect(f.account, std::ptr::null(), 1);
}

unsafe fn sign_out(f: &mut Form) {
    close_account_panel(f);
    if let Some(client) = &f.sso {
        client.logout();
    }
    f.login_user = None;
    f.sso_pending = false;
    account_caption(f);
}

unsafe fn close_account_panel(f: &mut Form) {
    if let Some(panel) = f.account_panel.take() {
        drop(panel);
        SetFocus(f.account);
    }
}

unsafe fn poll_sso(f: &mut Form) {
    let events = f
        .sso
        .as_ref()
        .map(|client| client.poll())
        .unwrap_or_default();
    for event in events {
        f.sso_pending = false;
        match event {
            sso::Event::SignedIn(user) => {
                f.login_user = Some(user);
                f.spec.log("SSO: company account verified");
            }
            sso::Event::ManualRequired => {
                close_account_panel(f);
                f.login_user = None;
                f.spec
                    .log("SSO: sign-in or renewal timed out; manual sign-in available");
            }
            sso::Event::Unavailable => {
                close_account_panel(f);
                f.login_user = None;
                f.spec.log(
                    "SSO: login component unavailable; check inxssov4.js and WebView2 Runtime",
                );
            }
        }
        account_caption(f);
    }
}

unsafe fn place(hwnd: HWND, rect: &RECT) {
    MoveWindow(
        hwnd,
        rect.left,
        rect.top,
        (rect.right - rect.left).max(1),
        (rect.bottom - rect.top).max(1),
        1,
    );
}
unsafe fn layout(hwnd: HWND, f: &Form) {
    let mut client: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut client);
    layout_client(hwnd, f, client.right, client.bottom);
}

unsafe fn layout_search(f: &Form, layout: &style::Layout) {
    let px = |n| style::px(n, f.dpi);
    let clear = RECT {
        left: layout.search_frame.right - px(29),
        right: layout.search_frame.right - px(4),
        top: layout.search_frame.top + px(3),
        bottom: layout.search_frame.bottom - px(3),
    };
    let has_text = GetWindowTextLengthW(f.search) != 0;
    let mut edit = layout.search;
    if has_text {
        edit.right = clear.left - px(3);
    }
    place(f.search, &edit);
    place(f.clear_search, &clear);
    ShowWindow(f.clear_search, if has_text { SW_SHOWNA } else { SW_HIDE });
}

unsafe fn layout_client(hwnd: HWND, f: &Form, width: i32, height: i32) {
    if f.list.is_null() {
        return;
    }
    let l = manager_layout(width, height, f.dpi);
    for (button, rect) in f.buttons.iter().zip(&l.buttons) {
        place(*button, rect);
    }
    layout_search(f, &l);
    let p = |n| style::px(n, f.dpi);
    MoveWindow(
        f.language_selector,
        width - p(HEADER_RIGHT_WIDTH),
        p(8),
        p(124),
        p(136),
        1,
    );
    MoveWindow(f.about, width - p(80), p(8), p(72), p(36), 1);
    place(f.tree, &l.tree);
    place(f.list, &l.gallery);
    if !f.account.is_null() {
        place(
            f.account,
            &RECT {
                left: l.search_frame.right + style::px(6, f.dpi),
                right: width - p(HEADER_RIGHT_WIDTH + 6),
                top: l.search_frame.top,
                bottom: l.search_frame.bottom,
            },
        );
    }
    // Auto-arrange uses the current client width, retaining item order and selection.
    SendMessageW(f.list, LVM_ARRANGE, LVA_ALIGNTOP as usize, 0);
    if let Some(panel) = &f.account_panel {
        panel.resize();
    }
    InvalidateRect(hwnd, std::ptr::null(), 0);
}
unsafe fn paint(hwnd: HWND, f: &Form, dc: HDC) {
    let mut client: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut client);
    let l = manager_layout(client.right, client.bottom, f.dpi);
    style::background(dc, &client, &l, f.dpi, GetFocus() == f.search);
}
unsafe extern "system" fn button_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    match msg {
        WM_MOUSEMOVE => {
            let mut track = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            TrackMouseEvent(&mut track);
            InvalidateRect(hwnd, std::ptr::null(), 0);
        }
        WM_MOUSELEAVE | WM_SETFOCUS | WM_KILLFOCUS | WM_ENABLE => {
            InvalidateRect(hwnd, std::ptr::null(), 0);
        }
        WM_NCDESTROY => {
            RemoveWindowSubclass(hwnd, Some(button_proc), id);
        }
        _ => {}
    }
    DefSubclassProc(hwnd, msg, w, l)
}
unsafe fn gallery_bitmap(f: &Form, bytes: Option<&[u8]>) -> Result<HBITMAP, String> {
    let bitmap = match bytes {
        Some(bytes) => thumbnails::from_bytes(bytes)?,
        None => thumbnails::placeholder()?,
    };
    if f.dpi == 96 {
        return Ok(bitmap);
    }
    let scaled = CopyImage(
        bitmap,
        IMAGE_BITMAP,
        style::px(thumbnails::WIDTH, f.dpi),
        style::px(thumbnails::HEIGHT, f.dpi),
        LR_CREATEDIBSECTION,
    );
    DeleteObject(bitmap);
    if scaled.is_null() {
        Err(win_error("Scale gallery image"))
    } else {
        Ok(scaled)
    }
}
unsafe fn insert_group(tree: HWND, parent: HTREEITEM, name: &str, index: usize) -> HTREEITEM {
    let mut text = wide(name);
    let item = TVITEMW {
        mask: TVIF_TEXT | TVIF_PARAM | TVIF_STATE,
        pszText: text.as_mut_ptr(),
        lParam: index as isize,
        stateMask: TVIS_BOLD,
        state: if index == 0 { TVIS_BOLD } else { 0 },
        ..std::mem::zeroed()
    };
    let insert = TVINSERTSTRUCTW {
        hParent: parent,
        hInsertAfter: TVI_LAST,
        Anonymous: TVINSERTSTRUCTW_0 { item },
    };
    SendMessageW(tree, TVM_INSERTITEMW, 0, &insert as *const _ as isize)
}
unsafe fn expanded_groups(f: &Form) -> HashSet<String> {
    f.tree_groups
        .iter()
        .zip(&f.tree_items)
        .filter(|(_, item)| {
            SendMessageW(
                f.tree,
                TVM_GETITEMSTATE,
                **item as usize,
                TVIS_EXPANDED as isize,
            ) as u32 & TVIS_EXPANDED
                != 0
        })
        .map(|(id, _)| id.clone())
        .collect()
}

unsafe fn select_active_group(f: &mut Form) {
    // Keep the active group for operations such as import even while its row is hidden.
    let selected = if f.group.is_empty() {
        f.tree_root
    } else {
        f.tree_groups
            .iter()
            .zip(&f.tree_items)
            .find_map(|(id, &item)| (id == &f.group).then_some(item))
            .unwrap_or(0)
    };
    if SendMessageW(f.tree, TVM_GETNEXTITEM, TVGN_CARET as usize, 0) == selected {
        return;
    }
    let syncing = f.syncing_tree;
    f.syncing_tree = true;
    if selected != 0 {
        SendMessageW(f.tree, TVM_ENSUREVISIBLE, 0, selected);
    }
    SendMessageW(f.tree, TVM_SELECTITEM, TVGN_CARET as usize, selected);
    f.syncing_tree = syncing;
}

unsafe fn sync_groups(f: &mut Form, book: &book::Book, matches: Option<&[Entry]>) {
    let mut choices = book.group_choices();
    if !f.group.is_empty() && !choices.iter().any(|group| group.id == f.group) {
        f.group.clear();
    }
    let search_changed = matches.is_some() != f.tree_search_expansion.is_some();
    if let Some(entries) = matches {
        if search_changed {
            f.tree_search_expansion = Some(expanded_groups(f));
            f.group.clear();
        }
        let mut visible: HashSet<_> = entries.iter().map(|entry| entry.group.clone()).collect();
        // Choices are parent-first. A reverse pass propagates matches to every ancestor.
        for group in choices.iter().rev() {
            if visible.contains(&group.id) {
                visible.insert(group.parent.clone());
            }
        }
        choices.retain(|group| visible.contains(&group.id));
    }
    if f.tree_root != 0 && f.tree_choices == choices && !search_changed {
        if matches.is_some() {
            select_active_group(f);
        }
        return;
    }
    let expanded = if matches.is_some() {
        HashSet::new()
    } else {
        f.tree_search_expansion
            .take()
            .unwrap_or_else(|| expanded_groups(f))
    };
    f.syncing_tree = true;
    SendMessageW(f.tree, WM_SETREDRAW, 0, 0);
    SendMessageW(f.tree, TVM_DELETEITEM, 0, TVI_ROOT);
    f.tree_groups = choices.iter().map(|g| g.id.clone()).collect();
    f.tree_choices = choices;
    f.tree_items.clear();
    f.tree_root = insert_group(f.tree, TVI_ROOT, t(book::HOME, "Home"), 0);
    let mut handles = std::collections::HashMap::new();
    handles.insert(String::new(), f.tree_root);
    for (index, group) in f.tree_choices.iter().enumerate() {
        let parent = *handles.get(&group.parent).unwrap_or(&f.tree_root);
        let item = insert_group(f.tree, parent, &group.name, index + 1);
        handles.insert(group.id.clone(), item);
        f.tree_items.push(item);
    }
    for (id, item) in &handles {
        if matches.is_some() || id.is_empty() || expanded.contains(id) {
            SendMessageW(f.tree, TVM_EXPAND, TVE_EXPAND as usize, *item);
        }
    }
    select_active_group(f);
    SendMessageW(f.tree, WM_SETREDRAW, 1, 0);
    InvalidateRect(f.tree, std::ptr::null(), 0);
    f.syncing_tree = false;
}
// Resolve by the visible row's Y coordinate, including indentation and the
// empty space to its right. Space below the final row is deliberately excluded.
unsafe fn tree_row(tree: HWND, point: POINT) -> HTREEITEM {
    let mut client: RECT = std::mem::zeroed();
    GetClientRect(tree, &mut client);
    if PtInRect(&client, point) == 0 {
        return 0;
    }
    let mut item = SendMessageW(tree, TVM_GETNEXTITEM, TVGN_FIRSTVISIBLE as usize, 0);
    while item != 0 {
        let mut rect: RECT = std::mem::zeroed();
        (&mut rect as *mut _ as *mut HTREEITEM).write_unaligned(item);
        if SendMessageW(tree, TVM_GETITEMRECT, 0, &mut rect as *mut _ as isize) != 0 {
            if point.y >= rect.top && point.y < rect.bottom {
                return item;
            }
            if rect.top > client.bottom {
                break;
            }
        }
        item = SendMessageW(tree, TVM_GETNEXTITEM, TVGN_NEXTVISIBLE as usize, item);
    }
    0
}
unsafe fn create_group_menu(group: &str, can_paste: bool) -> HMENU {
    let menu = CreatePopupMenu();
    AppendMenuW(
        menu,
        MF_STRING,
        ADD,
        wide(t("新增連線", "New connection")).as_ptr(),
    );
    AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
    AppendMenuW(
        menu,
        MF_STRING,
        GROUP_ADD,
        wide(if group.is_empty() {
            t("新增群組", "New group")
        } else {
            t("新增子群組", "New subgroup")
        })
        .as_ptr(),
    );
    if !group.is_empty() {
        AppendMenuW(
            menu,
            MF_STRING,
            GROUP_EDIT,
            wide(t("編輯群組", "Edit group")).as_ptr(),
        );
        AppendMenuW(
            menu,
            MF_STRING,
            GROUP_DELETE,
            wide(t("刪除群組", "Delete group")).as_ptr(),
        );
    }
    AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
    AppendMenuW(
        menu,
        MF_STRING | if can_paste { MF_ENABLED } else { MF_GRAYED },
        PASTE,
        wide(t("貼上\tCtrl+V", "Paste\tCtrl+V")).as_ptr(),
    );
    AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
    AppendMenuW(
        menu,
        MF_STRING,
        IMPORT,
        wide(t("匯入連線…", "Import connections…")).as_ptr(),
    );
    AppendMenuW(
        menu,
        MF_STRING,
        EXPORT,
        wide(t("匯出連線…", "Export connections…")).as_ptr(),
    );
    style::dark_menu(menu);
    menu
}
unsafe fn group_menu(hwnd: HWND, f: &mut Form, point: POINT) {
    let menu = create_group_menu(&f.group, f.clipboard.available());
    if f.transfer.is_some() {
        for id in [IMPORT, EXPORT] {
            EnableMenuItem(menu, id as u32, MF_BYCOMMAND | MF_GRAYED);
        }
    }
    let id = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_RIGHTBUTTON,
        point.x,
        point.y,
        0,
        hwnd,
        std::ptr::null(),
    );
    style::destroy_menu(menu);
    if id != 0 {
        command(hwnd, f, id as usize);
    }
}
unsafe fn create_gallery_menu(count: usize, can_paste: bool) -> HMENU {
    let menu = CreatePopupMenu();
    for (id, label, enabled) in [
        (ADD, t("新增", "Add"), true),
        (EDIT, t("編輯", "Edit"), count == 1),
        (DELETE, t("刪除\tDelete", "Delete\tDelete"), count > 0),
    ] {
        AppendMenuW(
            menu,
            MF_STRING | if enabled { MF_ENABLED } else { MF_GRAYED },
            id,
            wide(label).as_ptr(),
        );
    }
    AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
    for (id, label, enabled) in [
        (CUT, t("剪下\tCtrl+X", "Cut\tCtrl+X"), count > 0),
        (COPY, t("複製\tCtrl+C", "Copy\tCtrl+C"), count > 0),
        (PASTE, t("貼上\tCtrl+V", "Paste\tCtrl+V"), can_paste),
    ] {
        AppendMenuW(
            menu,
            MF_STRING | if enabled { MF_ENABLED } else { MF_GRAYED },
            id,
            wide(label).as_ptr(),
        );
    }
    style::dark_menu(menu);
    menu
}
unsafe fn context_selection(f: &Form, screen: POINT) {
    let mut hit = LVHITTESTINFO {
        pt: screen,
        ..std::mem::zeroed()
    };
    ScreenToClient(f.list, &mut hit.pt);
    let index = SendMessageW(f.list, LVM_HITTEST, 0, &mut hit as *mut _ as isize);
    if index >= 0
        && (index as usize) < f.entries.len()
        && SendMessageW(
            f.list,
            LVM_GETITEMSTATE,
            index as usize,
            LVIS_SELECTED as isize,
        ) == 0
    {
        select_ids(f, &[f.entries[index as usize].id.clone()]);
    }
}
unsafe fn gallery_menu(hwnd: HWND, f: &mut Form, point: Option<POINT>) {
    let screen = if let Some(point) = point {
        context_selection(f, point);
        point
    } else {
        let mut point = POINT { x: 12, y: 12 };
        let focused = SendMessageW(f.list, LVM_GETNEXTITEM, usize::MAX, LVNI_FOCUSED as isize);
        if focused >= 0 {
            let mut rect = RECT {
                left: LVIR_LABEL as i32,
                ..std::mem::zeroed()
            };
            if SendMessageW(
                f.list,
                LVM_GETITEMRECT,
                focused as usize,
                &mut rect as *mut _ as isize,
            ) != 0
            {
                point = POINT {
                    x: rect.left + 8,
                    y: rect.bottom,
                };
            }
        }
        ClientToScreen(f.list, &mut point);
        point
    };
    let menu = create_gallery_menu(selected_ids(f).len(), f.clipboard.available());
    let id = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_RIGHTBUTTON,
        screen.x,
        screen.y,
        0,
        hwnd,
        std::ptr::null(),
    );
    style::destroy_menu(menu);
    if id != 0 {
        command(hwnd, f, id as usize);
    }
}
unsafe fn select_ids(f: &Form, ids: &[String]) {
    let clear = LVITEMW {
        stateMask: LVIS_SELECTED | LVIS_FOCUSED,
        ..std::mem::zeroed()
    };
    SendMessageW(
        f.list,
        LVM_SETITEMSTATE,
        usize::MAX,
        &clear as *const _ as isize,
    );
    let mut first = true;
    for (index, entry) in f.entries.iter().enumerate() {
        if ids.contains(&entry.id) {
            let state = LVITEMW {
                stateMask: LVIS_SELECTED | LVIS_FOCUSED,
                state: LVIS_SELECTED | if first { LVIS_FOCUSED } else { 0 },
                ..std::mem::zeroed()
            };
            SendMessageW(f.list, LVM_SETITEMSTATE, index, &state as *const _ as isize);
            if first {
                SendMessageW(f.list, LVM_SETSELECTIONMARK, 0, index as isize);
                SendMessageW(f.list, LVM_ENSUREVISIBLE, index, 0);
                first = false;
            }
        }
    }
    selection_actions(f);
}
unsafe fn selected(f: &Form) -> Option<Entry> {
    if SendMessageW(f.list, LVM_GETSELECTEDCOUNT, 0, 0) != 1 {
        return None;
    }
    let index = SendMessageW(f.list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize);
    if index < 0 {
        None
    } else {
        f.entries.get(index as usize).cloned()
    }
}
unsafe fn selected_ids(f: &Form) -> Vec<String> {
    let mut ids = Vec::new();
    let mut index = -1isize;
    loop {
        index = SendMessageW(
            f.list,
            LVM_GETNEXTITEM,
            index as usize,
            LVNI_SELECTED as isize,
        );
        if index < 0 {
            break;
        }
        if let Some(entry) = f.entries.get(index as usize) {
            ids.push(entry.id.clone());
        }
    }
    ids
}
unsafe fn selection_actions(f: &Form) {
    let count = SendMessageW(f.list, LVM_GETSELECTEDCOUNT, 0, 0);
    let single = count == 1;
    for index in [1, 3] {
        ui::enable(f.buttons[index], single);
    }
    ui::enable(f.buttons[2], count > 0);
}
unsafe fn drop_target(f: &Form, screen: POINT) -> Option<(HTREEITEM, String)> {
    let mut hit: TVHITTESTINFO = std::mem::zeroed();
    hit.pt = screen;
    ScreenToClient(f.tree, &mut hit.pt);
    let mut rect: RECT = std::mem::zeroed();
    GetClientRect(f.tree, &mut rect);
    if PtInRect(&rect, hit.pt) == 0 {
        return None;
    }
    hit.hItem = tree_row(f.tree, hit.pt);
    if hit.hItem == 0 {
        return None;
    }
    let mut item = TVITEMW {
        mask: TVIF_PARAM,
        hItem: hit.hItem,
        ..std::mem::zeroed()
    };
    if SendMessageW(f.tree, TVM_GETITEMW, 0, &mut item as *mut _ as isize) == 0 {
        return None;
    }
    if hit.hItem == f.tree_root {
        return Some((hit.hItem, String::new()));
    }
    let index = usize::try_from(item.lParam).ok()?.checked_sub(1)?;
    f.tree_groups
        .get(index)
        .cloned()
        .map(|group| (hit.hItem, group))
}
unsafe fn drag_cursor(hwnd: HWND, valid: bool) {
    if IsWindowVisible(hwnd) != 0 {
        SetCursor(LoadCursorW(
            null_mut(),
            if valid { IDC_SIZEALL } else { IDC_NO },
        ));
    }
}
unsafe fn drag_over(hwnd: HWND, f: &mut Form, screen: POINT) {
    if f.drag.is_none() {
        return;
    }
    let target = drop_target(f, screen);
    SendMessageW(
        f.tree,
        TVM_SELECTITEM,
        TVGN_DROPHILITE as usize,
        target.as_ref().map(|(item, _)| *item).unwrap_or(0),
    );
    let valid = target.is_some();
    f.drag.as_mut().unwrap().target = target.map(|(_, group)| group);
    drag_cursor(hwnd, valid);
}
unsafe fn begin_drag(hwnd: HWND, f: &mut Form) {
    if f.drag.is_some() {
        return;
    }
    let ids = selected_ids(f);
    if ids.is_empty() {
        return;
    }
    f.drag = Some(DragState { ids, target: None });
    SendMessageW(f.tree, TVM_EXPAND, TVE_EXPAND as usize, f.tree_root);
    // Hidden component-test windows do not capture input or alter the cursor.
    if IsWindowVisible(hwnd) != 0 {
        SetCapture(hwnd);
        if GetCapture() != hwnd {
            f.drag = None;
            return;
        }
    }
    SetTimer(hwnd, DRAG_TIMER, 120, None);
}
unsafe fn clear_drag(hwnd: HWND, f: &mut Form) -> Option<DragState> {
    let drag = f.drag.take();
    if drag.is_some() {
        KillTimer(hwnd, DRAG_TIMER);
        SendMessageW(f.tree, TVM_SELECTITEM, TVGN_DROPHILITE as usize, 0);
        if GetCapture() == hwnd {
            ReleaseCapture();
        }
        if IsWindowVisible(hwnd) != 0 {
            SetCursor(LoadCursorW(null_mut(), IDC_ARROW));
        }
    }
    drag
}
unsafe fn finish_drag(hwnd: HWND, f: &mut Form, screen: POINT) {
    // Re-hit-test on mouse-up; never save a cached hover target after moving away.
    let target = drop_target(f, screen).map(|(_, group)| group);
    if let Some(drag) = clear_drag(hwnd, f) {
        if let Some(group) = target {
            if let Err(error) = book::move_entries(&f.spec.dir, &drag.ids, &group) {
                ui::message(t("移動連線", "Move connection"), &error);
            }
        }
        render(f);
    }
}
unsafe fn mouse_screen(hwnd: HWND, value: LPARAM) -> POINT {
    let mut point = POINT {
        x: (value as u16 as i16) as i32,
        y: ((value as usize >> 16) as u16 as i16) as i32,
    };
    ClientToScreen(hwnd, &mut point);
    point
}
unsafe extern "system" fn gallery_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    if msg == WM_KEYDOWN {
        let ctrl = GetKeyState(VK_CONTROL as i32) < 0;
        let action = if ctrl {
            match w {
                0x58 => Some(CUT),
                0x43 => Some(COPY),
                0x56 => Some(PASTE),
                _ => None,
            }
        } else if w == VK_DELETE as usize {
            Some(DELETE)
        } else {
            None
        };
        if let Some(id) = action {
            SendMessageW(GetParent(hwnd), WM_COMMAND, id, 0);
            return 0;
        }
        if w == VK_ESCAPE as usize && GetCapture() != hwnd {
            SendMessageW(GetParent(hwnd), WM_COMMAND, IDCANCEL as usize, 0);
            return 0;
        }
    }
    if msg == WM_NCDESTROY {
        RemoveWindowSubclass(hwnd, Some(gallery_proc), id);
    }
    DefSubclassProc(hwnd, msg, w, l)
}
unsafe extern "system" fn tree_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    if matches!(msg, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONDOWN) {
        let point = POINT {
            x: l as u16 as i16 as i32,
            y: (l as usize >> 16) as u16 as i16 as i32,
        };
        let mut hit = TVHITTESTINFO {
            pt: point,
            ..std::mem::zeroed()
        };
        SendMessageW(hwnd, TVM_HITTEST, 0, &mut hit as *mut _ as isize);
        if hit.flags & TVHT_ONITEMBUTTON == 0 {
            let item = tree_row(hwnd, point);
            if item != 0 {
                SetFocus(hwnd);
                SendMessageW(hwnd, TVM_SELECTITEM, TVGN_CARET as usize, item);
                if msg == WM_LBUTTONDBLCLK {
                    SendMessageW(hwnd, TVM_EXPAND, TVE_TOGGLE as usize, item);
                }
                if msg != WM_RBUTTONDOWN {
                    return 0;
                }
            }
        }
    }
    if msg == WM_KEYDOWN && w == 0x56 && GetKeyState(VK_CONTROL as i32) < 0 {
        SendMessageW(GetParent(hwnd), WM_COMMAND, PASTE, 0);
        return 0;
    }
    if msg == WM_NCDESTROY {
        RemoveWindowSubclass(hwnd, Some(tree_proc), id);
    }
    DefSubclassProc(hwnd, msg, w, l)
}
unsafe extern "system" fn search_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    if matches!(msg, WM_PAINT | WM_PRINT | WM_PRINTCLIENT) {
        let result = DefSubclassProc(hwnd, msg, w, l);
        if GetWindowTextLengthW(hwnd) == 0 {
            let dc = if msg == WM_PAINT {
                GetDC(hwnd)
            } else {
                w as HDC
            };
            if !dc.is_null() {
                let saved = SaveDC(dc);
                let mut rect: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut rect);
                style::fill(dc, &rect, style::INPUT);
                SetBkMode(dc, TRANSPARENT as i32);
                SetTextColor(dc, style::MUTED);
                SelectObject(dc, SendMessageW(hwnd, WM_GETFONT, 0, 0) as HFONT);
                DrawTextW(
                    dc,
                    wide(t(quick_connect::CUE, "Server IP search")).as_ptr(),
                    -1,
                    &mut rect,
                    DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
                );
                RestoreDC(dc, saved);
                if msg == WM_PAINT {
                    ReleaseDC(hwnd, dc);
                }
            }
        }
        return result;
    }
    if msg == WM_GETDLGCODE {
        let enter = w == VK_RETURN as usize
            || (l != 0 && (*(l as *const MSG)).wParam == VK_RETURN as usize);
        let flags = DefSubclassProc(hwnd, msg, w, l);
        return if enter {
            flags | DLGC_WANTMESSAGE as isize
        } else {
            flags
        };
    }
    if msg == WM_KEYDOWN && w == VK_RETURN as usize {
        if l as usize & (1 << 30) == 0 {
            PostMessageW(GetParent(hwnd), WM_COMMAND, QUICK_CONNECT, 0);
        }
        return 0;
    }
    if msg == WM_CHAR && w == 13 {
        return 0;
    }
    if msg == WM_NCDESTROY {
        RemoveWindowSubclass(hwnd, Some(search_proc), id);
    }
    DefSubclassProc(hwnd, msg, w, l)
}
unsafe fn dispatch_search_key(search: HWND, message: &MSG) -> bool {
    if message.hwnd == search
        && ((message.message == WM_KEYDOWN && message.wParam == VK_RETURN as usize)
            || (message.message == WM_CHAR && message.wParam == 13))
    {
        SendMessageW(search, message.message, message.wParam, message.lParam);
        true
    } else {
        false
    }
}
unsafe fn render(f: &mut Form) {
    if f.drag.is_some() || f.account_panel.is_some() {
        return;
    }
    let selected: std::collections::HashSet<_> = selected_ids(f).into_iter().collect();
    let focused = SendMessageW(f.list, LVM_GETNEXTITEM, usize::MAX, LVNI_FOCUSED as isize);
    let focused = f
        .entries
        .get(focused as usize)
        .map(|entry| entry.id.clone());
    let anchor = SendMessageW(f.list, LVM_GETSELECTIONMARK, 0, 0);
    let anchor = f.entries.get(anchor as usize).map(|entry| entry.id.clone());
    let book = match book::read(&f.spec.dir) {
        Ok(book) => book,
        Err(error) => {
            ui::message("VNC Viewer", &error);
            return;
        }
    };
    let search = ui::value(f.search);
    let matches =
        (!search.trim().is_empty()).then(|| quick_connect::visible(&book, &f.group, &search));
    // The tree exposes all matching branches; the gallery follows the active group.
    sync_groups(f, &book, matches.as_deref());
    let entries = match matches {
        Some(mut entries) => {
            if f.show_all {
                book.retain_subtree(&f.group, &mut entries);
            } else {
                entries.retain(|entry| entry.group == f.group);
            }
            entries
        }
        None if f.show_all => book.subtree_entries(&f.group),
        None => book.visible(&f.group, ""),
    };
    let rebuild = f.images == 0
        || f.entries.len() != entries.len()
        || f.entries.iter().zip(&entries).any(|(a, b)| {
            a.id != b.id || a.name != b.name || thumbnails::key(a) != thumbnails::key(b)
        });
    f.entries = entries;
    if rebuild {
        f.previews
            .request(f.entries.iter().take(crate::gallery_cache::LIMIT).cloned());
    } else {
        let mut viewport: RECT = std::mem::zeroed();
        GetClientRect(f.list, &mut viewport);
        let visible = f
            .entries
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| {
                let mut rect = RECT {
                    left: LVIR_BOUNDS as i32,
                    ..std::mem::zeroed()
                };
                let mut intersect: RECT = std::mem::zeroed();
                if SendMessageW(f.list, LVM_GETITEMRECT, index, &mut rect as *mut _ as isize) != 0
                    && IntersectRect(&mut intersect, &viewport, &rect) != 0
                {
                    Some(entry.clone())
                } else {
                    None
                }
            })
            .take(crate::gallery_cache::LIMIT)
            .collect::<Vec<_>>();
        f.previews.request(visible);
    }
    let updates = if rebuild {
        Vec::new()
    } else {
        f.entries
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| {
                let image = f.previews.get(entry)?;
                if f.stamps.get(index) != Some(&Some(image.revision)) {
                    Some((index, image))
                } else {
                    None
                }
            })
            .collect::<Vec<_>>()
    };
    if rebuild || !updates.is_empty() {
        SendMessageW(f.list, WM_SETREDRAW, 0, 0);
    }
    if rebuild {
        SendMessageW(f.list, LVM_DELETEALLITEMS, 0, 0);
        let images = ImageList_Create(
            style::px(thumbnails::WIDTH, f.dpi),
            style::px(thumbnails::HEIGHT, f.dpi),
            ILC_COLOR32,
            f.entries.len().max(1) as i32,
            8,
        );
        if !(images == 0) {
            ImageList_SetBkColor(images, 0xffffffff);
            SendMessageW(
                f.list,
                LVM_SETIMAGELIST,
                LVSIL_NORMAL as usize,
                images as isize,
            );
            if !(f.images == 0) {
                ImageList_Destroy(f.images);
            }
            f.images = images;
        }
        f.stamps.clear();
        for (index, entry) in f.entries.iter().enumerate() {
            let image = f.previews.get(entry);
            if let Ok(bitmap) = gallery_bitmap(
                f,
                image
                    .as_ref()
                    .and_then(|image| image.bytes.as_deref())
                    .map(Vec::as_slice),
            ) {
                ImageList_Add(f.images, bitmap, std::ptr::null_mut());
                DeleteObject(bitmap);
            }
            f.stamps.push(image.map(|image| image.revision));
            let mut name = wide(&entry.name);
            let item = LVITEMW {
                mask: LVIF_TEXT | LVIF_IMAGE,
                iItem: index as i32,
                iImage: index as i32,
                pszText: name.as_mut_ptr(),
                ..std::mem::zeroed()
            };
            SendMessageW(f.list, LVM_INSERTITEMW, 0, &item as *const _ as isize);
            let is_selected = selected.contains(&entry.id);
            let is_focused = focused.as_deref() == Some(&entry.id);
            if is_selected || is_focused {
                let state = LVITEMW {
                    state: (if is_selected { LVIS_SELECTED } else { 0 })
                        | if is_focused { LVIS_FOCUSED } else { 0 },
                    stateMask: LVIS_SELECTED | LVIS_FOCUSED,
                    ..std::mem::zeroed()
                };
                SendMessageW(f.list, LVM_SETITEMSTATE, index, &state as *const _ as isize);
            }
        }
        let anchor = anchor
            .and_then(|id| f.entries.iter().position(|entry| entry.id == id))
            .map(|index| index as isize)
            .unwrap_or(-1);
        SendMessageW(f.list, LVM_SETSELECTIONMARK, 0, anchor);
    } else {
        for (index, image) in &updates {
            if let Ok(bitmap) = gallery_bitmap(f, image.bytes.as_deref().map(Vec::as_slice)) {
                ImageList_Replace(f.images, *index as i32, bitmap, std::ptr::null_mut());
                DeleteObject(bitmap);
            }
            if let Some(saved) = f.stamps.get_mut(*index) {
                *saved = Some(image.revision);
            }
        }
    }
    if rebuild || !updates.is_empty() {
        SendMessageW(f.list, WM_SETREDRAW, 1, 0);
    }
    if rebuild || f.rendered_cut != f.clipboard.cut_ids() {
        for (index, entry) in f.entries.iter().enumerate() {
            let state = LVITEMW {
                stateMask: LVIS_CUT,
                state: if f.clipboard.cut_ids().contains(&entry.id) {
                    LVIS_CUT
                } else {
                    0
                },
                ..std::mem::zeroed()
            };
            SendMessageW(f.list, LVM_SETITEMSTATE, index, &state as *const _ as isize);
        }
        f.rendered_cut = f.clipboard.cut_ids().to_vec();
    }
    if rebuild {
        SendMessageW(f.list, LVM_ARRANGE, LVA_ALIGNTOP as usize, 0);
    }
    if rebuild {
        InvalidateRect(f.list, std::ptr::null(), 0);
    } else {
        for (index, _) in updates {
            SendMessageW(f.list, LVM_REDRAWITEMS, index, index as isize);
        }
    }
    selection_actions(f);
}
unsafe fn start_connection(
    hwnd: HWND,
    f: &mut Form,
    target: quick_connect::Target,
) -> Result<(), String> {
    let caption = match &target {
        quick_connect::Target::Saved(entry) => {
            if is_ad_viewer() {
                crate::ad_access::validate_route(entry)?;
            }
            format!("{} · {}:{}", entry.name, entry.host, entry.port)
        }
        quick_connect::Target::Direct(host) => host.clone(),
    };
    let window = viewer_launch::Window::open(hwnd, &caption)?;
    let mut command = launch_command(&f.spec, &target);
    command.arg("--launch-progress");
    let user = f.login_user.clone();
    let renewal = f.sso.as_ref().map(sso::Client::renewal_handle);
    let sender = f.launch_sender.clone();
    let owner = hwnd as isize;
    let id = f.next_launch;
    f.next_launch += 1;
    viewer_launch::spawn(
        move || crate::ad_access::launch(&mut command, user.as_ref(), renewal),
        move |event| {
            if sender.send((id, event)).is_ok() {
                PostMessageW(owner as HWND, viewer_launch::UPDATE, 0, 0);
            }
        },
    )?;
    f.launches.insert(id, window);
    Ok(())
}
unsafe fn poll_launches(f: &mut Form) {
    while let Ok((id, event)) = f.launch_updates.try_recv() {
        match event {
            LaunchEvent::Step(stage) => {
                if let Some(window) = f.launches.get_mut(&id) {
                    window.show_stage(stage);
                }
            }
            LaunchEvent::Connecting | LaunchEvent::ExistingSession => {
                f.launches.remove(&id);
            }
            LaunchEvent::Failed(error) => {
                f.launches.remove(&id);
                ui::message(
                    "VNC Viewer",
                    if error.is_empty() {
                        t("Viewer 在開始連線前已關閉。", "Viewer closed before starting a connection.")
                    } else {
                        &error
                    },
                );
            }
        }
    }
}
fn launch_command(spec: &AppSpec, target: &quick_connect::Target) -> std::process::Command {
    let mut command = std::process::Command::new(&spec.exe);
    match target {
        quick_connect::Target::Saved(entry) => {
            command.args(["--session", &entry.id]);
        }
        quick_connect::Target::Direct(host) => {
            command.args(["--direct-ip", host]);
        }
    }
    command.creation_flags(0x08000000);
    command
}
unsafe fn poll_transfer(f: &mut Form) {
    poll_transfer_with(f, |title, body| ui::message(title, body));
}
unsafe fn poll_transfer_with(f: &mut Form, notify: impl FnOnce(&str, &str)) {
    let Some(job) = &f.transfer else {
        return;
    };
    let result = match job.poll() {
        Ok(None) => return,
        result => result,
    };
    let group = job.group.clone();
    f.transfer = None;
    match result {
        Ok(Some(transfer_ui::Completed::Imported(ids))) => {
            if f.group == group {
                ui::set(f.search, "");
                render(f);
                select_ids(f, &ids);
            }
            notify(
                t("匯入完成", "Import complete"),
                &if crate::language::current() == crate::language::Language::English {
                    format!("Imported {} VNC connection profiles.", ids.len())
                } else {
                    format!("已匯入 {} 筆 VNC 連線設定。", ids.len())
                },
            );
        }
        Ok(Some(transfer_ui::Completed::Exported(count))) => {
            notify(
                t("匯出完成", "Export complete"),
                &if crate::language::current() == crate::language::Language::English {
                    format!("Exported {count} VNC connection profiles as .vncx files.")
                } else {
                    format!("已匯出 {count} 筆 VNC 連線設定，每筆一個 .vncx 檔案。")
                },
            );
        }
        Err(error) => notify(t("匯入／匯出", "Import / Export"), &error),
        _ => {}
    }
}
unsafe fn command(hwnd: HWND, f: &mut Form, id: usize) {
    if f.drag.is_some() {
        return;
    }
    let outcome = (|| -> Result<(), String> {
        match id {
            IMPORT if f.transfer.is_none() => {
                if let Some(files)=transfer_ui::choose_files(hwnd)?{
                    f.transfer=Some(transfer_ui::Job::import(f.spec.dir.clone(),f.group.clone(),files)?);
                }
            }
            EXPORT if f.transfer.is_none() => {
                if let Some(folder)=transfer_ui::choose_folder(hwnd)?{
                    f.transfer=Some(transfer_ui::Job::export(f.spec.dir.clone(),f.group.clone(),folder)?);
                }
            }
            ACCOUNT if is_ad_viewer() => {
                if let Some(user) = f.login_user.clone() {
                    if f.account_panel.is_some() { close_account_panel(f); }
                    else { f.account_panel=Some(account_details_ui::Panel::show(hwnd,&user)?); }
                } else {
                    if f.sso.is_none() { f.sso = Some(sso::Client::start(f.spec.dir.clone())?); }
                    f.sso.as_ref().unwrap().manual()?;
                }
            }
            SIGN_OUT if is_ad_viewer() => {
                sign_out(f);
            }
            ADD => {
                let entry = f.new_entry();
                let groups = book::read(&f.spec.dir)?.group_choices();
                if let Some(entry) = entry_ui::edit(hwnd, entry, &groups)? {
                    book::save(&f.spec.dir, entry)?;
                }
            }
            EDIT => {
                if let Some(entry) = selected(f) {
                    let groups = book::read(&f.spec.dir)?.group_choices();
                    if let Some(edited) = entry_ui::edit(hwnd, entry.clone(), &groups)? {
                        let changed = thumbnails::key(&entry) != thumbnails::key(&edited);
                        book::save(&f.spec.dir, edited)?;
                        if changed {
                            thumbnails::remove(&f.spec.dir, &entry);
                        }
                    }
                }
            }
            DELETE => {
                let ids = selected_ids(f);
                if !ids.is_empty() {
                    let question = if let Some(entry) = selected(f) {
                        if crate::language::current() == crate::language::Language::English { format!("Delete \"{}\"?", entry.name) } else { format!("刪除「{}」？", entry.name) }
                    } else {
                        if crate::language::current() == crate::language::Language::English { format!("Delete the {} selected connections?", ids.len()) } else { format!("刪除選取的 {} 個連線？", ids.len()) }
                    };
                    if ui::ask(t("刪除連線", "Delete connection"), &question) {
                        for entry in book::delete_entries(&f.spec.dir, &ids)? {
                            thumbnails::remove(&f.spec.dir, &entry);
                        }
                    }
                }
            }
            CUT | COPY => {
                f.clipboard
                    .capture(&f.spec.dir, &selected_ids(f), id == CUT)?;
            }
            PASTE => {
                if f.clipboard.available() {
                    let ids = f.clipboard.paste(&f.spec.dir, &f.group)?;
                    ui::set(f.search, "");
                    render(f);
                    select_ids(f, &ids);
                }
            }
            CONNECT => {
                if let Some(entry) = selected(f) {
                    start_connection(hwnd, f, quick_connect::Target::Saved(entry))?;
                }
            }
            QUICK_CONNECT => {
                let book = book::read(&f.spec.dir)?;
                let selected = selected(f).map(|entry| entry.id);
                let target = quick_connect::resolve(
                    &book,
                    &f.group,
                    selected.as_deref(),
                    &ui::value(f.search),
                )?;
                if let quick_connect::Target::Saved(entry) = &target {
                    select_ids(f, &[entry.id.clone()]);
                }
                start_connection(hwnd, f, target)?;
            }
            LOG => {
                if !f.log_window.as_ref().is_some_and(|window| window.activate()) {
                    f.log_window = Some(crate::viewer_log::Window::open(hwnd, f.spec.dir.clone())?);
                }
            }
            SHOW_ALL => {
                let enabled = !f.show_all;
                crate::viewer_preferences::save_show_all(&f.spec.dir, enabled)?;
                f.show_all = enabled;
                ui::set(f.buttons[4], if enabled { t("隱藏所有", "Hide all") } else { t("顯示所有", "Show all") });
                InvalidateRect(f.buttons[4], std::ptr::null(), 1);
            }
            GROUP_ADD | GROUP_EDIT => {
                if id == GROUP_EDIT && f.group.is_empty() {
                    return Ok(());
                }
                let original = if id == GROUP_EDIT {
                    Some(f.group.clone())
                } else {
                    None
                };
                if let Some(name) =
                    group_ui::edit(hwnd, f.spec.dir.clone(), original, f.group.clone())?
                {
                    f.group = name;
                }
            }
            GROUP_DELETE => {
                if !f.group.is_empty()
                    && ui::ask(
                        t("刪除群組", "Delete group"),
                        &format!(
                            "刪除「{}」及所有子群組？\n這些群組內的連線會移回首頁，連線與已存密碼會保留。",
                            book::read(&f.spec.dir)?.group_label(&f.group)
                        ),
                    )
                {
                    book::delete_group(&f.spec.dir, &f.group)?;
                    f.group.clear();
                }
            }
            _ => {}
        }
        Ok(())
    })();
    if let Err(error) = outcome {
        ui::message("VNC Viewer", &error);
    }
    render(f);
}
unsafe fn gallery_draw(f: &Form, draw: &NMLVCUSTOMDRAW) -> LRESULT {
    if draw.nmcd.dwDrawStage == CDDS_PREPAINT {
        return CDRF_NOTIFYITEMDRAW as isize;
    }
    if draw.nmcd.dwDrawStage != CDDS_ITEMPREPAINT {
        return CDRF_DODEFAULT as isize;
    }
    let index = draw.nmcd.dwItemSpec;
    let Some(entry) = f.entries.get(index) else {
        return CDRF_DODEFAULT as isize;
    };
    let state = SendMessageW(
        f.list,
        LVM_GETITEMSTATE,
        index,
        (LVIS_SELECTED | LVIS_FOCUSED | LVIS_CUT) as isize,
    ) as u32;
    let mut bounds = RECT {
        left: LVIR_BOUNDS as i32,
        ..std::mem::zeroed()
    };
    let mut icon = RECT {
        left: LVIR_ICON as i32,
        ..std::mem::zeroed()
    };
    SendMessageW(
        f.list,
        LVM_GETITEMRECT,
        index,
        &mut bounds as *mut _ as isize,
    );
    SendMessageW(f.list, LVM_GETITEMRECT, index, &mut icon as *mut _ as isize);
    let dc = draw.nmcd.hdc;
    let saved = SaveDC(dc);
    IntersectClipRect(dc, bounds.left, bounds.top, bounds.right, bounds.bottom);
    style::fill(dc, &bounds, style::SURFACE);
    let mut width = 0;
    let mut height = 0;
    ImageList_GetIconSize(f.images, &mut width, &mut height);
    let tile = style::tile_layout(bounds, icon, width, height, f.dpi);
    if state & LVIS_SELECTED != 0 {
        style::fill(dc, &tile.card, style::SELECTED);
    }
    ImageList_Draw(
        f.images,
        index as i32,
        dc,
        tile.image.left,
        tile.image.top,
        if state & LVIS_CUT != 0 {
            ILD_BLEND50
        } else {
            ILD_NORMAL
        },
    );
    let mut label = tile.label;
    SelectObject(dc, f.font);
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, style::TEXT);
    DrawTextW(
        dc,
        wide(&entry.name).as_ptr(),
        -1,
        &mut label,
        DT_CENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
    );
    if state & LVIS_FOCUSED != 0 {
        DrawFocusRect(dc, &tile.focus);
    }
    RestoreDC(dc, saved);
    CDRF_SKIPDEFAULT as isize
}
unsafe fn tree_draw(f: &Form, draw: &NMTVCUSTOMDRAW) -> LRESULT {
    if draw.nmcd.dwDrawStage == CDDS_PREPAINT {
        return CDRF_NOTIFYITEMDRAW as isize;
    }
    if draw.nmcd.dwDrawStage != CDDS_ITEMPREPAINT {
        return CDRF_DODEFAULT as isize;
    }
    let item = draw.nmcd.dwItemSpec as HTREEITEM;
    let label = if item == f.tree_root {
        t(book::HOME, "Home")
    } else {
        let index = draw.nmcd.lItemlParam as usize;
        let Some(group) = index
            .checked_sub(1)
            .and_then(|index| f.tree_choices.get(index))
        else {
            return CDRF_DODEFAULT as isize;
        };
        group.name.as_str()
    };
    let selected = SendMessageW(f.tree, TVM_GETNEXTITEM, TVGN_CARET as usize, 0) == item;
    let drop = SendMessageW(f.tree, TVM_GETNEXTITEM, TVGN_DROPHILITE as usize, 0) == item;
    let mut text: RECT = std::mem::zeroed();
    (&mut text as *mut _ as *mut HTREEITEM).write_unaligned(item);
    SendMessageW(f.tree, TVM_GETITEMRECT, 1, &mut text as *mut _ as isize);
    let mut client: RECT = std::mem::zeroed();
    GetClientRect(f.tree, &mut client);
    let row = RECT {
        left: 0,
        right: client.right,
        top: text.top,
        bottom: text.bottom,
    };
    let dc = draw.nmcd.hdc;
    let saved = SaveDC(dc);
    style::fill(
        dc,
        &row,
        if selected || drop {
            style::SELECTED
        } else {
            style::SIDEBAR
        },
    );
    if drop {
        style::fill(
            dc,
            &RECT {
                right: style::px(3, f.dpi),
                ..row
            },
            style::ACCENT,
        );
    }
    SelectObject(dc, f.font);
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, style::TEXT);
    text.right = client.right - style::px(6, f.dpi);
    DrawTextW(
        dc,
        wide(label).as_ptr(),
        -1,
        &mut text,
        DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
    );
    {
        let mut item = TVITEMW {
            mask: TVIF_STATE | TVIF_CHILDREN,
            hItem: item,
            stateMask: TVIS_EXPANDED,
            ..std::mem::zeroed()
        };
        SendMessageW(f.tree, TVM_GETITEMW, 0, &mut item as *mut _ as isize);
        if item.cChildren > 0 {
            let x = text.left - style::px(12, f.dpi);
            let y = (text.top + text.bottom) / 2;
            let s = style::px(3, f.dpi);
            let points = if item.state & TVIS_EXPANDED != 0 {
                [
                    POINT { x: x - s, y: y - s },
                    POINT { x, y: y + s },
                    POINT { x: x + s, y: y - s },
                ]
            } else {
                [
                    POINT { x: x - s, y: y - s },
                    POINT { x: x + s, y },
                    POINT { x: x - s, y: y + s },
                ]
            };
            let pen = CreatePen(PS_SOLID, 1, style::MUTED);
            let old = SelectObject(dc, pen);
            Polyline(dc, points.as_ptr(), 3);
            SelectObject(dc, old);
            DeleteObject(pen);
        }
    }
    RestoreDC(dc, saved);
    CDRF_SKIPDEFAULT as isize
}
fn toolbar_labels(show_all: bool) -> [&'static str; 6] {
    [
        t("新增", "Add"),
        t("編輯", "Edit"),
        t("刪除", "Delete"),
        t("連線", "Connect"),
        if show_all {
            t("隱藏所有", "Hide all")
        } else {
            t("顯示所有", "Show all")
        },
        t("日誌", "Logs"),
    ]
}

unsafe fn update_language(hwnd: HWND, f: &mut Form) {
    for (button, label) in f.buttons.into_iter().zip(toolbar_labels(f.show_all)) {
        ui::set(button, label);
    }
    ui::set(f.about, t("關於", "About"));
    ui::set(f.clear_search, t("清除搜尋", "Clear search"));
    InvalidateRect(f.about, std::ptr::null(), 1);
    let cue = wide(t(quick_connect::CUE, "Server IP search"));
    SendMessageW(f.search, EM_SETCUEBANNER, 0, cue.as_ptr() as isize);
    if f.tree_root != 0 {
        let mut caption = wide(t(book::HOME, "Home"));
        let item = TVITEMW {
            mask: TVIF_TEXT,
            hItem: f.tree_root,
            pszText: caption.as_mut_ptr(),
            ..std::mem::zeroed()
        };
        SendMessageW(f.tree, TVM_SETITEMW, 0, &item as *const _ as isize);
    }
    if !f.account.is_null() {
        account_caption(f);
    }
    if let Some(ref log_window) = f.log_window {
        log_window.update_language();
    }
    for window in f.launches.values() {
        window.update_language();
    }
    InvalidateRect(f.tree, std::ptr::null(), 0);
    InvalidateRect(hwnd, std::ptr::null(), 1);
}

unsafe fn draw_clear_search(item: &DRAWITEMSTRUCT, font: HFONT, hovered: bool) {
    let pressed = item.itemState & ODS_SELECTED != 0;
    style::fill(
        item.hDC,
        &item.rcItem,
        if pressed || hovered {
            style::SELECTED
        } else {
            style::INPUT
        },
    );
    let saved = SaveDC(item.hDC);
    SelectObject(item.hDC, font);
    SetBkMode(item.hDC, TRANSPARENT as i32);
    SetTextColor(
        item.hDC,
        if pressed || hovered { style::TEXT } else { style::MUTED },
    );
    let mut rect = item.rcItem;
    DrawTextW(
        item.hDC,
        wide("×").as_ptr(),
        -1,
        &mut rect,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
    if item.itemState & ODS_FOCUS != 0 {
        InflateRect(&mut rect, -2, -2);
        DrawFocusRect(item.hDC, &rect);
    }
    RestoreDC(item.hDC, saved);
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
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Form;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, w, l);
    }
    let f = &mut *ptr;
    match msg {
        WM_CREATE => {
            f.dpi = GetDpiForWindow(hwnd).max(96);
            f.font = ui::font_named(style::px(17, f.dpi), false, "Microsoft JhengHei UI");
            f.surface = CreateSolidBrush(style::INPUT);
            style::window(hwnd);
            for (i, (id, text)) in [ADD, EDIT, DELETE, CONNECT, SHOW_ALL, LOG]
                .into_iter()
                .zip(toolbar_labels(f.show_all))
                .enumerate()
            {
                f.buttons[i] = ui::control(
                    hwnd,
                    "BUTTON",
                    text,
                    WS_TABSTOP | BS_OWNERDRAW as u32,
                    0,
                    0,
                    1,
                    1,
                    id,
                    f.font,
                );
                SetWindowSubclass(f.buttons[i], Some(button_proc), 1, 0);
            }
            if is_ad_viewer() {
                f.account = ui::control(
                    hwnd,
                    "BUTTON",
                    t("登入", "Sign in"),
                    WS_TABSTOP | BS_OWNERDRAW as u32,
                    0,
                    0,
                    1,
                    1,
                    ACCOUNT,
                    f.font,
                );
                SetWindowSubclass(f.account, Some(button_proc), 1, 0);
            }
            f.language_selector = ui::control(
                hwnd,
                "COMBOBOX",
                "",
                WS_TABSTOP | CBS_DROPDOWNLIST as u32,
                0,
                0,
                1,
                1,
                language::SELECTOR_ID,
                f.font,
            );
            language::initialize_selector(f.language_selector);
            f.about = ui::control(
                hwnd,
                "BUTTON",
                t("關於", "About"),
                WS_TABSTOP | BS_OWNERDRAW as u32,
                0,
                0,
                1,
                1,
                ABOUT,
                f.font,
            );
            SetWindowSubclass(f.about, Some(button_proc), 1, 0);
            f.search = ui::control(
                hwnd,
                "EDIT",
                "",
                WS_TABSTOP | ES_AUTOHSCROLL as u32,
                0,
                0,
                1,
                1,
                SEARCH,
                f.font,
            );
            SetWindowSubclass(f.search, Some(search_proc), 1, 0);
            SendMessageW(
                f.search,
                EM_SETCUEBANNER,
                0,
                wide(t(quick_connect::CUE, "Server IP search")).as_ptr() as isize,
            );
            f.clear_search = ui::control(
                hwnd,
                "BUTTON",
                t("清除搜尋", "Clear search"),
                WS_TABSTOP | BS_OWNERDRAW as u32,
                0,
                0,
                1,
                1,
                CLEAR_SEARCH,
                f.font,
            );
            SetWindowSubclass(f.clear_search, Some(button_proc), 1, 0);
            f.tree = ui::control(
                hwnd,
                "SysTreeView32",
                "",
                WS_TABSTOP
                    | TVS_LINESATROOT
                    | TVS_HASBUTTONS
                    | TVS_SHOWSELALWAYS
                    | TVS_FULLROWSELECT,
                20,
                148,
                195,
                370,
                202,
                f.font,
            );
            SendMessageW(f.tree, CCM_SETUNICODEFORMAT, 1, 0);
            SetWindowSubclass(f.tree, Some(tree_proc), 1, 0);
            SendMessageW(f.tree, TVM_SETBKCOLOR, 0, style::SIDEBAR as isize);
            SendMessageW(f.tree, TVM_SETTEXTCOLOR, 0, style::TEXT as isize);
            SendMessageW(f.tree, TVM_SETITEMHEIGHT, style::px(32, f.dpi) as usize, 0);
            SetWindowTheme(f.tree, wide("DarkMode_Explorer").as_ptr(), std::ptr::null());
            f.list = ui::control(
                hwnd,
                "SysListView32",
                "",
                WS_TABSTOP | LVS_ICON | LVS_SHAREIMAGELISTS | LVS_AUTOARRANGE | LVS_SHOWSELALWAYS,
                235,
                148,
                840,
                370,
                201,
                f.font,
            );
            SetWindowSubclass(f.list, Some(gallery_proc), 1, 0);
            SetWindowTheme(f.list, wide("DarkMode_Explorer").as_ptr(), std::ptr::null());
            SendMessageW(f.list, LVM_SETBKCOLOR, 0, style::SURFACE as isize);
            SendMessageW(f.list, LVM_SETTEXTCOLOR, 0, style::TEXT as isize);
            SendMessageW(f.list, LVM_SETTEXTBKCOLOR, 0, CLR_NONE as isize);
            SendMessageW(
                f.list,
                LVM_SETEXTENDEDLISTVIEWSTYLE,
                0,
                LVS_EX_DOUBLEBUFFER as isize,
            );
            SendMessageW(
                f.list,
                LVM_SETICONSPACING,
                0,
                (((style::px(196, f.dpi) as u32) << 16) | style::px(280, f.dpi) as u32) as isize,
            );
            // Keep sibling controls from repainting over the account modal.
            for control in f.buttons.iter().copied().chain([
                f.account,
                f.search,
                f.clear_search,
                f.tree,
                f.list,
                f.language_selector,
            ]) {
                if !control.is_null() {
                    let flags = GetWindowLongPtrW(control, GWL_STYLE) as u32;
                    SetWindowLongPtrW(control, GWL_STYLE, (flags | WS_CLIPSIBLINGS) as isize);
                }
            }
            layout(hwnd, f);
            render(f);
            SetTimer(hwnd, 1, 1000, None);
            0
        }
        WM_SIZE => {
            if w != SIZE_MINIMIZED as usize {
                layout(hwnd, f);
            }
            0
        }
        WM_MOUSEMOVE if f.drag.is_some() => {
            drag_over(hwnd, f, mouse_screen(hwnd, l));
            0
        }
        WM_LBUTTONUP if f.drag.is_some() => {
            finish_drag(hwnd, f, mouse_screen(hwnd, l));
            0
        }
        WM_SETCURSOR if f.drag.is_some() => {
            drag_cursor(hwnd, f.drag.as_ref().unwrap().target.is_some());
            1
        }
        WM_KEYDOWN if w == VK_ESCAPE as usize && f.drag.is_some() => {
            clear_drag(hwnd, f);
            render(f);
            0
        }
        WM_CANCELMODE | WM_CAPTURECHANGED => {
            if clear_drag(hwnd, f).is_some() {
                render(f);
            }
            DefWindowProcW(hwnd, msg, w, l)
        }
        WM_ACTIVATEAPP if w == 0 => {
            close_account_panel(f);
            if clear_drag(hwnd, f).is_some() {
                render(f);
            }
            DefWindowProcW(hwnd, msg, w, l)
        }
        WM_GETMINMAXINFO => {
            let info = &mut *(l as *mut MINMAXINFO);
            let mut rect = RECT {
                left: 0,
                top: 0,
                right: style::px(minimum_width(), f.dpi),
                bottom: style::px(400, f.dpi),
            };
            AdjustWindowRectEx(&mut rect, GetWindowLongPtrW(hwnd, GWL_STYLE) as u32, 0, 0);
            info.ptMinTrackSize = POINT {
                x: rect.right - rect.left,
                y: rect.bottom - rect.top,
            };
            0
        }
        WM_ERASEBKGND => {
            paint(hwnd, f, w as HDC);
            1
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            paint(hwnd, f, dc);
            EndPaint(hwnd, &ps);
            0
        }
        WM_PRINTCLIENT => {
            paint(hwnd, f, w as HDC);
            0
        }
        WM_CTLCOLOREDIT => {
            SetTextColor(w as HDC, style::TEXT);
            SetBkColor(w as HDC, style::INPUT);
            f.surface as isize
        }
        WM_DRAWITEM => {
            let item = &*(l as *const DRAWITEMSTRUCT);
            if item.CtlType == ODT_MENU {
                style::draw_menu(item, f.font, f.dpi);
                return 1;
            }
            if f.buttons.contains(&item.hwndItem)
                || item.hwndItem == f.account
                || item.hwndItem == f.about
                || item.hwndItem == f.clear_search
            {
                let mut point: POINT = std::mem::zeroed();
                let mut rect: RECT = std::mem::zeroed();
                GetCursorPos(&mut point);
                GetWindowRect(item.hwndItem, &mut rect);
                let hovered = PtInRect(&rect, point) != 0;
                if item.hwndItem == f.clear_search {
                    draw_clear_search(item, f.font, hovered);
                    return 1;
                }
                style::button(
                    item.hDC,
                    &item.rcItem,
                    &ui::value(item.hwndItem),
                    f.font,
                    f.dpi,
                    item.CtlID == CONNECT as u32
                        || (item.CtlID == SHOW_ALL as u32 && f.show_all)
                        || (item.CtlID == ACCOUNT as u32 && f.login_user.is_none()),
                    hovered,
                    item.itemState & ODS_SELECTED != 0,
                    item.itemState & ODS_FOCUS != 0,
                    item.itemState & ODS_DISABLED != 0,
                );
                return 1;
            }
            0
        }
        WM_MEASUREITEM => {
            let item = &mut *(l as *mut MEASUREITEMSTRUCT);
            if item.CtlType == ODT_MENU {
                style::measure_menu(hwnd, item, f.font, f.dpi);
                return 1;
            }
            0
        }
        WM_COMMAND => {
            let id = w & 0xffff;
            if id == language::SELECTOR_ID && (w >> 16) as u32 == CBN_SELCHANGE {
                match language::change_selection(&f.spec.dir, f.language_selector) {
                    Ok(true) => update_language(hwnd, f),
                    Ok(false) => {}
                    Err(error) => ui::message(
                        "VNC Viewer",
                        &format!(
                            "{} {error}",
                            t("無法儲存語言設定。", "Could not save the display language.")
                        ),
                    ),
                }
                return 0;
            }
            if id == ABOUT && (w >> 16) as u32 == BN_CLICKED {
                ui::show_about(hwnd, style::TITLE);
                return 0;
            }
            if id == IDCANCEL as usize {
                if clear_drag(hwnd, f).is_some() || f.clipboard.cancel_cut() {
                    render(f);
                }
                return 0;
            }
            if id == CLEAR_SEARCH && (w >> 16) as u32 == BN_CLICKED {
                SetFocus(f.search);
                ui::set(f.search, "");
                return 0;
            }
            if id == SEARCH {
                if f.list.is_null() {
                    return 0;
                }
                if (w >> 16) as u32 == EN_CHANGE {
                    let has_text = GetWindowTextLengthW(f.search) != 0;
                    let clear_visible =
                        GetWindowLongPtrW(f.clear_search, GWL_STYLE) as u32 & WS_VISIBLE != 0;
                    if has_text != clear_visible {
                        let mut client: RECT = std::mem::zeroed();
                        GetClientRect(hwnd, &mut client);
                        layout_search(f, &manager_layout(client.right, client.bottom, f.dpi));
                    }
                    render(f);
                } else {
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
                return 0;
            }
            if matches!(
                id,
                ADD | EDIT
                    | ACCOUNT
                    | SIGN_OUT
                    | DELETE
                    | CONNECT
                    | LOG
                    | GROUP_ADD
                    | GROUP_EDIT
                    | GROUP_DELETE
                    | CUT
                    | COPY
                    | PASTE
                    | QUICK_CONNECT
                    | SHOW_ALL
                    | IMPORT
                    | EXPORT
            ) {
                command(hwnd, f, id);
                return 0;
            }
            DefWindowProcW(hwnd, msg, w, l)
        }
        WM_NOTIFY => {
            let header = &*(l as *const NMHDR);
            if header.code == NM_CUSTOMDRAW {
                if header.hwndFrom == f.list {
                    return gallery_draw(f, &*(l as *const NMLVCUSTOMDRAW));
                }
                if header.hwndFrom == f.tree {
                    return tree_draw(f, &*(l as *const NMTVCUSTOMDRAW));
                }
            }
            if header.hwndFrom == f.tree && !f.syncing_tree {
                if header.code == TVN_SELCHANGEDW {
                    let item = &*(l as *const NMTREEVIEWW);
                    f.group = if item.itemNew.lParam > 0 {
                        f.tree_groups
                            .get(item.itemNew.lParam as usize - 1)
                            .cloned()
                            .unwrap_or_default()
                    } else {
                        String::new()
                    };
                    PostMessageW(hwnd, REFRESH, 0, 0);
                } else if header.code == NM_RCLICK {
                    let mut point: POINT = std::mem::zeroed();
                    GetCursorPos(&mut point);
                    let mut client_point = point;
                    ScreenToClient(f.tree, &mut client_point);
                    let hit = tree_row(f.tree, client_point);
                    let item = if hit != 0 { hit } else { f.tree_root };
                    SendMessageW(f.tree, TVM_SELECTITEM, TVGN_CARET as usize, item);
                    group_menu(hwnd, f, point);
                    return 1;
                }
            }
            if header.hwndFrom == f.list {
                if header.code == LVN_BEGINDRAG {
                    begin_drag(hwnd, f);
                } else if header.code == NM_RCLICK {
                    let clicked = &*(l as *const NMITEMACTIVATE);
                    let mut point = clicked.ptAction;
                    ClientToScreen(f.list, &mut point);
                    gallery_menu(hwnd, f, Some(point));
                    return 1;
                } else if header.code == LVN_ITEMCHANGED {
                    selection_actions(f);
                } else if header.code == NM_DBLCLK {
                    let clicked = &*(l as *const NMITEMACTIVATE);
                    if clicked.iItem >= 0 && (clicked.iItem as usize) < f.entries.len() {
                        let clear = LVITEMW {
                            stateMask: LVIS_SELECTED | LVIS_FOCUSED,
                            ..std::mem::zeroed()
                        };
                        SendMessageW(
                            f.list,
                            LVM_SETITEMSTATE,
                            usize::MAX,
                            &clear as *const _ as isize,
                        );
                        let select = LVITEMW {
                            stateMask: LVIS_SELECTED | LVIS_FOCUSED,
                            state: LVIS_SELECTED | LVIS_FOCUSED,
                            ..std::mem::zeroed()
                        };
                        SendMessageW(
                            f.list,
                            LVM_SETITEMSTATE,
                            clicked.iItem as usize,
                            &select as *const _ as isize,
                        );
                        command(hwnd, f, CONNECT);
                    }
                }
            }
            0
        }
        WM_TIMER => {
            if w == DRAG_TIMER && f.drag.is_some() {
                let mut screen: POINT = std::mem::zeroed();
                GetCursorPos(&mut screen);
                let mut local = screen;
                ScreenToClient(f.tree, &mut local);
                let mut rect: RECT = std::mem::zeroed();
                GetClientRect(f.tree, &mut rect);
                if PtInRect(&rect, local) != 0 {
                    let edge = style::px(20, f.dpi);
                    let scroll = if local.y < edge {
                        Some(SB_LINEUP)
                    } else if local.y > rect.bottom - edge {
                        Some(SB_LINEDOWN)
                    } else {
                        None
                    };
                    if let Some(scroll) = scroll {
                        SendMessageW(f.tree, WM_VSCROLL, scroll as usize, 0);
                    }
                }
                drag_over(hwnd, f, screen);
            } else if w == 1 {
                poll_transfer(f);
                poll_sso(f);
                render(f);
            }
            0
        }
        REFRESH => {
            render(f);
            0
        }
        viewer_launch::UPDATE => {
            poll_launches(f);
            0
        }
        WM_CONTEXTMENU if w as HWND == f.list => {
            let point = if l == -1 {
                None
            } else {
                Some(POINT {
                    x: l as u16 as i16 as i32,
                    y: ((l as usize >> 16) as u16 as i16) as i32,
                })
            };
            gallery_menu(hwnd, f, point);
            0
        }
        WM_CONTEXTMENU if w as HWND == f.tree && l == -1 => {
            if SendMessageW(f.tree, TVM_GETNEXTITEM, TVGN_CARET as usize, 0) == 0 {
                return 0;
            }
            let mut rect: RECT = std::mem::zeroed();
            GetWindowRect(f.tree, &mut rect);
            group_menu(
                hwnd,
                f,
                POINT {
                    x: rect.left + 30,
                    y: rect.top + 30,
                },
            );
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        account_details_ui::DISMISS => {
            close_account_panel(f);
            0
        }
        account_details_ui::SIGN_OUT => {
            sign_out(f);
            0
        }
        WM_DESTROY => {
            f.account_panel.take();
            f.log_window.take();
            f.launches.clear();
            f.sso.take();
            clear_drag(hwnd, f);
            KillTimer(hwnd, 1);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}
pub fn run(spec: AppSpec) -> Result<(), String> {
    let Some(mut instance) = crate::single_instance::manager()? else {
        return Ok(());
    };
    unsafe {
        SetProcessDPIAware();
        InitCommonControlsEx(&INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_LISTVIEW_CLASSES | ICC_TREEVIEW_CLASSES,
        });
        ui::register("VncSuiteViewer", Some(proc))?;
        let mut form = Form::new(spec);
        let dpi = GetDpiForSystem().max(96);
        let hwnd = ui::resizable_window(
            "VncSuiteViewer",
            if is_ad_viewer() {
                "VNC AD Viewer"
            } else {
                style::TITLE
            },
            style::px(1100, dpi),
            style::px(580, dpi),
            &mut *form as *mut _ as _,
        );
        if hwnd.is_null() {
            return Err(win_error("Create Viewer"));
        }
        instance.watch_window(hwnd);
        if is_ad_viewer() {
            match sso::Client::start(form.spec.dir.clone()) {
                Ok(client) => {
                    form.sso = Some(client);
                    form.sso_pending = true;
                    account_caption(&form);
                }
                Err(_) => form.spec.log("SSO: background thread could not start"),
            }
        }
        let search = form.search;
        let form_pointer = &*form as *const Form;
        ui::pump_with_filter(hwnd, move |message| {
            if (*form_pointer)
                .log_window
                .as_ref()
                .is_some_and(|window| window.filter(message))
            {
                return true;
            }
            if let Some(panel) = &(*form_pointer).account_panel {
                panel.filter(message)
            } else {
                dispatch_search_key(search, message)
            }
        });
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    // Existing gallery/editing fixtures exercise the explicit single-group mode.
    fn exact_group_form(spec: AppSpec) -> Box<Form> {
        let mut form = Form::new(spec);
        form.show_all = false;
        form
    }
    #[test]
    fn log_button_opens_one_modeless_list_updates_and_closes_with_manager() {
        let dir = std::env::temp_dir().join(format!("vnc-manager-log-{}", security::random_key()));
        std::fs::create_dir_all(dir.join("Logs")).unwrap();
        let path = dir.join("Logs/service.log");
        std::fs::write(&path, "[1795400000] 已啟動\n[1795400001] 已連線\n").unwrap();
        let spec = AppSpec {
            dir: dir.clone(),
            exe: dir.join("VncViewer.exe"),
            role: "V".into(),
            name: "LogFixture".into(),
            title: style::TITLE.into(),
            custom_name: false,
            config: serde_json::json!({"Role":"V"}),
        };
        unsafe {
            InitCommonControlsEx(&INITCOMMONCONTROLSEX {
                dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_LISTVIEW_CLASSES | ICC_TREEVIEW_CLASSES,
            });
            ui::register("VncManagerLogFixture", Some(proc)).unwrap();
            let mut form = Form::new(spec);
            let hwnd = ui::resizable_window(
                "VncManagerLogFixture",
                style::TITLE,
                1100,
                580,
                &mut *form as *mut _ as _,
            );
            SendMessageW(hwnd, WM_COMMAND, LOG, 0);
            let log = form.log_window.as_ref().unwrap().handle();
            assert!(!log.is_null());
            assert_eq!(ui::value(log), "日誌");
            assert_eq!(GetWindow(log, GW_OWNER), hwnd);
            assert_ne!(
                IsWindowEnabled(hwnd),
                0,
                "Log list must not disable the manager"
            );
            SendMessageW(hwnd, WM_COMMAND, LOG, 0);
            assert_eq!(form.log_window.as_ref().unwrap().handle(), log);
            let list = FindWindowExW(
                log,
                null_mut(),
                wide("SysListView32").as_ptr(),
                std::ptr::null(),
            );
            assert!(!list.is_null());
            assert_eq!(
                SendMessageW(
                    SendMessageW(list, LVM_GETHEADER, 0, 0) as HWND,
                    HDM_GETITEMCOUNT,
                    0,
                    0
                ),
                2
            );
            let wait_rows = |count| {
                let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
                while SendMessageW(list, LVM_GETITEMCOUNT, 0, 0) != count {
                    assert!(std::time::Instant::now() < until, "Log list did not update");
                    SendMessageW(log, WM_TIMER, 1, 0);
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
            };
            wait_rows(2);
            let selection = LVITEMW {
                stateMask: LVIS_SELECTED,
                state: LVIS_SELECTED,
                ..std::mem::zeroed()
            };
            SendMessageW(list, LVM_SETITEMSTATE, 1, &selection as *const _ as isize);
            std::fs::write(
                &path,
                "[1795400000] 已啟動\n[1795400001] 已連線\n[1795400002] 已斷線\n",
            )
            .unwrap();
            wait_rows(3);
            assert_eq!(
                SendMessageW(list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize),
                2
            );
            let mut text = vec![0u16; 256];
            let mut item = LVITEMW {
                iSubItem: 1,
                pszText: text.as_mut_ptr(),
                cchTextMax: text.len() as i32,
                ..std::mem::zeroed()
            };
            let length = SendMessageW(list, LVM_GETITEMTEXTW, 0, &mut item as *mut _ as isize);
            assert_eq!(String::from_utf16_lossy(&text[..length as usize]), "已斷線");
            let mut client: RECT = std::mem::zeroed();
            GetClientRect(log, &mut client);
            if let Some(folder) = std::env::var_os("VNC_MANAGER_RENDER_DIR") {
                // Render only this private form; no desktop or user-window capture.
                preview(log, client.right, client.bottom);
                let folder = std::path::PathBuf::from(folder);
                let source = folder.join(format!("manager-{}.bmp", client.right));
                std::fs::rename(source, folder.join("viewer-log.bmp")).unwrap();
            }
            SetWindowPos(
                log,
                null_mut(),
                0,
                0,
                700,
                400,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
            GetClientRect(log, &mut client);
            let mut bounds: RECT = std::mem::zeroed();
            GetWindowRect(list, &mut bounds);
            MapWindowPoints(null_mut(), log, &mut bounds as *mut _ as _, 2);
            assert!(bounds.right <= client.right && bounds.bottom < client.bottom - 30);
            SendMessageW(log, WM_CLOSE, 0, 0);
            assert!(form.log_window.as_ref().unwrap().handle().is_null());
            SendMessageW(hwnd, WM_COMMAND, LOG, 0);
            let reopened = form.log_window.as_ref().unwrap().handle();
            assert!(!reopened.is_null());
            DestroyWindow(hwnd);
            assert_eq!(IsWindow(reopened), 0);
            assert!(form.log_window.is_none());
        }
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "[1795400000] 已啟動\n[1795400001] 已連線\n[1795400002] 已斷線\n"
        );
        assert!(dir
            .canonicalize()
            .unwrap()
            .starts_with(std::env::temp_dir().canonicalize().unwrap()));
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn recursive_toggle_defaults_on_follows_each_group_and_survives_restart() {
        let dir =
            std::env::temp_dir().join(format!("vnc-recursive-view-{}", security::random_key()));
        let parent = book::create_group(&dir, "", "園區").unwrap();
        let child = book::create_group(&dir, &parent, "機房").unwrap();
        let grandchild = book::create_group(&dir, &child, "區域").unwrap();
        let sibling = book::create_group(&dir, "", "其他").unwrap();
        for (index, (id, group)) in [
            ("h", ""),
            ("p", &parent),
            ("c", &child),
            ("g", &grandchild),
            ("s", &sibling),
        ]
        .into_iter()
        .enumerate()
        {
            book::save(
                &dir,
                Entry {
                    id: id.into(),
                    name: id.into(),
                    host: format!("192.0.2.{}", index + 1),
                    port: 5900,
                    password: "????".into(),
                    group: group.into(),
                    ..Entry::default()
                },
            )
            .unwrap();
        }
        let before = std::fs::read(dir.join("Data/connections.json")).unwrap();
        let spec = AppSpec {
            dir: dir.clone(),
            exe: dir.join("VncViewer.exe"),
            role: "V".into(),
            name: "RecursiveFixture".into(),
            title: style::TITLE.into(),
            custom_name: false,
            config: serde_json::json!({"Role":"V"}),
        };
        unsafe {
            InitCommonControlsEx(&INITCOMMONCONTROLSEX {
                dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_LISTVIEW_CLASSES | ICC_TREEVIEW_CLASSES,
            });
            ui::register("VncRecursiveViewFixture", Some(proc)).unwrap();
            let mut form = Form::new(spec.clone());
            assert!(form.show_all, "First launch must include descendants");
            let hwnd = ui::resizable_window(
                "VncRecursiveViewFixture",
                style::TITLE,
                1100,
                580,
                &mut *form as *mut _ as _,
            );
            assert!(!hwnd.is_null());
            assert_eq!(ui::value(form.buttons[4]), "隱藏所有");
            assert_eq!(GetDlgCtrlID(form.buttons[4]), SHOW_ALL as i32);
            assert_eq!(GetDlgCtrlID(form.buttons[5]), LOG as i32);
            let mut toggle: RECT = std::mem::zeroed();
            let mut log: RECT = std::mem::zeroed();
            GetWindowRect(form.buttons[4], &mut toggle);
            GetWindowRect(form.buttons[5], &mut log);
            assert!(toggle.right < log.left);
            assert_eq!(form.entries.len(), 5);
            let mut client: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut client);
            preview(hwnd, client.right, client.bottom);
            for (group, expected) in [
                (&parent, vec!["c", "g", "p"]),
                (&child, vec!["c", "g"]),
                (&grandchild, vec!["g"]),
                (&sibling, vec!["s"]),
            ] {
                let (item, _) = tree_point(&form, group);
                SendMessageW(form.tree, TVM_SELECTITEM, TVGN_CARET as usize, item);
                SendMessageW(hwnd, WM_TIMER, 1, 0);
                assert!(form.show_all);
                assert_eq!(
                    form.entries
                        .iter()
                        .map(|entry| entry.id.as_str())
                        .collect::<Vec<_>>(),
                    expected
                );
                assert_eq!(form.new_entry().group, *group);
            }
            let (item, _) = tree_point(&form, &parent);
            SendMessageW(form.tree, TVM_SELECTITEM, TVGN_CARET as usize, item);
            SendMessageW(form.buttons[4], BM_CLICK, 0, 0);
            assert!(!form.show_all);
            assert_eq!(ui::value(form.buttons[4]), "顯示所有");
            assert_eq!(form.group, parent);
            assert_eq!(form.entries.len(), 1);
            let (item, _) = tree_point(&form, &child);
            SendMessageW(form.tree, TVM_SELECTITEM, TVGN_CARET as usize, item);
            render(&mut form);
            assert!(!form.show_all && form.entries.len() == 1);
            SendMessageW(form.buttons[4], BM_CLICK, 0, 0);
            assert!(form.show_all && form.entries.len() == 2);
            ui::set(form.search, "192.0.2.5");
            assert!(form.group.is_empty());
            assert_eq!(form.entries[0].id, "s");
            assert_eq!(form.tree_groups, [sibling.as_str()]);
            ui::set(form.search, "192.0.2.");
            let (item, _) = tree_point(&form, &child);
            SendMessageW(form.tree, TVM_SELECTITEM, TVGN_CARET as usize, item);
            SendMessageW(hwnd, REFRESH, 0, 0);
            assert_eq!(form.entries.len(), 2);
            assert!(form.entries.iter().any(|entry| entry.id == "g"));
            SendMessageW(form.buttons[4], BM_CLICK, 0, 0);
            assert_eq!(ui::value(form.search), "192.0.2.");
            assert_eq!(form.group, child);
            assert_eq!(form.entries.len(), 1);
            assert_eq!(form.entries[0].id, "c");
            let home = form.tree_root;
            SendMessageW(form.tree, TVM_SELECTITEM, TVGN_CARET as usize, home);
            SendMessageW(hwnd, REFRESH, 0, 0);
            assert_eq!(form.entries.len(), 1);
            assert_eq!(form.entries[0].id, "h");
            SendMessageW(form.buttons[4], BM_CLICK, 0, 0);
            assert_eq!(form.entries.len(), 5);
            DestroyWindow(hwnd);
            drop(form);
            // Restart reads the stored enabled state before the first gallery render.
            let mut form = Form::new(spec.clone());
            let hwnd = ui::resizable_window(
                "VncRecursiveViewFixture",
                style::TITLE,
                1100,
                580,
                &mut *form as *mut _ as _,
            );
            assert!(form.show_all && form.entries.len() == 5);
            assert_eq!(ui::value(form.buttons[4]), "隱藏所有");
            SendMessageW(form.buttons[4], BM_CLICK, 0, 0);
            assert!(!form.show_all && form.entries.len() == 1);
            DestroyWindow(hwnd);
            drop(form);
            let mut form = Form::new(spec);
            let hwnd = ui::resizable_window(
                "VncRecursiveViewFixture",
                style::TITLE,
                1100,
                580,
                &mut *form as *mut _ as _,
            );
            assert!(!form.show_all && form.entries.len() == 1);
            assert_eq!(ui::value(form.buttons[4]), "顯示所有");
            DestroyWindow(hwnd);
        }
        assert_eq!(
            std::fs::read(dir.join("Data/connections.json")).unwrap(),
            before,
            "Changing display mode must not modify saved connections"
        );
        assert!(dir
            .canonicalize()
            .unwrap()
            .starts_with(std::env::temp_dir().canonicalize().unwrap()));
        std::fs::remove_dir_all(dir).unwrap();
    }
    fn preview_fixture(color: u8) -> Vec<u8> {
        let size = 54 + (thumbnails::WIDTH * thumbnails::HEIGHT * 4) as usize;
        let mut image = vec![0u8; size];
        image[..2].copy_from_slice(b"BM");
        image[2..6].copy_from_slice(&(size as u32).to_le_bytes());
        image[10..14].copy_from_slice(&54u32.to_le_bytes());
        image[14..18].copy_from_slice(&40u32.to_le_bytes());
        image[18..22].copy_from_slice(&thumbnails::WIDTH.to_le_bytes());
        image[22..26].copy_from_slice(&(-thumbnails::HEIGHT).to_le_bytes());
        image[26..28].copy_from_slice(&1u16.to_le_bytes());
        image[28..30].copy_from_slice(&32u16.to_le_bytes());
        for pixel in image[54..].chunks_exact_mut(4) {
            pixel.copy_from_slice(&[color, 42, 91, 255]);
        }
        image
    }
    #[test]
    fn eight_active_previews_refresh_without_full_gallery_repaints_when_unchanged() {
        use std::time::{Duration, Instant};
        let dir =
            std::env::temp_dir().join(format!("vnc-gallery-parallel-{}", security::random_key()));
        for i in 0..8 {
            let entry = Entry {
                id: format!("session-{i}"),
                name: format!("PC {i}"),
                host: format!("192.0.2.{}", i + 1),
                port: 5900,
                ..Entry::default()
            };
            book::save(&dir, entry.clone()).unwrap();
            let path = thumbnails::path(&dir, &entry);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, preview_fixture(i)).unwrap();
        }
        unsafe {
            InitCommonControlsEx(&INITCOMMONCONTROLSEX {
                dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_LISTVIEW_CLASSES | ICC_TREEVIEW_CLASSES,
            });
            ui::register("VncGalleryParallelFixture", Some(proc)).unwrap();
            let mut f = exact_group_form(AppSpec {
                dir: dir.clone(),
                exe: dir.join("VncViewer.exe"),
                role: "V".into(),
                name: "Fixture".into(),
                title: style::TITLE.into(),
                custom_name: false,
                config: serde_json::json!({"Role":"V"}),
            });
            let hwnd = ui::resizable_window(
                "VncGalleryParallelFixture",
                style::TITLE,
                1800,
                1100,
                &mut *f as *mut _ as _,
            );
            let deadline = Instant::now() + Duration::from_secs(5);
            while f.stamps.iter().any(Option::is_none) {
                SendMessageW(hwnd, WM_TIMER, 1, 0);
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(10));
            }
            let original = f.stamps.clone();
            for (i, entry) in f.entries.iter().enumerate() {
                std::fs::write(thumbnails::path(&dir, entry), preview_fixture(i as u8 + 50))
                    .unwrap();
            }
            let deadline = Instant::now() + Duration::from_secs(5);
            while f.stamps.iter().zip(&original).any(|(new, old)| new == old) {
                SendMessageW(hwnd, WM_TIMER, 1, 0);
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(10));
            }
            let redraws = std::sync::atomic::AtomicUsize::new(0);
            SetWindowSubclass(
                f.list,
                Some(count_list_redraw),
                901,
                &redraws as *const _ as usize,
            );
            for _ in 0..10 {
                SendMessageW(hwnd, WM_TIMER, 1, 0);
            }
            assert_eq!(
                redraws.load(std::sync::atomic::Ordering::SeqCst),
                0,
                "Unchanged previews must not disable/redraw the entire gallery"
            );
            RemoveWindowSubclass(f.list, Some(count_list_redraw), 901);
            DestroyWindow(hwnd);
        }
        assert_eq!(dir.parent(), Some(std::env::temp_dir().as_path()));
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn native_transfer_job_imports_into_selected_group_and_selects_new_gallery_items() {
        let dir = std::env::temp_dir().join(format!("vnc-transfer-ui-{}", security::random_key()));
        book::add_group(&dir, "來源").unwrap();
        book::add_group(&dir, "目的").unwrap();
        book::save(
            &dir,
            Entry {
                id: "original".into(),
                name: "測試電腦".into(),
                host: "192.0.2.25".into(),
                port: 5900,
                password: "????".into(),
                group: "來源".into(),
                proxy_port: 5901,
                ..Entry::default()
            },
        )
        .unwrap();
        book::save(
            &dir,
            Entry {
                id: "existing".into(),
                name: "Existing destination entry".into(),
                host: "198.51.100.1".into(),
                port: 5900,
                group: "目的".into(),
                ..Entry::default()
            },
        )
        .unwrap();
        let folder = dir.join("export");
        std::fs::create_dir(&folder).unwrap();
        crate::profile_transfer::export(&dir, "來源", &folder).unwrap();
        unsafe {
            InitCommonControlsEx(&INITCOMMONCONTROLSEX {
                dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_LISTVIEW_CLASSES | ICC_TREEVIEW_CLASSES,
            });
            ui::register("VncTransferJobFixture", Some(proc)).unwrap();
            let mut f = exact_group_form(AppSpec {
                dir: dir.clone(),
                exe: dir.join("VncViewer.exe"),
                role: "V".into(),
                name: "Fixture".into(),
                title: style::TITLE.into(),
                custom_name: false,
                config: serde_json::json!({"Role":"V"}),
            });
            let hwnd = ui::resizable_window(
                "VncTransferJobFixture",
                style::TITLE,
                1100,
                580,
                &mut *f as *mut _ as _,
            );
            ui::set(f.search, "198.51.100.");
            let (target, _) = tree_point(&f, "目的");
            SendMessageW(f.tree, TVM_SELECTITEM, TVGN_CARET as usize, target);
            render(&mut f);
            ui::set(f.search, "no-matches");
            f.transfer = Some(
                transfer_ui::Job::import(
                    dir.clone(),
                    f.group.clone(),
                    vec![folder.join("測試電腦.vncx")],
                )
                .unwrap(),
            );
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            let mut notified = false;
            while f.transfer.is_some() {
                poll_transfer_with(&mut f, |title, _| {
                    assert_eq!(title, "匯入完成");
                    notified = true;
                });
                assert!(std::time::Instant::now() < deadline);
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert!(notified);
            assert_eq!(f.group, "目的");
            assert_eq!(f.entries.len(), 2);
            let imported = selected(&f).expect("The imported connection must be selected");
            assert_eq!(imported.name, "測試電腦");
            assert_eq!(imported.password, "????");
            assert_ne!(imported.id, "original");
            assert_eq!(selected_ids(&f), vec![imported.id]);
            let exported = dir.join("second");
            std::fs::create_dir(&exported).unwrap();
            f.transfer = Some(
                transfer_ui::Job::export(dir.clone(), f.group.clone(), exported.clone()).unwrap(),
            );
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while f.transfer.is_some() {
                poll_transfer_with(&mut f, |title, _| assert_eq!(title, "匯出完成"));
                assert!(std::time::Instant::now() < deadline);
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert!(exported.join("測試電腦.vncx").exists());
            DestroyWindow(hwnd);
        }
        assert_eq!(dir.parent(), Some(std::env::temp_dir().as_path()));
        std::fs::remove_dir_all(dir).unwrap();
    }
    unsafe extern "system" fn count_list_redraw(
        hwnd: HWND,
        msg: u32,
        w: WPARAM,
        l: LPARAM,
        id: usize,
        data: usize,
    ) -> LRESULT {
        if msg == WM_SETREDRAW {
            (*(data as *const std::sync::atomic::AtomicUsize))
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        if msg == WM_NCDESTROY {
            RemoveWindowSubclass(hwnd, Some(count_list_redraw), id);
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
    #[test]
    #[ignore = "Interactive local fixture; no corporate login or real connections"]
    fn native_account_modal_interactive_fixture() {
        let dir = std::env::temp_dir().join(format!("vnc-modal-check-{}", security::random_key()));
        book::save(
            &dir,
            Entry {
                id: "fixture".into(),
                name: "Modal test".into(),
                host: "192.0.2.10".into(),
                port: 5900,
                ..Entry::default()
            },
        )
        .unwrap();
        unsafe {
            SetProcessDPIAware();
            InitCommonControlsEx(&INITCOMMONCONTROLSEX {
                dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_LISTVIEW_CLASSES | ICC_TREEVIEW_CLASSES,
            });
            ui::register("VncADModalCheck", Some(proc)).unwrap();
            let mut form = exact_group_form(AppSpec {
                dir: dir.clone(),
                exe: dir.join("VncViewer.exe"),
                role: "V".into(),
                name: "ModalCheck".into(),
                title: "VNC AD Viewer".into(),
                custom_name: false,
                config: serde_json::json!({"Role":"V"}),
            });
            let hwnd = ui::resizable_window(
                "VncADModalCheck",
                "VNC AD Viewer - Modal Check",
                1100,
                580,
                &mut *form as *mut _ as _,
            );
            form.login_user = Some(sso::UserInfo {
                name: "測試帳號".into(),
                credentials: None,
                details: serde_json::json!({"MemAD":"OA\\test","MemID":"12345","MemName":"測試帳號","IP":"192.0.2.10"}),
            });
            account_caption(&form);
            ShowWindow(hwnd, SW_SHOW);
            ShowWindow(hwnd, SW_SHOWNORMAL);
            let pointer = &*form as *const Form;
            ui::pump_with_filter(hwnd, move |message| {
                if let Some(panel) = &(*pointer).account_panel {
                    panel.filter(message)
                } else {
                    dispatch_search_key((*pointer).search, message)
                }
            });
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn native_ad_account_header_fits_and_logout_only_changes_memory() {
        let dir = std::env::temp_dir().join(format!("vnc-ad-header-{}", security::random_key()));
        book::save(
            &dir,
            Entry {
                id: "fixture".into(),
                name: "Fixture".into(),
                host: "192.0.2.10".into(),
                port: 5900,
                ..Entry::default()
            },
        )
        .unwrap();
        let profile = dir.join("Data/connections.json");
        let original = std::fs::read(&profile).unwrap();
        let spec = AppSpec {
            dir: dir.clone(),
            exe: dir.join("VncViewer.exe"),
            role: "V".into(),
            name: "ADFixture".into(),
            title: "VNC AD Viewer".into(),
            custom_name: false,
            config: serde_json::json!({"Role":"V"}),
        };
        unsafe {
            InitCommonControlsEx(&INITCOMMONCONTROLSEX {
                dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_LISTVIEW_CLASSES | ICC_TREEVIEW_CLASSES,
            });
            ui::register("VncADHeaderFixture", Some(proc)).unwrap();
            let mut form = exact_group_form(spec);
            let hwnd = ui::resizable_window(
                "VncADHeaderFixture",
                "Test",
                1100,
                580,
                &mut *form as *mut _ as _,
            );
            assert!(!hwnd.is_null());
            assert_eq!(!form.account.is_null(), is_ad_viewer());
            if is_ad_viewer() {
                assert_eq!(ui::value(form.account), "登入");
                for dpi in [96, 144, 192] {
                    for width in [minimum_width(), 1100, 1600] {
                        let layout =
                            manager_layout(style::px(width, dpi), style::px(580, dpi), dpi);
                        assert!(layout.search.right > layout.search.left);
                        assert!(layout.buttons.last().unwrap().right < layout.search_frame.left);
                        assert_eq!(
                            style::px(width, dpi) - style::px(8, dpi) - layout.search_frame.right,
                            style::px(HEADER_RIGHT_WIDTH, dpi) + style::px(ACCOUNT_WIDTH, dpi)
                        );
                    }
                }
                form.login_user = Some(sso::UserInfo {
                    name: "OA\\demo.user".into(),
                    credentials: None,
                    details: serde_json::json!({"MemID":"demo.user"}),
                });
                account_caption(&form);
                assert_eq!(ui::value(form.account), "OA\\demo.user");
                SendMessageW(hwnd, WM_COMMAND, ACCOUNT, 0);
                assert!(form.account_panel.is_some());
                for control in form.buttons.iter().copied().chain([
                    form.account,
                    form.search,
                    form.tree,
                    form.list,
                ]) {
                    assert_ne!(
                        GetWindowLongPtrW(control, GWL_STYLE) as u32 & WS_CLIPSIBLINGS,
                        0,
                        "Controls must not paint over overlapping siblings"
                    );
                }
                let redraws = std::sync::atomic::AtomicUsize::new(0);
                let entry = form.entries[0].clone();
                let cached = thumbnails::path(&dir, &entry);
                std::fs::create_dir_all(cached.parent().unwrap()).unwrap();
                std::fs::write(&cached, preview_fixture(113)).unwrap();
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
                while form
                    .previews
                    .get(&entry)
                    .is_none_or(|image| image.bytes.is_none())
                {
                    assert!(std::time::Instant::now() < deadline);
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                SetWindowSubclass(
                    form.list,
                    Some(count_list_redraw),
                    901,
                    &redraws as *const _ as usize,
                );
                for _ in 0..5 {
                    SendMessageW(hwnd, WM_TIMER, 1, 0);
                }
                assert_eq!(
                    redraws.load(std::sync::atomic::Ordering::SeqCst),
                    0,
                    "The periodic gallery refresh must pause while the account modal is visible"
                );
                SendMessageW(hwnd, account_details_ui::DISMISS, 0, 0);
                assert!(form.account_panel.is_none());
                SendMessageW(hwnd, WM_TIMER, 1, 0);
                assert!(
                    redraws.load(std::sync::atomic::Ordering::SeqCst) > 0,
                    "Gallery refresh resumes after the modal closes"
                );
                RemoveWindowSubclass(form.list, Some(count_list_redraw), 901);
                assert!(form.login_user.is_some());
                SendMessageW(hwnd, WM_COMMAND, ACCOUNT, 0);
                SendMessageW(hwnd, account_details_ui::SIGN_OUT, 0, 0);
                assert!(form.account_panel.is_none());
                assert!(form.login_user.is_none());
                assert_eq!(ui::value(form.account), "登入");
                assert_eq!(std::fs::read(&profile).unwrap(), original);
            }
            DestroyWindow(hwnd);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn nested_tree_full_rows_move_profiles_and_home_excludes_assigned_entries() {
        let dir = std::env::temp_dir().join(format!("vnc-nested-ui-{}", security::random_key()));
        book::add_group(&dir, "總部").unwrap();
        book::add_group(&dir, "分部").unwrap();
        let child = book::create_group(&dir, "總部", "機房").unwrap();
        let deep = book::create_group(&dir, &child, "測試").unwrap();
        book::create_group(&dir, "分部", "機房").unwrap();
        for (id, group) in [("home", ""), ("nested", deep.as_str())] {
            book::save(
                &dir,
                Entry {
                    id: id.into(),
                    name: id.into(),
                    host: "192.0.2.10".into(),
                    port: 5900,
                    password: "????".into(),
                    group: group.into(),
                    ..Entry::default()
                },
            )
            .unwrap();
        }
        let spec = AppSpec {
            dir: dir.clone(),
            exe: dir.join("VncViewer.exe"),
            role: "V".into(),
            name: "NestedFixture".into(),
            title: style::TITLE.into(),
            custom_name: false,
            config: serde_json::json!({"Role":"V"}),
        };
        unsafe {
            InitCommonControlsEx(&INITCOMMONCONTROLSEX {
                dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_LISTVIEW_CLASSES | ICC_TREEVIEW_CLASSES,
            });
            ui::register("VncNestedTreeFixture", Some(proc)).unwrap();
            let mut f = exact_group_form(spec);
            let hwnd = ui::resizable_window(
                "VncNestedTreeFixture",
                style::TITLE,
                1080,
                580,
                &mut *f as *mut _ as _,
            );
            assert!(!hwnd.is_null());
            assert_ne!(
                GetWindowLongPtrW(f.tree, GWL_STYLE) as u32 & TVS_FULLROWSELECT,
                0
            );
            assert_eq!(
                f.entries.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
                ["home"]
            );
            let (parent, _) = tree_point(&f, &child);
            let (leaf, mut right) = tree_point(&f, &deep);
            assert_eq!(
                SendMessageW(f.tree, TVM_GETNEXTITEM, TVGN_PARENT as usize, leaf),
                parent
            );
            let mut client: RECT = std::mem::zeroed();
            GetClientRect(f.tree, &mut client);
            ScreenToClient(f.tree, &mut right);
            right.x = client.right - 3;
            ClientToScreen(f.tree, &mut right);
            mouse(f.tree, WM_LBUTTONDOWN, right);
            assert_eq!(f.group, deep);
            render(&mut f);
            assert_eq!(f.entries[0].id, "nested");
            assert_eq!(f.new_entry().group, deep);
            assert_eq!(drop_target(&f, right), Some((leaf, deep.clone())));
            let mut left = right;
            ScreenToClient(f.tree, &mut left);
            left.x = 1;
            ClientToScreen(f.tree, &mut left);
            assert_eq!(drop_target(&f, left), Some((leaf, deep.clone())));
            let mut blank = POINT {
                x: client.right - 3,
                y: client.bottom - 3,
            };
            ClientToScreen(f.tree, &mut blank);
            assert!(drop_target(&f, blank).is_none());
            // Drop onto Home's empty right side, then onto a deeply nested row.
            select_ids(&f, &["nested".into()]);
            start_drag(hwnd, &f);
            let (_, mut home) = tree_point(&f, "");
            ScreenToClient(f.tree, &mut home);
            home.x = client.right - 3;
            ClientToScreen(f.tree, &mut home);
            mouse(hwnd, WM_MOUSEMOVE, home);
            mouse(hwnd, WM_LBUTTONUP, home);
            assert!(
                f.entries.is_empty(),
                "Moved item must disappear from its old group"
            );
            mouse(f.tree, WM_LBUTTONDOWN, home);
            render(&mut f);
            assert_eq!(f.entries.len(), 2);
            select_ids(&f, &["nested".into()]);
            start_drag(hwnd, &f);
            mouse(hwnd, WM_LBUTTONUP, right);
            assert_eq!(f.entries.len(), 1);
            assert_eq!(f.entries[0].id, "home");
            // Full-row double click expands/collapses parents without renaming.
            let (parent, mut parent_point) = tree_point(&f, &child);
            ScreenToClient(f.tree, &mut parent_point);
            parent_point.x = client.right - 3;
            ClientToScreen(f.tree, &mut parent_point);
            let before = SendMessageW(
                f.tree,
                TVM_GETITEMSTATE,
                parent as usize,
                TVIS_EXPANDED as isize,
            ) as u32
                & TVIS_EXPANDED;
            mouse(f.tree, WM_LBUTTONDBLCLK, parent_point);
            assert_eq!(
                SendMessageW(
                    f.tree,
                    TVM_GETITEMSTATE,
                    parent as usize,
                    TVIS_EXPANDED as isize
                ) as u32
                    & TVIS_EXPANDED,
                before ^ TVIS_EXPANDED
            );
            mouse(f.tree, WM_LBUTTONDBLCLK, parent_point);
            assert_eq!(
                SendMessageW(
                    f.tree,
                    TVM_GETITEMSTATE,
                    parent as usize,
                    TVIS_EXPANDED as isize
                ) as u32
                    & TVIS_EXPANDED,
                before
            );
            mouse(f.tree, WM_LBUTTONDOWN, right);
            render(&mut f);
            preview(hwnd, 1080, 580);
            book::delete_group(&dir, "總部").unwrap();
            render(&mut f);
            assert!(f.group.is_empty());
            assert_eq!(f.entries.len(), 2);
            assert!(f.entries.iter().all(|e| e.password == "????"));
            DestroyWindow(hwnd);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn native_ip_search_filters_live_and_enter_routes_saved_or_direct_without_saving() {
        let dir = std::env::temp_dir().join(format!("vnc-ip-search-{}", security::random_key()));
        for group in ["來源", "目標", "備用", "空群組"] {
            book::add_group(&dir, group).unwrap();
        }
        let matching = book::create_group(&dir, "目標", "機房").unwrap();
        let nested = book::create_group(&dir, &matching, "隔離區").unwrap();
        let unrelated = book::create_group(&dir, "備用", "機房").unwrap();
        for (id, host, group, port) in [
            ("a", "127.0.0.1", "來源", 5902),
            ("b", "127.0.0.1", nested.as_str(), 5910),
            ("c", "198.51.100.1", unrelated.as_str(), 5900),
            ("d", "127.0.0.11", unrelated.as_str(), 5900),
        ] {
            book::save(
                &dir,
                Entry {
                    id: id.into(),
                    name: id.into(),
                    host: host.into(),
                    port,
                    password: "????".into(),
                    proxy_host: "relay".into(),
                    proxy_port: 5901,
                    group: group.into(),
                    ..Entry::default()
                },
            )
            .unwrap();
        }
        let before = std::fs::read(dir.join("Data/connections.json")).unwrap();
        let spec = AppSpec {
            dir: dir.clone(),
            exe: dir.join("VncViewer.exe"),
            role: "V".into(),
            name: "SearchTest".into(),
            title: style::TITLE.into(),
            custom_name: false,
            config: serde_json::json!({"Role":"V"}),
        };
        unsafe {
            InitCommonControlsEx(&INITCOMMONCONTROLSEX {
                dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_LISTVIEW_CLASSES | ICC_TREEVIEW_CLASSES,
            });
            ui::register("VncSuiteSearchTest", Some(proc)).unwrap();
            let mut f = exact_group_form(spec);
            let hwnd = ui::resizable_window(
                "VncSuiteSearchTest",
                style::TITLE,
                1100,
                580,
                &mut *f as *mut _ as _,
            );
            assert!(!hwnd.is_null());
            let (source, _) = tree_point(&f, "來源");
            let (backup, _) = tree_point(&f, "備用");
            let clear_visible = |button| GetWindowLongPtrW(button, GWL_STYLE) as u32 & WS_VISIBLE != 0;
            assert!(!clear_visible(f.clear_search));
            SendMessageW(f.tree, TVM_EXPAND, TVE_EXPAND as usize, backup);
            SendMessageW(f.tree, TVM_SELECTITEM, TVGN_CARET as usize, source);
            render(&mut f);
            assert_eq!(f.entries.len(), 1);
            ui::set(f.search, "127.0.0.");
            assert!(clear_visible(f.clear_search));
            let mut edit_bounds: RECT = std::mem::zeroed();
            let mut clear_bounds: RECT = std::mem::zeroed();
            GetWindowRect(f.search, &mut edit_bounds);
            GetWindowRect(f.clear_search, &mut clear_bounds);
            assert!(edit_bounds.right < clear_bounds.left);
            assert!(f.group.is_empty());
            assert_eq!(
                SendMessageW(f.tree, TVM_GETNEXTITEM, TVGN_CARET as usize, 0),
                f.tree_root
            );
            let (source, _) = tree_point(&f, "來源");
            SendMessageW(f.tree, TVM_SELECTITEM, TVGN_CARET as usize, source);
            SendMessageW(hwnd, REFRESH, 0, 0);
            assert_eq!(f.entries.len(), 1);
            assert_eq!(f.entries[0].id, "a");
            assert!(f.tree_groups.contains(&unrelated));
            ui::set(f.search, " 127.0.0.1 ");
            assert_eq!(f.entries.len(), 1);
            assert_eq!(f.entries[0].id, "a");
            assert_eq!(
                f.tree_groups.iter().map(String::as_str).collect::<HashSet<_>>(),
                HashSet::from(["來源", "目標", matching.as_str(), nested.as_str()]),
            );
            assert!(expanded_groups(&f).contains(&matching));
            assert_eq!(SendMessageW(f.tree, TVM_GETCOUNT, 0, 0), 5);
            ui::set(f.search, "198.51.100.");
            assert_eq!(f.tree_groups, ["備用", unrelated.as_str()]);
            assert_eq!(f.group, "來源");
            assert!(f.entries.is_empty());
            assert_eq!(SendMessageW(f.tree, TVM_GETCOUNT, 0, 0), 3);
            assert_eq!(SendMessageW(f.tree, TVM_GETNEXTITEM, TVGN_CARET as usize, 0), 0);
            ui::set(f.search, "127.0.0.1");
            assert_eq!(f.group, "來源");
            let (leaf_item, _) = tree_point(&f, &nested);
            SendMessageW(f.tree, TVM_SELECTITEM, TVGN_CARET as usize, leaf_item);
            SendMessageW(hwnd, REFRESH, 0, 0);
            assert_eq!(ui::value(f.search), "127.0.0.1");
            assert_eq!(f.entries.len(), 1);
            assert_eq!(f.entries[0].id, "b");
            select_ids(&f, &["b".into()]);
            let book = book::read(&dir).unwrap();
            let target = quick_connect::resolve(
                &book,
                &f.group,
                selected(&f).as_ref().map(|e| e.id.as_str()),
                &ui::value(f.search),
            )
            .unwrap();
            let quick_connect::Target::Saved(entry) = &target else {
                panic!("Saved preset lost")
            };
            assert_eq!(entry.port, 5910);
            assert_eq!(entry.proxy_host, "relay");
            assert_eq!(entry.password, "????");
            assert_eq!(
                launch_command(&f.spec, &target)
                    .get_args()
                    .collect::<Vec<_>>(),
                vec!["--session", "b"]
            );
            let (source, _) = tree_point(&f, "來源");
            SendMessageW(f.tree, TVM_SELECTITEM, TVGN_CARET as usize, source);
            ui::set(f.search, "");
            assert_eq!(f.entries.len(), 1);
            assert_eq!(SendMessageW(f.tree, TVM_GETCOUNT, 0, 0), 8);
            assert!(expanded_groups(&f).contains("備用"));
            assert!(!expanded_groups(&f).contains("目標"));
            ui::set(f.search, "203.0.113.9");
            assert!(f.entries.is_empty());
            assert_eq!(SendMessageW(f.tree, TVM_GETCOUNT, 0, 0), 1);
            let target =
                quick_connect::resolve(&book, &f.group, None, &ui::value(f.search)).unwrap();
            assert_eq!(
                launch_command(&f.spec, &target)
                    .get_args()
                    .collect::<Vec<_>>(),
                vec!["--direct-ip", "203.0.113.9"]
            );
            let mut key: MSG = std::mem::zeroed();
            key.hwnd = f.search;
            key.message = WM_KEYDOWN;
            key.wParam = VK_RETURN as usize;
            assert!(
                dispatch_search_key(f.search, &key),
                "Search Enter must dispatch before dialog navigation"
            );
            let mut posted: MSG = std::mem::zeroed();
            assert_ne!(
                PeekMessageW(&mut posted, hwnd, WM_COMMAND, WM_COMMAND, PM_REMOVE),
                0
            );
            assert_eq!(posted.wParam, QUICK_CONNECT);
            SendMessageW(f.search, WM_KEYDOWN, VK_RETURN as usize, 1 << 30);
            assert_eq!(
                PeekMessageW(&mut posted, hwnd, WM_COMMAND, WM_COMMAND, PM_REMOVE),
                0,
                "Held Enter must not launch duplicate sessions"
            );
            ui::set(f.search, "   ");
            assert!(f.group.is_empty());
            assert_eq!(SendMessageW(f.tree, TVM_GETCOUNT, 0, 0), 8);
            ui::set(f.search, "198.51.100.");
            let (match_group, _) = tree_point(&f, &unrelated);
            SendMessageW(f.tree, TVM_SELECTITEM, TVGN_CARET as usize, match_group);
            SendMessageW(f.clear_search, BM_CLICK, 0, 0);
            assert!(ui::value(f.search).is_empty());
            assert!(!clear_visible(f.clear_search));
            assert_eq!(SendMessageW(f.tree, TVM_GETCOUNT, 0, 0), 8);
            assert_eq!(f.group, unrelated);
            assert_eq!(f.entries[0].id, "c");
            assert_eq!(
                std::fs::read(dir.join("Data/connections.json")).unwrap(),
                before
            );
            DestroyWindow(hwnd);
        }
        assert!(dir
            .canonicalize()
            .unwrap()
            .starts_with(std::env::temp_dir().canonicalize().unwrap()));
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn native_context_menu_and_clipboard_commands_work_across_groups() {
        let dir = std::env::temp_dir().join(format!("vnc-menu-test-{}", security::random_key()));
        for group in ["來源", "目標"] {
            book::add_group(&dir, group).unwrap();
        }
        for id in ["one", "two", "third"] {
            book::save(
                &dir,
                Entry {
                    id: id.into(),
                    name: id.into(),
                    host: "localhost".into(),
                    port: 5900,
                    group: "來源".into(),
                    password: "????".into(),
                    ..Entry::default()
                },
            )
            .unwrap();
        }
        let spec = AppSpec {
            dir: dir.clone(),
            exe: dir.join("VncViewer.exe"),
            role: "V".into(),
            name: "MenuTest".into(),
            title: style::TITLE.into(),
            custom_name: false,
            config: serde_json::json!({"Role":"V"}),
        };
        unsafe {
            for count in [0, 1, 2] {
                let menu = create_gallery_menu(count, false);
                if count == 2 {
                    style::menu_preview(menu);
                }
                assert_eq!(GetMenuItemCount(menu), 7);
                for (position, id) in [
                    (0, ADD),
                    (1, EDIT),
                    (2, DELETE),
                    (4, CUT),
                    (5, COPY),
                    (6, PASTE),
                ] {
                    assert_eq!(GetMenuItemID(menu, position), id as u32);
                    let enabled = match id {
                        ADD => true,
                        EDIT => count == 1,
                        PASTE => false,
                        _ => count > 0,
                    };
                    assert_eq!(
                        GetMenuState(menu, id as u32, MF_BYCOMMAND) & (MF_GRAYED | MF_DISABLED)
                            == 0,
                        enabled
                    );
                }
                style::destroy_menu(menu);
            }
            let menu = create_group_menu("目標", true);
            assert_eq!(
                GetMenuState(menu, PASTE as u32, MF_BYCOMMAND) & (MF_GRAYED | MF_DISABLED),
                0
            );
            style::destroy_menu(menu);
            InitCommonControlsEx(&INITCOMMONCONTROLSEX {
                dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_LISTVIEW_CLASSES | ICC_TREEVIEW_CLASSES,
            });
            ui::register("VncSuiteMenuTest", Some(proc)).unwrap();
            let mut f = exact_group_form(spec);
            let hwnd = ui::resizable_window(
                "VncSuiteMenuTest",
                style::TITLE,
                1100,
                580,
                &mut *f as *mut _ as _,
            );
            assert!(!hwnd.is_null());
            let (source, _) = tree_point(&f, "來源");
            SendMessageW(f.tree, TVM_SELECTITEM, TVGN_CARET as usize, source);
            render(&mut f);
            let ids = vec!["one".into(), "two".into()];
            select_ids(&f, &ids);
            let index = f.entries.iter().position(|e| e.id == "one").unwrap();
            let mut rect = RECT {
                left: LVIR_ICON as i32,
                ..std::mem::zeroed()
            };
            assert_ne!(
                SendMessageW(f.list, LVM_GETITEMRECT, index, &mut rect as *mut _ as isize),
                0
            );
            let mut point = POINT {
                x: rect.left + 8,
                y: rect.top + 8,
            };
            ClientToScreen(f.list, &mut point);
            context_selection(&f, point);
            assert_eq!(
                selected_ids(&f),
                ids,
                "Right click on a selected thumbnail must retain the batch"
            );
            assert_ne!(IsWindowEnabled(f.buttons[2]), 0);
            assert_eq!(IsWindowEnabled(f.buttons[1]), 0);
            SendMessageW(hwnd, WM_COMMAND, COPY, 0);
            assert!(f.clipboard.available());
            assert_eq!(book::read(&dir).unwrap().entries.len(), 3);
            let (target, _) = tree_point(&f, "目標");
            SendMessageW(f.tree, TVM_SELECTITEM, TVGN_CARET as usize, target);
            SendMessageW(hwnd, WM_COMMAND, PASTE, 0);
            assert_eq!(f.group, "目標");
            assert_eq!(f.entries.len(), 2);
            assert_eq!(selected_ids(&f).len(), 2);
            assert!(f
                .entries
                .iter()
                .all(|e| !ids.contains(&e.id) && e.group == "目標" && e.password == "????"));
            let (source, _) = tree_point(&f, "來源");
            SendMessageW(f.tree, TVM_SELECTITEM, TVGN_CARET as usize, source);
            render(&mut f);
            select_ids(&f, &ids);
            SendMessageW(hwnd, WM_COMMAND, CUT, 0);
            assert_eq!(f.clipboard.cut_ids().len(), 2);
            for (index, entry) in f.entries.iter().enumerate() {
                assert_eq!(
                    SendMessageW(f.list, LVM_GETITEMSTATE, index, LVIS_CUT as isize) != 0,
                    ids.contains(&entry.id)
                );
            }
            assert_eq!(
                book::read(&dir)
                    .unwrap()
                    .entries
                    .iter()
                    .filter(|e| e.group == "來源")
                    .count(),
                3
            );
            SendMessageW(f.tree, TVM_SELECTITEM, TVGN_CARET as usize, target);
            SendMessageW(hwnd, WM_COMMAND, PASTE, 0);
            assert!(!f.clipboard.available());
            assert_eq!(f.entries.len(), 4);
            let mut selected = selected_ids(&f);
            selected.sort();
            assert_eq!(selected, ids);
            assert_eq!(
                book::read(&dir)
                    .unwrap()
                    .entries
                    .iter()
                    .filter(|e| e.group == "來源")
                    .count(),
                1
            );
            let unchanged = std::fs::read(dir.join("Data/connections.json")).unwrap();
            SendMessageW(hwnd, WM_COMMAND, CUT, 0);
            SendMessageW(hwnd, WM_COMMAND, IDCANCEL as usize, 0);
            assert!(!f.clipboard.available());
            assert_eq!(
                std::fs::read(dir.join("Data/connections.json")).unwrap(),
                unchanged
            );
            for index in 0..f.entries.len() {
                assert_eq!(
                    SendMessageW(f.list, LVM_GETITEMSTATE, index, LVIS_CUT as isize),
                    0
                );
            }
            SendMessageW(hwnd, WM_COMMAND, COPY, 0);
            SendMessageW(f.tree, TVM_SELECTITEM, TVGN_CARET as usize, f.tree_root);
            SendMessageW(hwnd, WM_COMMAND, PASTE, 0);
            let pasted = selected_ids(&f);
            assert_eq!(pasted.len(), 2);
            assert!(f.group.is_empty());
            assert!(f
                .entries
                .iter()
                .filter(|e| pasted.contains(&e.id))
                .all(|e| e.group.is_empty()));
            assert_eq!(f.entries.len(), 2);
            assert!(f.entries.iter().all(|e| e.password == "????"));
            DestroyWindow(hwnd);
        }
        assert!(dir
            .canonicalize()
            .unwrap()
            .starts_with(std::env::temp_dir().canonicalize().unwrap()));
        std::fs::remove_dir_all(dir).unwrap();
    }
    unsafe fn tree_point(f: &Form, group: &str) -> (HTREEITEM, POINT) {
        let item = if group.is_empty() {
            f.tree_root
        } else {
            f.tree_items[f
                .tree_groups
                .iter()
                .position(|id| id == group)
                .expect("Missing test group")]
        };
        SendMessageW(f.tree, TVM_ENSUREVISIBLE, 0, item);
        let mut rect: RECT = std::mem::zeroed();
        (&mut rect as *mut _ as *mut HTREEITEM).write_unaligned(item);
        assert_ne!(
            SendMessageW(f.tree, TVM_GETITEMRECT, 1, &mut rect as *mut _ as isize),
            0
        );
        let mut point = POINT {
            x: rect.left + 4,
            y: (rect.top + rect.bottom) / 2,
        };
        ClientToScreen(f.tree, &mut point);
        (item, point)
    }
    unsafe fn mouse(hwnd: HWND, msg: u32, mut screen: POINT) {
        ScreenToClient(hwnd, &mut screen);
        let l = (screen.x as u16 as u32) | ((screen.y as u16 as u32) << 16);
        SendMessageW(hwnd, msg, 0, l as isize);
    }
    unsafe fn start_drag(hwnd: HWND, f: &Form) {
        let notification = NMLISTVIEW {
            hdr: NMHDR {
                hwndFrom: f.list,
                idFrom: 201,
                code: LVN_BEGINDRAG,
            },
            iItem: 0,
            ..std::mem::zeroed()
        };
        SendMessageW(hwnd, WM_NOTIFY, 201, &notification as *const _ as isize);
    }
    #[test]
    fn native_multi_selection_drag_drop_home_and_cancel_preserve_profiles() {
        let dir = std::env::temp_dir().join(format!("vnc-drag-test-{}", security::random_key()));
        for group in ["來源", "目標"] {
            book::add_group(&dir, group).unwrap();
        }
        for id in ["a", "b", "c"] {
            book::save(
                &dir,
                Entry {
                    id: id.into(),
                    name: id.into(),
                    host: "localhost".into(),
                    port: 5900,
                    group: "來源".into(),
                    password: "????".into(),
                    ..Entry::default()
                },
            )
            .unwrap();
        }
        let spec = AppSpec {
            dir: dir.clone(),
            exe: dir.join("VncViewer.exe"),
            role: "V".into(),
            name: "DragTest".into(),
            title: style::TITLE.into(),
            custom_name: false,
            config: serde_json::json!({"Role":"V"}),
        };
        unsafe {
            InitCommonControlsEx(&INITCOMMONCONTROLSEX {
                dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_LISTVIEW_CLASSES | ICC_TREEVIEW_CLASSES,
            });
            ui::register("VncSuiteDragTest", Some(proc)).unwrap();
            let mut f = exact_group_form(spec);
            let hwnd = ui::resizable_window(
                "VncSuiteDragTest",
                style::TITLE,
                1100,
                580,
                &mut *f as *mut _ as _,
            );
            assert!(!hwnd.is_null());
            let (source, _) = tree_point(&f, "來源");
            SendMessageW(f.tree, TVM_SELECTITEM, TVGN_CARET as usize, source);
            render(&mut f);
            assert_eq!(
                GetWindowLongPtrW(f.list, GWL_STYLE) as u32 & LVS_SINGLESEL,
                0,
                "Native marquee/Ctrl/Shift selection requires multi-select style"
            );
            for index in [0, 1] {
                let value = LVITEMW {
                    stateMask: LVIS_SELECTED | LVIS_FOCUSED,
                    state: LVIS_SELECTED | if index == 0 { LVIS_FOCUSED } else { 0 },
                    ..std::mem::zeroed()
                };
                SendMessageW(f.list, LVM_SETITEMSTATE, index, &value as *const _ as isize);
            }
            assert_eq!(selected_ids(&f), vec!["a", "b"]);
            assert!(selected(&f).is_none());
            assert_eq!(IsWindowEnabled(f.buttons[1]), 0);
            let cached = thumbnails::path(&dir, &f.entries[0]);
            std::fs::create_dir_all(cached.parent().unwrap()).unwrap();
            std::fs::write(&cached, b"retained cached image fixture").unwrap();
            let (target, point) = tree_point(&f, "目標");
            start_drag(hwnd, &f);
            assert_eq!(f.drag.as_ref().unwrap().ids.len(), 2);
            book::update(&dir, |book| {
                book.entries[0].last_connected = 456;
                book.entries[0].password = "fresh".into();
                Ok(())
            })
            .unwrap();
            SendMessageW(hwnd, WM_TIMER, 1, 0);
            assert_eq!(selected_ids(&f), vec!["a", "b"]);
            mouse(hwnd, WM_MOUSEMOVE, point);
            assert_eq!(
                SendMessageW(f.tree, TVM_GETNEXTITEM, TVGN_DROPHILITE as usize, 0),
                target
            );
            assert_eq!(
                SendMessageW(f.tree, TVM_GETNEXTITEM, TVGN_CARET as usize, 0),
                source
            );
            mouse(hwnd, WM_LBUTTONUP, point);
            assert!(f.drag.is_none());
            let saved = book::read(&dir).unwrap();
            assert_eq!(
                saved.entries.iter().filter(|e| e.group == "目標").count(),
                2
            );
            assert_eq!(saved.entries[0].last_connected, 456);
            assert_eq!(saved.entries[0].password, "fresh");
            assert!(selected_ids(&f).is_empty());
            assert!(f.entries.iter().all(|e| e.id != "a" && e.id != "b"));
            SendMessageW(f.tree, TVM_SELECTITEM, TVGN_CARET as usize, target);
            render(&mut f);
            select_ids(&f, &["a".into(), "b".into()]);
            assert_eq!(thumbnails::path(&dir, &f.entries[0]), cached);
            assert_eq!(
                std::fs::read(&cached).unwrap(),
                b"retained cached image fixture"
            );
            book::update(&dir, |book| {
                book.entries[0].name = "z".into();
                Ok(())
            })
            .unwrap();
            render(&mut f);
            let mut ids = selected_ids(&f);
            ids.sort();
            assert_eq!(ids, vec!["a", "b"]);
            let focused = SendMessageW(f.list, LVM_GETNEXTITEM, usize::MAX, LVNI_FOCUSED as isize);
            assert_eq!(f.entries[focused as usize].id, "a");
            start_drag(hwnd, &f);
            let (_, home) = tree_point(&f, "");
            mouse(hwnd, WM_LBUTTONUP, home);
            assert_eq!(
                book::read(&dir)
                    .unwrap()
                    .entries
                    .iter()
                    .filter(|e| e.group.is_empty())
                    .count(),
                2
            );
            SendMessageW(f.tree, TVM_SELECTITEM, TVGN_CARET as usize, f.tree_root);
            render(&mut f);
            select_ids(&f, &["a".into(), "b".into()]);
            let unchanged = std::fs::read(dir.join("Data/connections.json")).unwrap();
            for cancel in [WM_CANCELMODE, WM_CAPTURECHANGED, WM_KEYDOWN, WM_COMMAND] {
                start_drag(hwnd, &f);
                mouse(hwnd, WM_MOUSEMOVE, point);
                SendMessageW(
                    hwnd,
                    cancel,
                    if cancel == WM_KEYDOWN {
                        VK_ESCAPE as usize
                    } else if cancel == WM_COMMAND {
                        IDCANCEL as usize
                    } else {
                        0
                    },
                    0,
                );
                assert!(f.drag.is_none());
                assert_eq!(
                    SendMessageW(f.tree, TVM_GETNEXTITEM, TVGN_DROPHILITE as usize, 0),
                    0
                );
                assert_eq!(
                    std::fs::read(dir.join("Data/connections.json")).unwrap(),
                    unchanged
                );
            }
            start_drag(hwnd, &f);
            mouse(hwnd, WM_MOUSEMOVE, point);
            let mut outside = POINT { x: 1, y: 1 };
            ClientToScreen(hwnd, &mut outside);
            mouse(hwnd, WM_LBUTTONUP, outside);
            assert!(f.drag.is_none());
            assert_eq!(
                std::fs::read(dir.join("Data/connections.json")).unwrap(),
                unchanged
            );
            let a = f.entries.iter().position(|e| e.id == "a").unwrap();
            let focus = LVITEMW {
                stateMask: LVIS_SELECTED | LVIS_FOCUSED,
                state: LVIS_FOCUSED,
                ..std::mem::zeroed()
            };
            SendMessageW(f.list, LVM_SETITEMSTATE, a, &focus as *const _ as isize);
            SendMessageW(f.list, LVM_SETSELECTIONMARK, 0, a as isize);
            book::update(&dir, |book| {
                book.entries.iter_mut().find(|e| e.id == "a").unwrap().name = "0".into();
                Ok(())
            })
            .unwrap();
            render(&mut f);
            assert_eq!(selected_ids(&f), vec!["b"]);
            let focused = SendMessageW(f.list, LVM_GETNEXTITEM, usize::MAX, LVNI_FOCUSED as isize);
            let anchor = SendMessageW(f.list, LVM_GETSELECTIONMARK, 0, 0);
            assert_eq!(f.entries[focused as usize].id, "a");
            assert_eq!(
                f.entries[anchor as usize].id, "a",
                "Shift range anchor must follow identity after reordering"
            );
            let (source, _) = tree_point(&f, "來源");
            SendMessageW(f.tree, TVM_SELECTITEM, TVGN_CARET as usize, source);
            render(&mut f);
            assert_eq!(f.entries.len(), 1);
            assert_eq!(f.entries[0].id, "c");
            let select = LVITEMW {
                stateMask: LVIS_SELECTED,
                state: LVIS_SELECTED,
                ..std::mem::zeroed()
            };
            SendMessageW(f.list, LVM_SETITEMSTATE, 0, &select as *const _ as isize);
            start_drag(hwnd, &f);
            mouse(hwnd, WM_LBUTTONUP, point);
            assert!(f.entries.is_empty());
            assert_eq!(f.group, "來源");
            assert_eq!(
                book::read(&dir)
                    .unwrap()
                    .entries
                    .iter()
                    .find(|e| e.id == "c")
                    .unwrap()
                    .group,
                "目標"
            );
            DestroyWindow(hwnd);
        }
        assert!(dir
            .canonicalize()
            .unwrap()
            .starts_with(std::env::temp_dir().canonicalize().unwrap()));
        std::fs::remove_dir_all(dir).unwrap();
    }
    pub(crate) unsafe fn preview(hwnd: HWND, width: i32, height: i32) {
        let Some(folder) = std::env::var_os("VNC_MANAGER_RENDER_DIR") else {
            return;
        };
        // Render only our private test window into memory. No desktop capture.
        let folder = std::path::PathBuf::from(folder);
        std::fs::create_dir_all(&folder).unwrap();
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..std::mem::zeroed()
        };
        let mut pixels = std::ptr::null_mut();
        let bitmap = CreateDIBSection(
            null_mut(),
            &info,
            DIB_RGB_COLORS,
            &mut pixels,
            null_mut(),
            0,
        );
        assert!(!bitmap.is_null());
        let dc = CreateCompatibleDC(null_mut());
        let old = SelectObject(dc, bitmap);
        SendMessageW(hwnd, WM_PRINTCLIENT, dc as usize, PRF_CLIENT as isize);
        let mut child = GetWindow(hwnd, GW_CHILD);
        while !child.is_null() {
            let mut rect: RECT = std::mem::zeroed();
            GetWindowRect(child, &mut rect);
            MapWindowPoints(null_mut(), hwnd, &mut rect as *mut _ as *mut POINT, 2);
            let saved = SaveDC(dc);
            SetViewportOrgEx(dc, rect.left, rect.top, std::ptr::null_mut());
            IntersectClipRect(dc, 0, 0, rect.right - rect.left, rect.bottom - rect.top);
            SendMessageW(
                child,
                WM_PRINT,
                dc as usize,
                (PRF_CLIENT | PRF_CHILDREN | PRF_ERASEBKGND) as isize,
            );
            RestoreDC(dc, saved);
            child = GetWindow(child, GW_HWNDNEXT);
        }
        GdiFlush();
        let size = (width * height * 4) as u32;
        let mut bytes = Vec::new();
        bytes.extend(b"BM");
        bytes.extend((54 + size).to_le_bytes());
        bytes.extend([0; 4]);
        bytes.extend(54u32.to_le_bytes());
        bytes.extend(40u32.to_le_bytes());
        bytes.extend(width.to_le_bytes());
        bytes.extend((-height).to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(32u16.to_le_bytes());
        bytes.extend([0; 24]);
        bytes.extend(std::slice::from_raw_parts(
            pixels as *const u8,
            size as usize,
        ));
        std::fs::write(folder.join(format!("manager-{width}.bmp")), bytes).unwrap();
        SelectObject(dc, old);
        DeleteDC(dc);
        DeleteObject(bitmap);
    }
    #[test]
    fn native_tree_selection_filters_gallery_and_protects_home_menu() {
        // Construct our own unshown test window. No user app, desktop input,
        // remote endpoint, or existing address book is accessed.
        let dir = std::env::temp_dir().join(format!("vnc-tree-test-{}", security::random_key()));
        book::add_group(&dir, "研發").unwrap();
        book::add_group(&dir, "空群組").unwrap();
        for (id, group) in [("one", "研發"), ("two", "")] {
            book::save(
                &dir,
                Entry {
                    id: id.into(),
                    name: id.into(),
                    host: if id == "one" {
                        "192.0.2.1"
                    } else {
                        "192.0.2.2"
                    }
                    .into(),
                    port: 5900,
                    password: "????".into(),
                    group: group.into(),
                    ..Entry::default()
                },
            )
            .unwrap();
        }
        let spec = AppSpec {
            dir: dir.clone(),
            exe: dir.join("VncViewer.exe"),
            role: "V".into(),
            name: "TestViewer".into(),
            title: "VNC Viewer".into(),
            custom_name: false,
            config: serde_json::json!({"Role":"V"}),
        };
        unsafe {
            InitCommonControlsEx(&INITCOMMONCONTROLSEX {
                dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_LISTVIEW_CLASSES | ICC_TREEVIEW_CLASSES,
            });
            ui::register("VncSuiteViewerGroupTest", Some(proc)).unwrap();
            let mut f = exact_group_form(spec);
            let hwnd = ui::resizable_window(
                "VncSuiteViewerGroupTest",
                style::TITLE,
                1100,
                580,
                &mut *f as *mut _ as _,
            );
            assert!(!hwnd.is_null() && f.tree_root != 0);
            assert_ne!(SendMessageW(hwnd, WM_GETICON, ICON_BIG as usize, 0), 0);
            assert_ne!(SendMessageW(hwnd, WM_GETICON, ICON_SMALL as usize, 0), 0);
            assert_eq!(ui::value(hwnd), style::TITLE);
            assert_eq!(
                GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & (WS_THICKFRAME | WS_MAXIMIZEBOX),
                WS_THICKFRAME | WS_MAXIMIZEBOX
            );
            assert!(
                FindWindowExW(hwnd, null_mut(), wide("STATIC").as_ptr(), std::ptr::null())
                    .is_null()
            );
            assert_eq!(SendMessageW(f.tree, TVM_GETCOUNT, 0, 0), 3);
            assert_eq!(f.entries.len(), 1);
            assert!(f.new_entry().group.is_empty());
            let menu = create_group_menu("", false);
            assert_eq!(GetMenuItemCount(menu), 8);
            assert_eq!(GetMenuItemID(menu, 6), IMPORT as u32);
            assert_eq!(GetMenuItemID(menu, 7), EXPORT as u32);
            assert_eq!(GetMenuItemID(menu, 0), ADD as u32);
            assert_eq!(GetMenuItemID(menu, 2), GROUP_ADD as u32);
            assert!((0..GetMenuItemCount(menu)).all(|i| GetMenuItemID(menu, i) != SHOW_ALL as u32));
            style::destroy_menu(menu);
            ui::set(f.search, "no-matches");
            SendMessageW(hwnd, WM_COMMAND, SHOW_ALL, 0);
            assert!(f.show_all && f.group.is_empty());
            assert_eq!(ui::value(f.search), "no-matches");
            assert!(f.entries.is_empty());
            assert_eq!(ui::value(f.buttons[4]), "隱藏所有");
            ui::set(f.search, "");
            assert_eq!(f.entries.len(), 2);
            assert!(f.new_entry().group.is_empty());
            SendMessageW(hwnd, WM_TIMER, 1, 0);
            assert_eq!(f.entries.len(), 2, "Timer refresh must retain Show All");
            let (_, mut home_point) = tree_point(&f, "");
            ScreenToClient(f.tree, &mut home_point);
            let mut tree_bounds: RECT = std::mem::zeroed();
            GetClientRect(f.tree, &mut tree_bounds);
            home_point.x = tree_bounds.right - 3;
            ClientToScreen(f.tree, &mut home_point);
            mouse(f.tree, WM_LBUTTONDOWN, home_point);
            render(&mut f);
            assert!(f.show_all);
            assert_eq!(
                f.entries.len(),
                2,
                "Clicking Home must retain the recursive toggle"
            );
            SendMessageW(hwnd, WM_COMMAND, SHOW_ALL, 0);
            assert!(!f.show_all);
            assert_eq!(ui::value(f.buttons[4]), "顯示所有");
            assert_eq!(f.entries.len(), 1);
            SendMessageW(hwnd, WM_COMMAND, SHOW_ALL, 0);
            let mut item = SendMessageW(f.tree, TVM_GETNEXTITEM, TVGN_CHILD as usize, f.tree_root);
            loop {
                assert_ne!(item, 0);
                SendMessageW(f.tree, TVM_SELECTITEM, TVGN_CARET as usize, item);
                if f.group == "研發" {
                    break;
                }
                item = SendMessageW(f.tree, TVM_GETNEXTITEM, TVGN_NEXT as usize, item);
            }
            render(&mut f);
            assert_eq!(f.entries.len(), 1);
            assert_eq!(f.entries[0].id, "one");
            assert!(f.show_all);
            assert_eq!(f.new_entry().group, "研發");
            let menu = create_group_menu(&f.group, false);
            assert_eq!(GetMenuItemCount(menu), 10);
            assert_eq!(GetMenuItemID(menu, 8), IMPORT as u32);
            assert_eq!(GetMenuItemID(menu, 9), EXPORT as u32);
            assert_eq!(GetMenuItemID(menu, 4), GROUP_DELETE as u32);
            style::destroy_menu(menu);
            book::delete_group(&dir, "研發").unwrap();
            render(&mut f);
            assert!(f.group.is_empty());
            assert_eq!(
                SendMessageW(f.tree, TVM_GETNEXTITEM, TVGN_CARET as usize, 0),
                f.tree_root
            );
            assert_eq!(f.entries.len(), 2);
            assert!(f
                .entries
                .iter()
                .all(|e| e.password == "????" && e.group.is_empty()));
            for index in 0..12 {
                book::save(
                    &dir,
                    Entry {
                        id: format!("grid-{index}"),
                        name: format!("工作站 {:02}", index + 1),
                        host: "localhost".into(),
                        port: 5900,
                        password: "????".into(),
                        ..Entry::default()
                    },
                )
                .unwrap();
            }
            render(&mut f);
            let selection = LVITEMW {
                stateMask: LVIS_SELECTED | LVIS_FOCUSED,
                state: LVIS_SELECTED | LVIS_FOCUSED,
                ..std::mem::zeroed()
            };
            SendMessageW(f.list, LVM_SETITEMSTATE, 3, &selection as *const _ as isize);
            let chosen = selected(&f).unwrap().id;
            let mut columns = Vec::new();
            let height = style::px(580, f.dpi);
            for logical_width in [720, 1100, 1450, 720] {
                let width = style::px(logical_width, f.dpi);
                let mut outer = RECT {
                    left: 0,
                    top: 0,
                    right: width,
                    bottom: height,
                };
                AdjustWindowRectEx(&mut outer, GetWindowLongPtrW(hwnd, GWL_STYLE) as u32, 0, 0);
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    0,
                    0,
                    outer.right - outer.left,
                    outer.bottom - outer.top,
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
                // A runner's display can cap the outer window width. Exercise the
                // same child-control layout at the requested client dimensions.
                layout_client(hwnd, &f, width, height);
                let positions = (0..f.entries.len())
                    .map(|index| {
                        let mut point: POINT = std::mem::zeroed();
                        assert_ne!(
                            SendMessageW(
                                f.list,
                                LVM_GETITEMPOSITION,
                                index,
                                &mut point as *mut _ as isize
                            ),
                            0
                        );
                        point
                    })
                    .collect::<Vec<_>>();
                let row = positions.iter().filter(|p| p.y == positions[0].y).count();
                columns.push(row);
                assert_eq!(selected(&f).unwrap().id, chosen);
                assert_eq!(GetWindowLongPtrW(f.list, GWL_STYLE) as u32 & WS_HSCROLL, 0);
                let selected =
                    SendMessageW(f.list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize)
                        as usize;
                let mut bounds = RECT {
                    left: LVIR_BOUNDS as i32,
                    ..std::mem::zeroed()
                };
                let mut icon = RECT {
                    left: LVIR_ICON as i32,
                    ..std::mem::zeroed()
                };
                SendMessageW(
                    f.list,
                    LVM_GETITEMRECT,
                    selected,
                    &mut bounds as *mut _ as isize,
                );
                SendMessageW(
                    f.list,
                    LVM_GETITEMRECT,
                    selected,
                    &mut icon as *mut _ as isize,
                );
                let mut image_width = 0;
                let mut image_height = 0;
                ImageList_GetIconSize(f.images, &mut image_width, &mut image_height);
                let tile = style::tile_layout(bounds, icon, image_width, image_height, f.dpi);
                assert!(
                    tile.image.left > tile.focus.left && tile.image.right < tile.focus.right,
                    "The complete native image must fit horizontally inside the selection frame"
                );
                assert!(
                    tile.image.top > tile.focus.top && tile.image.bottom < tile.focus.bottom,
                    "The complete native image must fit vertically inside the selection frame"
                );
                preview(hwnd, width, height);
            }
            assert_eq!(
                columns,
                vec![1, 3, 4, 1],
                "Gallery must reflow on grow and shrink"
            );
            ui::set(f.search, "192.0.2.1");
            render(&mut f);
            assert_eq!(f.entries.len(), 1);
            assert_eq!(f.entries[0].id, "one");
            ui::set(f.search, "");
            render(&mut f);
            assert_eq!(f.entries.len(), 14);
            assert!(book::read(&dir)
                .unwrap()
                .entries
                .iter()
                .all(|e| e.password == "????"));
            DestroyWindow(hwnd);
        }
        assert_eq!(dir.parent(), Some(std::env::temp_dir().as_path()));
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn blocked_viewer_launch_does_not_delay_other_connections() {
        use std::{io::Empty, time::Duration};

        let timeout = Duration::from_secs(3);
        let (errors, receive_errors) = mpsc::channel();
        let (started, receive_started) = mpsc::channel();
        let (release, wait_for_release) = mpsc::channel();

        viewer_launch::spawn(
            move || -> Result<Empty, String> {
                started.send(()).unwrap();
                wait_for_release.recv().map_err(|error| error.to_string())?;
                Ok(std::io::empty())
            },
            |_| {},
        )
        .unwrap();
        receive_started.recv_timeout(timeout).unwrap();

        viewer_launch::spawn(
            || Err::<Empty, _>("second Viewer launch failed".into()),
            move |event| {
                if let LaunchEvent::Failed(error) = event {
                    errors.send(error).unwrap();
                }
            },
        )
        .unwrap();
        assert_eq!(
            receive_errors.recv_timeout(timeout).unwrap(),
            "second Viewer launch failed"
        );
        release.send(()).unwrap();
    }

    // Child-process fixture uses the real manager entry point. Its private
    // namespace exists only in test builds, never in distributed executables.
    #[test]
    fn manager_process_fixture() {
        let Ok(folder) = std::env::var("VNC_INSTANCE_FIXTURE_DIR") else {
            return;
        };
        let dir = std::path::PathBuf::from(folder);
        crate::viewer_ui::run(AppSpec {
            exe: dir.join("VncViewer.exe"),
            dir,
            role: "V".into(),
            name: "Fixture".into(),
            title: "VNC Viewer".into(),
            custom_name: false,
            config: serde_json::json!({"Role":"V"}),
        })
        .unwrap();
    }

    #[test]
    fn manager_process_reuses_restores_and_restarts_its_own_window() {
        use crate::single_instance::{find_property, user_scope};
        use std::{
            os::windows::process::CommandExt,
            process::{Child, Command},
        };
        use std::{
            thread,
            time::{Duration, Instant},
        };
        struct Fixture(Child);
        impl Drop for Fixture {
            fn drop(&mut self) {
                if self.0.try_wait().ok().flatten().is_none() {
                    let _ = self.0.kill();
                    let _ = self.0.wait();
                }
            }
        }
        fn finish(child: &mut Child) {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                if let Some(status) = child.try_wait().unwrap() {
                    assert!(status.success());
                    break;
                }
                assert!(Instant::now() < deadline, "Fixture process did not finish");
                thread::sleep(Duration::from_millis(25));
            }
        }
        let scope = security::random_key();
        let dir = std::env::temp_dir().join(format!("vnc-instance-{scope}"));
        std::fs::create_dir_all(&dir).unwrap();
        let manager_role = if is_ad_viewer() {
            "ADManager"
        } else {
            "Manager"
        };
        let property = wide(format!(
            "Local\\VncDesktopSuite.{}.Fixture.{scope}.{manager_role}.Window",
            user_scope().unwrap()
        ));
        let launch = || {
            Fixture(
                Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "viewer_ui::tests::manager_process_fixture"])
                    .env("VNC_INSTANCE_FIXTURE_SCOPE", &scope)
                    .env("VNC_INSTANCE_FIXTURE_DIR", &dir)
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .creation_flags(0x08000000)
                    .spawn()
                    .unwrap(),
            )
        };
        let wait_window = |pid| unsafe {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                if let Some(hwnd) = find_property(&property) {
                    let mut actual = 0;
                    GetWindowThreadProcessId(hwnd, &mut actual);
                    if actual == pid {
                        break hwnd;
                    }
                }
                assert!(Instant::now() < deadline, "Manager fixture window missing");
                thread::sleep(Duration::from_millis(25));
            }
        };
        let mut first = launch();
        let hwnd = wait_window(first.0.id());
        unsafe {
            ShowWindowAsync(hwnd, SW_MINIMIZE);
        }
        let deadline = Instant::now() + Duration::from_secs(2);
        while unsafe { IsIconic(hwnd) } == 0 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(25));
        }
        assert_ne!(unsafe { IsIconic(hwnd) }, 0);
        let mut second = launch();
        finish(&mut second.0);
        assert!(first.0.try_wait().unwrap().is_none());
        let deadline = Instant::now() + Duration::from_secs(2);
        while unsafe { IsIconic(hwnd) } != 0 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(25));
        }
        assert_eq!(unsafe { IsIconic(hwnd) }, 0);
        assert_eq!(unsafe { find_property(&property) }, Some(hwnd));
        unsafe {
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
        }
        finish(&mut first.0);
        let mut restarted = launch();
        let hwnd = wait_window(restarted.0.id());
        unsafe {
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
        }
        finish(&mut restarted.0);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
