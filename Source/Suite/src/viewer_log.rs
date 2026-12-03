//! Modeless log list; bounded disk reads stay off the manager's UI thread.
use crate::language::t;
use crate::{app::*, logging, manager_style as style, native_ui as ui};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::{mpsc, Arc, Mutex},
    time::{Duration, SystemTime},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::Time::*,
    UI::{Controls::*, HiDpi::GetDpiForWindow, Shell::*, WindowsAndMessaging::*},
};

const CLASS: &str = "VncViewerLogList";
const LIST: usize = 201;
const CLOSE: usize = IDCANCEL as usize;
const MAX_ROWS: usize = 2000;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Row {
    time: String,
    message: String,
    key: String,
}
fn timestamp(seconds: u64) -> String {
    let Some(ticks) = seconds
        .checked_mul(10_000_000)
        .and_then(|value| value.checked_add(116_444_736_000_000_000))
    else {
        return String::new();
    };
    let filetime = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    unsafe {
        let mut utc: SYSTEMTIME = std::mem::zeroed();
        let mut local: SYSTEMTIME = std::mem::zeroed();
        if FileTimeToSystemTime(&filetime, &mut utc) == 0
            || SystemTimeToTzSpecificLocalTime(null(), &utc, &mut local) == 0
        {
            return String::new();
        }
        format!(
            "{:04}/{:02}/{:02} {:02}:{:02}:{:02}",
            local.wYear, local.wMonth, local.wDay, local.wHour, local.wMinute, local.wSecond
        )
    }
}
fn paths(dir: &Path) -> Vec<PathBuf> {
    (0..logging::MAX_FILES)
        .map(|index| {
            dir.join(if index == 0 {
                "Logs/service.log".into()
            } else {
                format!("Logs/service.log.{index}")
            })
        })
        .collect()
}
type Fingerprint = Vec<Option<(u64, Option<SystemTime>)>>;
fn fingerprint(dir: &Path) -> Result<Fingerprint, String> {
    paths(dir)
        .into_iter()
        .map(|path| match fs::metadata(path) {
            Ok(metadata) => Ok(Some((metadata.len(), metadata.modified().ok()))),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(format!("無法讀取日誌：{error}")),
        })
        .collect()
}
fn load(dir: &Path) -> Result<Vec<Row>, String> {
    let mut rows = Vec::new();
    let mut repeated = HashMap::<String, usize>::new();
    for path in paths(dir) {
        let mut file = match File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(format!("無法讀取日誌：{error}")),
        };
        let length = file.metadata().map_err(|e| e.to_string())?.len();
        let start = length.saturating_sub(logging::MAX_BYTES);
        file.seek(SeekFrom::Start(start))
            .map_err(|e| e.to_string())?;
        let mut bytes = Vec::new();
        file.take(length - start)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        let begin = if start > 0 {
            bytes
                .iter()
                .position(|byte| *byte == b'\n')
                .map_or(bytes.len(), |index| index + 1)
        } else {
            0
        };
        let Some(last) = bytes.iter().rposition(|byte| *byte == b'\n') else {
            continue;
        };
        if begin > last {
            continue;
        }
        for line in bytes[begin..=last].split(|byte| *byte == b'\n').rev() {
            if line.is_empty() {
                continue;
            }
            let key = crate::security::fingerprint(line);
            let occurrence = repeated.entry(key.clone()).or_default();
            *occurrence += 1;
            let text = String::from_utf8_lossy(&line[..line.len().min(32768)]);
            let (time, message) = text
                .strip_prefix('[')
                .and_then(|line| line.split_once("] "))
                .and_then(|(seconds, message)| {
                    seconds
                        .parse::<u64>()
                        .ok()
                        .map(|seconds| (timestamp(seconds), message))
                })
                .unwrap_or_else(|| (String::new(), text.as_ref()));
            let message: String = message
                .chars()
                .filter(|character| !character.is_control() || *character == '\t')
                .take(8192)
                .collect();
            rows.push(Row {
                time,
                message,
                key: format!("{key}:{occurrence}"),
            });
            if rows.len() == MAX_ROWS {
                return Ok(rows);
            }
        }
    }
    Ok(rows)
}
struct Reader {
    updates: Arc<Mutex<Option<Result<Vec<Row>, String>>>>,
    stop: mpsc::Sender<()>,
}
impl Reader {
    fn start(dir: PathBuf) -> Result<Self, String> {
        Self::start_with(dir, load)
    }
    fn start_with(
        dir: PathBuf,
        read: impl Fn(&Path) -> Result<Vec<Row>, String> + Send + 'static,
    ) -> Result<Self, String> {
        let updates = Arc::new(Mutex::new(None));
        let shared = updates.clone();
        let (stop, signal) = mpsc::channel();
        std::thread::Builder::new()
            .name("viewer-log-reader".into())
            .spawn(move || {
                let mut previous = None;
                loop {
                    match fingerprint(&dir) {
                        Ok(current) if previous.as_ref() != Some(&current) => {
                            let result = read(&dir);
                            if result.is_ok() {
                                previous = Some(current);
                            }
                            *shared.lock().unwrap() = Some(result);
                        }
                        Err(error) => *shared.lock().unwrap() = Some(Err(error)),
                        _ => {}
                    }
                    if signal.recv_timeout(Duration::from_secs(1))
                        != Err(mpsc::RecvTimeoutError::Timeout)
                    {
                        break;
                    }
                }
            })
            .map_err(|_| t("無法啟動日誌讀取。", "Could not start the log reader.").to_owned())?;
        Ok(Self { updates, stop })
    }
    fn take(&self) -> Option<Result<Vec<Row>, String>> {
        self.updates.lock().unwrap().take()
    }
}
impl Drop for Reader {
    fn drop(&mut self) {
        let _ = self.stop.send(());
    } // Never join a blocked filesystem read on the UI thread.
}

struct Form {
    font: HFONT,
    dpi: u32,
    list: HWND,
    status: HWND,
    close: HWND,
    rows: Vec<Row>,
    reader: Reader,
}
impl Drop for Form {
    fn drop(&mut self) {
        unsafe {
            if !self.font.is_null() {
                DeleteObject(self.font);
            }
        }
    }
}
pub struct Window {
    hwnd: HWND,
    form: Box<Form>,
}
impl Window {
    pub unsafe fn open(parent: HWND, dir: PathBuf) -> Result<Self, String> {
        let mut form = Box::new(Form {
            font: null_mut(),
            dpi: GetDpiForWindow(parent).max(96),
            list: null_mut(),
            status: null_mut(),
            close: null_mut(),
            rows: Vec::new(),
            reader: Reader::start(dir)?,
        });
        InitCommonControlsEx(&INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_LISTVIEW_CLASSES,
        });
        ui::register(CLASS, Some(proc))?;
        let hwnd = ui::owned_resizable_window(
            CLASS,
            t("日誌", "Logs"),
            style::px(900, form.dpi),
            style::px(480, form.dpi),
            parent,
            &mut *form as *mut _ as _,
        );
        if hwnd.is_null() {
            return Err(win_error(t(
                "無法開啟日誌視窗",
                "Could not open the log window",
            )));
        }
        let window = Self { hwnd, form };
        if !cfg!(test) {
            window.activate();
        }
        Ok(window)
    }
    fn is_open(&self) -> bool {
        unsafe {
            IsWindow(self.hwnd) != 0
                && GetWindowLongPtrW(self.hwnd, GWLP_USERDATA)
                    == &*self.form as *const Form as isize
        }
    }
    pub(crate) fn handle(&self) -> HWND {
        if self.is_open() {
            self.hwnd
        } else {
            null_mut()
        }
    }
    pub unsafe fn update_language(&self) {
        if self.is_open() {
            ui::set(self.hwnd, t("日誌", "Logs"));
            ui::set(self.form.close, t("關閉", "Close"));
            let header = SendMessageW(self.form.list, LVM_GETHEADER, 0, 0) as HWND;
            for (index, label) in [t("時間", "Time"), t("訊息", "Message")]
                .into_iter()
                .enumerate()
            {
                let mut label = wide(label);
                let column = LVCOLUMNW {
                    mask: LVCF_TEXT,
                    pszText: label.as_mut_ptr(),
                    ..std::mem::zeroed()
                };
                SendMessageW(
                    self.form.list,
                    LVM_SETCOLUMNW,
                    index,
                    &column as *const _ as isize,
                );
            }
            InvalidateRect(header, std::ptr::null(), 1);
            ui::set(self.form.status, &row_caption(self.form.rows.len()));
        }
    }

    pub fn activate(&self) -> bool {
        if !self.is_open() {
            return false;
        }
        if !cfg!(test) {
            unsafe {
                ShowWindow(
                    self.hwnd,
                    if IsIconic(self.hwnd) != 0 {
                        SW_RESTORE
                    } else {
                        SW_SHOWNORMAL
                    },
                );
                SetForegroundWindow(self.hwnd);
            }
        }
        true
    }
    pub unsafe fn filter(&self, message: &MSG) -> bool {
        self.is_open()
            && (message.hwnd == self.hwnd || IsChild(self.hwnd, message.hwnd) != 0)
            && IsDialogMessageW(self.hwnd, message) != 0
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Write, time::Instant};
    fn fixture() -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("vnc-log-list-{}", crate::security::random_key()));
        fs::create_dir_all(dir.join("Logs")).unwrap();
        dir
    }
    fn cleanup(dir: PathBuf) {
        assert!(dir
            .canonicalize()
            .unwrap()
            .starts_with(std::env::temp_dir().canonicalize().unwrap()));
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn reader_lists_rotated_records_newest_first_ignores_partial_lines_and_is_bounded() {
        let dir = fixture();
        assert!(load(&dir).unwrap().is_empty());
        fs::write(dir.join("Logs/service.log.2"), b"[1795400000] oldest\n").unwrap();
        fs::write(dir.join("Logs/service.log.1"), b"[1795400001] previous\n").unwrap();
        let path = dir.join("Logs/service.log");
        let original = b"[1795400002] repeated\n[1795400002] repeated\n[1795400003] partial";
        fs::write(&path, original).unwrap();
        fs::write(dir.join("Logs/other.log"), b"unrelated\n").unwrap();
        let rows = load(&dir).unwrap();
        assert_eq!(
            rows.iter()
                .map(|row| row.message.as_str())
                .collect::<Vec<_>>(),
            ["repeated", "repeated", "previous", "oldest"]
        );
        assert_ne!(rows[0].key, rows[1].key);
        assert_eq!(rows[0].time.len(), 19);
        assert!(rows[0].time.starts_with("2026/"));
        assert_eq!(fs::read(&path).unwrap(), original);
        fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b"\n")
            .unwrap();
        assert_eq!(load(&dir).unwrap()[0].message, "partial");
        let data: String = (0..MAX_ROWS + 5)
            .map(|index| format!("[1795400000] row-{index}\n"))
            .collect();
        fs::write(&path, data).unwrap();
        let rows = load(&dir).unwrap();
        assert_eq!(rows.len(), MAX_ROWS);
        assert_eq!(rows[0].message, "row-2004");
        assert_eq!(rows.last().unwrap().message, "row-5");
        cleanup(dir);
    }
    #[test]
    fn slow_disk_read_does_not_block_ui_polling_or_closing() {
        let dir = fixture();
        let (started, waiting) = mpsc::channel();
        let (release, signal) = mpsc::channel();
        let (finished, done) = mpsc::channel();
        let signal = Mutex::new(signal);
        let reader = Reader::start_with(dir.clone(), move |_| {
            started.send(()).unwrap();
            signal
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5))
                .unwrap();
            finished.send(()).unwrap();
            Ok(Vec::new())
        })
        .unwrap();
        waiting.recv_timeout(Duration::from_secs(2)).unwrap();
        let at = Instant::now();
        assert!(reader.take().is_none());
        drop(reader);
        assert!(at.elapsed() < Duration::from_secs(1));
        release.send(()).unwrap();
        done.recv_timeout(Duration::from_secs(2)).unwrap();
        cleanup(dir);
    }
}
impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            if self.is_open() {
                DestroyWindow(self.hwnd);
            }
        }
    }
}
unsafe fn layout(hwnd: HWND, form: &Form) {
    let mut rect: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut rect);
    let p = |value| style::px(value, form.dpi);
    let footer = rect.bottom - p(44);
    MoveWindow(
        form.list,
        p(8),
        p(8),
        (rect.right - p(16)).max(1),
        (footer - p(16)).max(1),
        1,
    );
    MoveWindow(
        form.status,
        p(12),
        footer + p(7),
        (rect.right - p(120)).max(1),
        p(26),
        1,
    );
    MoveWindow(form.close, rect.right - p(88), footer, p(80), p(34), 1);
    SendMessageW(form.list, LVM_SETCOLUMNWIDTH, 0, p(185) as isize);
    SendMessageW(
        form.list,
        LVM_SETCOLUMNWIDTH,
        1,
        (rect.right - p(215)).max(p(300)) as isize,
    );
}
fn row_caption(count: usize) -> String {
    if count == 0 {
        t("尚無日誌", "No log entries").into()
    } else if crate::language::current() == crate::language::Language::English {
        format!("{count} recent entries (maximum {MAX_ROWS})")
    } else {
        format!("最近 {count} 筆紀錄（最多 {MAX_ROWS} 筆）")
    }
}

unsafe fn display(form: &mut Form, rows: Vec<Row>) {
    let caption = row_caption(rows.len());
    if ui::value(form.status) != caption {
        ui::set(form.status, &caption);
    }
    if form.rows == rows {
        return;
    }
    let top = SendMessageW(form.list, LVM_GETTOPINDEX, 0, 0).max(0) as usize;
    let anchor = if top > 0 {
        form.rows.get(top).map(|row| row.key.clone())
    } else {
        None
    };
    let mut selected = HashSet::new();
    let mut index = -1isize;
    loop {
        index = SendMessageW(
            form.list,
            LVM_GETNEXTITEM,
            index as usize,
            LVNI_SELECTED as isize,
        );
        if index < 0 {
            break;
        }
        if let Some(row) = form.rows.get(index as usize) {
            selected.insert(row.key.clone());
        }
    }
    SendMessageW(form.list, WM_SETREDRAW, 0, 0);
    SendMessageW(form.list, LVM_DELETEALLITEMS, 0, 0);
    form.rows = rows;
    for (index, row) in form.rows.iter().enumerate() {
        for (column, text) in [&row.time, &row.message].into_iter().enumerate() {
            let mut text = wide(text);
            let item = LVITEMW {
                mask: LVIF_TEXT,
                iItem: index as i32,
                iSubItem: column as i32,
                pszText: text.as_mut_ptr(),
                ..std::mem::zeroed()
            };
            SendMessageW(
                form.list,
                if column == 0 {
                    LVM_INSERTITEMW
                } else {
                    LVM_SETITEMTEXTW
                },
                index,
                &item as *const _ as isize,
            );
        }
        if selected.contains(&row.key) {
            let state = LVITEMW {
                stateMask: LVIS_SELECTED,
                state: LVIS_SELECTED,
                ..std::mem::zeroed()
            };
            SendMessageW(
                form.list,
                LVM_SETITEMSTATE,
                index,
                &state as *const _ as isize,
            );
        }
    }
    if let Some(index) = anchor.and_then(|key| form.rows.iter().position(|row| row.key == key)) {
        let mut row: RECT = RECT {
            left: LVIR_BOUNDS as i32,
            ..std::mem::zeroed()
        };
        if SendMessageW(form.list, LVM_GETITEMRECT, 0, &mut row as *mut _ as isize) != 0 {
            SendMessageW(
                form.list,
                LVM_SCROLL,
                0,
                ((row.bottom - row.top) * index as i32) as isize,
            );
        }
    }
    SendMessageW(form.list, WM_SETREDRAW, 1, 0);
    InvalidateRect(form.list, null(), 0);
}
unsafe fn refresh(form: &mut Form) {
    if let Some(result) = form.reader.take() {
        match result {
            Ok(rows) => display(form, rows),
            Err(error) => {
                if ui::value(form.status) != error {
                    ui::set(form.status, &error);
                }
            }
        }
    }
}
unsafe extern "system" fn header_proc(
    hwnd: HWND,
    message: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    reference: usize,
) -> LRESULT {
    if message == WM_NCDESTROY {
        RemoveWindowSubclass(hwnd, Some(header_proc), id);
        return DefSubclassProc(hwnd, message, w, l);
    }
    if matches!(
        message,
        WM_PAINT | WM_PRINT | WM_PRINTCLIENT | WM_ERASEBKGND
    ) {
        let form = &*(reference as *const Form);
        let mut paint: PAINTSTRUCT = std::mem::zeroed();
        let dc = if message == WM_PAINT {
            BeginPaint(hwnd, &mut paint)
        } else {
            w as HDC
        };
        if !dc.is_null() {
            let saved = SaveDC(dc);
            let mut bounds: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut bounds);
            style::fill(dc, &bounds, style::SIDEBAR);
            if message != WM_ERASEBKGND {
                SetBkMode(dc, TRANSPARENT as i32);
                SetTextColor(dc, style::TEXT);
                SelectObject(dc, form.font);
                for (index, title) in [t("時間", "Time"), t("訊息", "Message")]
                    .into_iter()
                    .enumerate()
                {
                    let mut rect: RECT = std::mem::zeroed();
                    if SendMessageW(hwnd, HDM_GETITEMRECT, index, &mut rect as *mut _ as isize) != 0
                    {
                        style::fill(
                            dc,
                            &RECT {
                                left: rect.right - 1,
                                ..rect
                            },
                            style::BORDER,
                        );
                        rect.left += style::px(10, form.dpi);
                        DrawTextW(
                            dc,
                            wide(title).as_ptr(),
                            -1,
                            &mut rect,
                            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                        );
                    }
                }
            }
            RestoreDC(dc, saved);
        }
        if message == WM_PAINT {
            EndPaint(hwnd, &paint);
        }
        return if message == WM_ERASEBKGND { 1 } else { 0 };
    }
    DefSubclassProc(hwnd, message, w, l)
}
unsafe extern "system" fn proc(hwnd: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if message == WM_NCCREATE {
        SetWindowLongPtrW(
            hwnd,
            GWLP_USERDATA,
            (*(l as *const CREATESTRUCTW)).lpCreateParams as isize,
        );
    }
    let pointer = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Form;
    if pointer.is_null() {
        return DefWindowProcW(hwnd, message, w, l);
    }
    let form = &mut *pointer;
    match message {
        WM_CREATE => {
            form.font = ui::font_named(style::px(17, form.dpi), false, "Microsoft JhengHei UI");
            style::dialog(hwnd, form.font);
            form.list = ui::control(
                hwnd,
                "SysListView32",
                "",
                WS_TABSTOP | LVS_REPORT | LVS_SHOWSELALWAYS,
                0,
                0,
                1,
                1,
                LIST,
                form.font,
            );
            SendMessageW(form.list, CCM_SETUNICODEFORMAT, 1, 0);
            SendMessageW(
                form.list,
                LVM_SETEXTENDEDLISTVIEWSTYLE,
                0,
                (LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER | LVS_EX_LABELTIP) as isize,
            );
            SendMessageW(form.list, LVM_SETBKCOLOR, 0, style::SURFACE as isize);
            SendMessageW(form.list, LVM_SETTEXTBKCOLOR, 0, style::SURFACE as isize);
            SendMessageW(form.list, LVM_SETTEXTCOLOR, 0, style::TEXT as isize);
            for (index, text) in [t("時間", "Time"), t("訊息", "Message")]
                .into_iter()
                .enumerate()
            {
                let mut text = wide(text);
                let column = LVCOLUMNW {
                    mask: LVCF_TEXT | LVCF_WIDTH,
                    pszText: text.as_mut_ptr(),
                    cx: 150,
                    ..std::mem::zeroed()
                };
                SendMessageW(
                    form.list,
                    LVM_INSERTCOLUMNW,
                    index,
                    &column as *const _ as isize,
                );
            }
            form.status = ui::control(
                hwnd,
                "STATIC",
                t("載入中…", "Loading…"),
                0,
                0,
                0,
                1,
                1,
                0,
                form.font,
            );
            form.close = ui::button(hwnd, t("關閉", "Close"), 0, 0, 80, CLOSE, form.font);
            style::children(hwnd);
            let header = SendMessageW(form.list, LVM_GETHEADER, 0, 0) as HWND;
            SetWindowSubclass(header, Some(header_proc), 1, form as *const Form as usize);
            layout(hwnd, form);
            refresh(form);
            SetTimer(hwnd, 1, 250, None);
            0
        }
        WM_SIZE => {
            layout(hwnd, form);
            0
        }
        WM_GETMINMAXINFO => {
            let info = &mut *(l as *mut MINMAXINFO);
            info.ptMinTrackSize = POINT {
                x: style::px(560, form.dpi),
                y: style::px(300, form.dpi),
            };
            0
        }
        WM_TIMER => {
            refresh(form);
            0
        }
        WM_COMMAND if w & 0xffff == CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            KillTimer(hwnd, 1);
            let _ = form.reader.stop.send(());
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            0
        }
        _ => DefWindowProcW(hwnd, message, w, l),
    }
}
