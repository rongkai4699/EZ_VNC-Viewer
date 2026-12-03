use crate::{
    app::*,
    book::{self, Entry},
    security,
};
use std::{
    cell::{Cell, RefCell},
    fs,
    io::Read,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, SystemTime},
};
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::*, UI::WindowsAndMessaging::*};
pub const WIDTH: i32 = 240;
pub const HEIGHT: i32 = 135;
pub fn key(entry: &Entry) -> String {
    security::fingerprint(
        &serde_json::to_vec(&(
            &entry.id,
            &entry.host,
            entry.port,
            &entry.proxy_host,
            entry.proxy_port,
        ))
        .unwrap(),
    )
}
pub fn path(dir: &Path, entry: &Entry) -> PathBuf {
    dir.join("Data/Thumbnails")
        .join(format!("{}.bmp", key(entry)))
}
pub fn modified(dir: &Path, entry: &Entry) -> Option<SystemTime> {
    fs::metadata(path(dir, entry)).ok()?.modified().ok()
}
pub fn remove(dir: &Path, entry: &Entry) {
    let _ = fs::remove_file(path(dir, entry));
}
pub fn copy_cached(dir: &Path, source: &Entry, destination: &Entry) {
    let source = path(dir, source);
    let destination = path(dir, destination);
    if source.is_file() {
        if let Some(parent) = destination.parent() {
            if fs::create_dir_all(parent).is_ok() {
                let _ = fs::copy(source, destination);
            }
        }
    }
}

pub struct Capture {
    folder: PathBuf,
    pub options: PathBuf,
    last: RefCell<Option<Vec<u8>>>,
    pending: Cell<bool>,
}
impl Capture {
    pub fn enable_success_report(&self) -> Result<PathBuf, String> {
        let report = self.folder.join("session-success.dat");
        security::write_private(&report, &[])?;
        self.append_option("SuiteSessionFile", &report.display().to_string())?;
        Ok(report)
    }
    pub fn set_credential_host(&self, host: &str) -> Result<(), String> {
        self.append_option("SuiteCredentialHost", host)
    }
    fn append_option(&self, name: &str, value: &str) -> Result<(), String> {
        let mut bytes = fs::read(&self.options).map_err(|e| e.to_string())?;
        for unit in format!("{name}={value}\r\n").encode_utf16() {
            bytes.extend(unit.to_le_bytes());
        }
        security::write_private(&self.options, &bytes)
    }
    pub fn create(low_bandwidth: bool) -> Result<Self, String> {
        let folder =
            std::env::temp_dir().join(format!("VncPreview-{}", &security::random_key()[..24]));
        fs::create_dir(&folder).map_err(|e| e.to_string())?;
        let options = folder.join("preview.vnc");
        let mut content = format!(
            "[options]\r\nfolder={}\r\nprefix=frame\r\nimageFormat=.bmp\r\nAutoScaling=1\r\nAutoScalingEven=0\r\nAutoScalingLimit=0\r\nSavePos=0\r\nSaveSize=0\r\nfullscreen=0\r\nshowExtend=0\r\nallowMonitorSpanning=0\r\ndirectx=1\r\nShowToolbar=1\r\nSuitePreview=1\r\nSuiteStableRendering=1\r\nSuiteCaptureKeyboard=1\r\nnohotkeys=1\r\nSuiteTrustAllCertificates=1\r\n",
            folder.display()
        );
        if low_bandwidth {
            // Native UltraVNC options: prefer standard ZRLE and 256 colors.
            content.push_str("autoDetect=0\r\npreferred_encoding=16\r\n8bit=1\r\nEnableCache=0\r\nQuickOption=0\r\n");
        }
        let mut encoded = vec![0xff, 0xfe];
        for unit in content.encode_utf16() {
            encoded.extend(unit.to_le_bytes());
        }
        if let Err(error) = security::write_private(&options, &encoded) {
            let _ = fs::remove_file(&options);
            let _ = fs::remove_dir(&folder);
            return Err(error);
        }
        Ok(Self {
            folder,
            options,
            last: RefCell::new(None),
            pending: Cell::new(false),
        })
    }
    fn collect(&self, spec: &AppSpec, entry: &Entry) -> Result<bool, String> {
        let mut sources = fs::read_dir(&self.folder)
            .map_err(|e| e.to_string())?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| n.starts_with("frame_") && n.ends_with(".bmp"))
                    .unwrap_or(false)
            })
            .collect::<Vec<_>>();
        sources.sort();
        if sources.len() > 1 {
            for old in sources.drain(..sources.len() - 1) {
                let _ = fs::remove_file(old);
            }
        }
        for source in sources {
            let result = (|| {
                let bytes = resize_file(&source)?;
                if self.last.borrow().as_ref() != Some(&bytes) {
                    *self.last.borrow_mut() = Some(bytes);
                    self.pending.set(true);
                }
                Ok::<(), String>(())
            })();
            // The native writer may still be finishing after a timeout. Leave
            // incomplete files to retry, rather than replacing a good preview.
            match result {
                Ok(()) => {
                    let _ = fs::remove_file(source);
                }
                Err(_) => {}
            }
        }
        if self.pending.get() {
            if let Some(bytes) = self.last.borrow().as_ref() {
                if let Some(saved) = save(spec, entry, bytes)? {
                    self.pending.set(false);
                    return Ok(saved);
                }
            }
        }
        Ok(false)
    }
    pub fn run(self, spec: AppSpec, entry: Entry, pid: u32, stop: Arc<AtomicBool>) {
        let mut logged = false;
        let mut minimized_refresh = std::time::Instant::now();
        while !stop.load(Ordering::Relaxed) {
            // The native decoder already exports complete frames every five
            // seconds. Do not synchronously ask its UI to export a second copy.
            if minimized_refresh.elapsed() >= Duration::from_secs(30) {
                minimized_refresh = std::time::Instant::now();
                if let Some(hwnd) = native_window(pid) {
                    if unsafe { IsIconic(hwnd) } != 0 {
                        unsafe {
                            PostMessageW(hwnd, WM_SYSCOMMAND, 114, 0);
                        }
                    }
                }
            }
            if self.collect(&spec, &entry).unwrap_or(false) && !logged {
                spec.log("Remote desktop thumbnail saved");
                logged = true;
            }
            for _ in 0..5 {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        let _ = self.collect(&spec, &entry);
    }
}
fn save(spec: &AppSpec, entry: &Entry, bytes: &[u8]) -> Result<Option<bool>, String> {
    // Serialize with profile deletion/endpoint edits so a closing session
    // cannot recreate a deleted card's cached picture.
    book::inspect_available(&spec.dir, |book| {
        if !book.entries.iter().any(|e| key(e) == key(entry)) {
            return Ok(false);
        }
        let target = path(&spec.dir, entry);
        if fs::read(&target).is_ok_and(|existing| existing == bytes) {
            return Ok(false);
        }
        fs::create_dir_all(target.parent().unwrap()).map_err(|e| e.to_string())?;
        let temp = target.with_extension(format!("{}.tmp", &security::random_key()[..12]));
        let write = fs::write(&temp, bytes).and_then(|_| fs::rename(&temp, &target));
        if let Err(error) = write {
            let _ = fs::remove_file(temp);
            return Err(error.to_string());
        }
        Ok(true)
    })
}
impl Drop for Capture {
    fn drop(&mut self) {
        if let Ok(files) = fs::read_dir(&self.folder) {
            for file in files.flatten() {
                let p = file.path();
                if p.is_file() {
                    let _ = fs::remove_file(p);
                }
            }
        }
        let _ = fs::remove_dir(&self.folder);
    }
}
struct Find {
    pid: u32,
    result: HWND,
}
unsafe extern "system" fn find(hwnd: HWND, param: LPARAM) -> BOOL {
    let state = &mut *(param as *mut Find);
    let mut pid = 0;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if pid == state.pid && IsWindowVisible(hwnd) != 0 {
        {
            let child = FindWindowExW(hwnd, null_mut(), wide("VNCviewerwindow").as_ptr(), null());
            if !child.is_null() && IsWindowVisible(child) != 0 {
                state.result = hwnd;
                return 0;
            }
        }
    }
    1
}
fn native_window(pid: u32) -> Option<HWND> {
    unsafe {
        let mut state = Find {
            pid,
            result: null_mut(),
        };
        EnumWindows(Some(find), &mut state as *mut _ as isize);
        (!state.result.is_null()).then_some(state.result)
    }
}
fn dib() -> Result<(HBITMAP, *mut u8), String> {
    unsafe {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: 40,
                biWidth: WIDTH,
                biHeight: -HEIGHT,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..std::mem::zeroed()
            },
            ..std::mem::zeroed()
        };
        let mut bits = null_mut();
        let bitmap = CreateDIBSection(null_mut(), &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if bitmap.is_null() {
            return Err(win_error("Create thumbnail bitmap"));
        }
        Ok((bitmap, bits as *mut u8))
    }
}
pub fn placeholder() -> Result<HBITMAP, String> {
    unsafe {
        let (bitmap, bits) = dib()?;
        let bytes = std::slice::from_raw_parts_mut(bits, (WIDTH * HEIGHT * 4) as usize);
        for pixel in bytes.chunks_exact_mut(4) {
            pixel.copy_from_slice(&[49, 39, 31, 255]);
        }
        for y in 42..93 {
            for x in 84..156 {
                if y < 46 || y > 86 || x < 88 || x > 151 || (y > 87 && x > 115 && x < 125) {
                    let offset = ((y * WIDTH + x) * 4) as usize;
                    bytes[offset..offset + 4].copy_from_slice(&[160, 137, 111, 255]);
                }
            }
        }
        let result = gallery_bitmap(bytes, true);
        DeleteObject(bitmap);
        result
    }
}
fn resize_file(source: &Path) -> Result<Vec<u8>, String> {
    let mut file = fs::File::open(source).map_err(|e| e.to_string())?;
    let mut header = [0; 54];
    file.read_exact(&mut header).map_err(|e| e.to_string())?;
    let size = u32::from_le_bytes(header[2..6].try_into().unwrap()) as u64;
    let width = i32::from_le_bytes(header[18..22].try_into().unwrap());
    let height = i32::from_le_bytes(header[22..26].try_into().unwrap());
    if &header[..2] != b"BM"
        || size < 54
        || file.metadata().map_err(|e| e.to_string())?.len() < size
        || size > 256 * 1024 * 1024
        || width <= 0
        || height == 0
        || width > 32768
        || height.unsigned_abs() > 32768
    {
        return Err("Incomplete or oversized native snapshot".into());
    }
    unsafe {
        let input = LoadImageW(
            null_mut(),
            wide(source).as_ptr(),
            IMAGE_BITMAP,
            0,
            0,
            LR_LOADFROMFILE | LR_CREATEDIBSECTION,
        ) as HBITMAP;
        if input.is_null() {
            return Err(win_error("Read remote snapshot"));
        }
        let (bitmap, bits) = match dib() {
            Ok(value) => value,
            Err(e) => {
                DeleteObject(input);
                return Err(e);
            }
        };
        let src = CreateCompatibleDC(null_mut());
        let dst = CreateCompatibleDC(null_mut());
        if src.is_null() || dst.is_null() {
            DeleteObject(input);
            DeleteObject(bitmap);
            if !src.is_null() {
                DeleteDC(src);
            }
            if !dst.is_null() {
                DeleteDC(dst);
            }
            return Err(win_error("Resize remote snapshot"));
        }
        let old_src = SelectObject(src, input);
        let old_dst = SelectObject(dst, bitmap);
        {
            let data = std::slice::from_raw_parts_mut(bits, (WIDTH * HEIGHT * 4) as usize);
            for pixel in data.chunks_exact_mut(4) {
                pixel.copy_from_slice(&[36, 31, 28, 255]);
            }
        }
        SetStretchBltMode(dst, HALFTONE as i32);
        SetBrushOrgEx(dst, 0, 0, null_mut());
        let scale = (WIDTH as f64 / width as f64).min(HEIGHT as f64 / height.unsigned_abs() as f64);
        let w = (width as f64 * scale).round().max(1.0) as i32;
        let h = (height.unsigned_abs() as f64 * scale).round().max(1.0) as i32;
        let ok = StretchBlt(
            dst,
            (WIDTH - w) / 2,
            (HEIGHT - h) / 2,
            w,
            h,
            src,
            0,
            0,
            width,
            height.unsigned_abs() as i32,
            SRCCOPY,
        );
        GdiFlush();
        let data = std::slice::from_raw_parts_mut(bits, (WIDTH * HEIGHT * 4) as usize);
        for pixel in data.chunks_exact_mut(4) {
            pixel[3] = 255;
        }
        let result = if ok != 0 {
            Ok(encode(data))
        } else {
            Err(win_error("Scale remote snapshot"))
        };
        SelectObject(src, old_src);
        SelectObject(dst, old_dst);
        DeleteDC(src);
        DeleteDC(dst);
        DeleteObject(input);
        DeleteObject(bitmap);
        result
    }
}
fn encode(data: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(54 + data.len());
    bytes.extend(b"BM");
    bytes.extend((54u32 + data.len() as u32).to_le_bytes());
    bytes.extend([0; 4]);
    bytes.extend(54u32.to_le_bytes());
    bytes.extend(40u32.to_le_bytes());
    bytes.extend(WIDTH.to_le_bytes());
    bytes.extend((-HEIGHT).to_le_bytes());
    bytes.extend(1u16.to_le_bytes());
    bytes.extend(32u16.to_le_bytes());
    bytes.extend(0u32.to_le_bytes());
    bytes.extend((data.len() as u32).to_le_bytes());
    bytes.extend([0; 16]);
    bytes.extend(data);
    bytes
}
pub fn load(dir: &Path, entry: &Entry) -> Result<HBITMAP, String> {
    let size = 54 + (WIDTH * HEIGHT * 4) as usize;
    let mut bytes = Vec::with_capacity(size);
    let read = fs::File::open(path(dir, entry))
        .and_then(|file| file.take((size + 1) as u64).read_to_end(&mut bytes));
    // These are our own fixed-size, uncompressed BGRA cache files. Decode row
    // order explicitly: LoadImageW reverses top-down BMPs on this Windows path.
    if read.is_err() {
        return placeholder();
    }
    from_bytes(&bytes)
}
pub fn from_bytes(bytes: &[u8]) -> Result<HBITMAP, String> {
    let size = 54 + (WIDTH * HEIGHT * 4) as usize;
    if bytes.len() != size
        || &bytes[..2] != b"BM"
        || u32::from_le_bytes(bytes[10..14].try_into().unwrap()) != 54
        || u32::from_le_bytes(bytes[14..18].try_into().unwrap()) != 40
        || i32::from_le_bytes(bytes[18..22].try_into().unwrap()) != WIDTH
        || ![HEIGHT, -HEIGHT].contains(&i32::from_le_bytes(bytes[22..26].try_into().unwrap()))
        || u16::from_le_bytes(bytes[26..28].try_into().unwrap()) != 1
        || u16::from_le_bytes(bytes[28..30].try_into().unwrap()) != 32
        || u32::from_le_bytes(bytes[30..34].try_into().unwrap()) != BI_RGB
    {
        return placeholder();
    }
    unsafe {
        gallery_bitmap(
            &bytes[54..],
            i32::from_le_bytes(bytes[22..26].try_into().unwrap()) < 0,
        )
    }
}
// Normalize cache rows to a bottom-up DIB for the gallery, keeping the BMP
// untouched so existing disconnected previews immediately display correctly.
unsafe fn gallery_bitmap(pixels: &[u8], top_down: bool) -> Result<HBITMAP, String> {
    let mut info: BITMAPINFO = std::mem::zeroed();
    info.bmiHeader = BITMAPINFOHEADER {
        biSize: 40,
        biWidth: WIDTH,
        biHeight: HEIGHT,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB,
        ..std::mem::zeroed()
    };
    let mut bits = null_mut();
    let output = CreateDIBSection(null_mut(), &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    if output.is_null() {
        return Err(win_error("Create gallery bitmap"));
    }
    let stride = WIDTH as usize * 4;
    let dest = std::slice::from_raw_parts_mut(bits as *mut u8, stride * HEIGHT as usize);
    for (y, row) in dest.chunks_exact_mut(stride).enumerate() {
        let source_y = if top_down { HEIGHT as usize - 1 - y } else { y };
        row.copy_from_slice(&pixels[source_y * stride..(source_y + 1) * stride]);
        for pixel in row.chunks_exact_mut(4) {
            pixel[3] = 255;
        }
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gallery_preserves_all_four_corners_on_add_and_replace() {
        use windows_sys::Win32::UI::Controls::*;
        let dir = std::env::temp_dir().join(format!("vnc-orientation-{}", security::random_key()));
        let entry = Entry {
            id: "orientation".into(),
            ..Entry::default()
        };
        let mut pixels = vec![0u8; (WIDTH * HEIGHT * 4) as usize];
        let colors = [
            [0, 0, 255, 255],
            [0, 255, 0, 255],
            [255, 0, 0, 255],
            [0, 255, 255, 255],
        ];
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                let q = (if y >= HEIGHT / 2 { 2 } else { 0 }) + if x >= WIDTH / 2 { 1 } else { 0 };
                let i = ((y * WIDTH + x) * 4) as usize;
                pixels[i..i + 4].copy_from_slice(&colors[q]);
            }
        }
        fs::create_dir_all(path(&dir, &entry).parent().unwrap()).unwrap();
        let mut actual = Vec::new();
        for top_down in [true, false] {
            let mut cached = encode(&pixels);
            if !top_down {
                cached[22..26].copy_from_slice(&HEIGHT.to_le_bytes());
                let stride = WIDTH as usize * 4;
                for (y, row) in pixels.chunks_exact(stride).rev().enumerate() {
                    cached[54 + y * stride..54 + (y + 1) * stride].copy_from_slice(row);
                }
            }
            fs::write(path(&dir, &entry), &cached).unwrap();
            unsafe {
                InitCommonControlsEx(&INITCOMMONCONTROLSEX {
                    dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
                    dwICC: ICC_LISTVIEW_CLASSES,
                });
                let input = load(&dir, &entry).unwrap();
                let list = ImageList_Create(WIDTH, HEIGHT, ILC_COLOR32, 1, 1);
                assert_ne!(list, 0);
                assert_eq!(ImageList_Add(list, input, null_mut()), 0);
                for replace in [false, true] {
                    if replace {
                        assert_ne!(ImageList_Replace(list, 0, input, null_mut()), 0);
                    }
                    let (bitmap, bits) = dib().unwrap();
                    let dc = CreateCompatibleDC(null_mut());
                    let old = SelectObject(dc, bitmap);
                    assert_ne!(ImageList_Draw(list, 0, dc, 0, 0, ILD_NORMAL), 0);
                    GdiFlush();
                    let data = std::slice::from_raw_parts(bits, (WIDTH * HEIGHT * 4) as usize);
                    for (x, y) in [
                        (10, 10),
                        (WIDTH - 10, 10),
                        (10, HEIGHT - 10),
                        (WIDTH - 10, HEIGHT - 10),
                    ] {
                        let i = ((y * WIDTH + x) * 4) as usize;
                        actual.push(data[i..i + 3].to_vec());
                    }
                    SelectObject(dc, old);
                    DeleteDC(dc);
                    DeleteObject(bitmap);
                }
                ImageList_Destroy(list);
                DeleteObject(input);
            }
            assert_eq!(
                fs::read(path(&dir, &entry)).unwrap(),
                cached,
                "Displaying a cached preview must not modify it"
            );
        }
        assert!(dir
            .canonicalize()
            .unwrap()
            .starts_with(std::env::temp_dir().canonicalize().unwrap()));
        fs::remove_dir_all(dir).unwrap();
        let expected = colors
            .iter()
            .cycle()
            .take(16)
            .map(|c| c[..3].to_vec())
            .collect::<Vec<_>>();
        assert_eq!(
            actual, expected,
            "Gallery must preserve top-left, top-right, bottom-left and bottom-right"
        );
    }
    #[test]
    fn cache_overwrites_one_picture_retains_on_disconnect_and_respects_deletion() {
        let dir =
            std::env::temp_dir().join(format!("vnc-preview-storage-{}", security::random_key()));
        let entry = Entry {
            id: "one".into(),
            name: "PC".into(),
            host: "localhost".into(),
            port: 5900,
            ..Entry::default()
        };
        book::save(&dir, entry.clone()).unwrap();
        let spec = AppSpec {
            dir: dir.clone(),
            exe: dir.join("VncViewer.exe"),
            role: "V".into(),
            name: "test".into(),
            title: "test".into(),
            custom_name: false,
            config: serde_json::json!({"Role":"V"}),
        };
        let capture = Capture::create(false).unwrap();
        for color in [5, 91] {
            let image = encode(&vec![color; (WIDTH * HEIGHT * 4) as usize]);
            fs::write(capture.folder.join("frame_0001.bmp"), image).unwrap();
            assert!(capture.collect(&spec, &entry).unwrap());
        }
        let retained = fs::read(path(&dir, &entry)).unwrap();
        assert!(!capture.collect(&spec, &entry).unwrap());
        assert_eq!(fs::read(path(&dir, &entry)).unwrap(), retained);
        drop(capture);
        assert_eq!(fs::read(path(&dir, &entry)).unwrap(), retained);
        assert_eq!(
            fs::read_dir(dir.join("Data/Thumbnails")).unwrap().count(),
            1
        );
        book::delete(&dir, &entry.id).unwrap();
        remove(&dir, &entry);
        let capture = Capture::create(false).unwrap();
        fs::write(
            capture.folder.join("frame_0002.bmp"),
            encode(&vec![7; (WIDTH * HEIGHT * 4) as usize]),
        )
        .unwrap();
        assert!(!capture.collect(&spec, &entry).unwrap());
        assert!(!path(&dir, &entry).exists());
        drop(capture);
        assert!(dir
            .canonicalize()
            .unwrap()
            .starts_with(std::env::temp_dir().canonicalize().unwrap()));
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn cache_key_follows_endpoint_but_not_display_name() {
        let mut entry = Entry {
            id: "../unsafe".into(),
            name: "First".into(),
            host: "192.168.1.2".into(),
            port: 5900,
            ..Entry::default()
        };
        let original = key(&entry);
        assert_eq!(original.len(), 64);
        assert!(original.bytes().all(|b| b.is_ascii_hexdigit()));
        entry.name = "Renamed".into();
        assert_eq!(key(&entry), original);
        entry.host = "192.168.1.3".into();
        assert_ne!(key(&entry), original);
    }
    #[test]
    fn eight_preview_writers_preserve_book_bytes_and_timestamp_and_skip_static_frames() {
        let dir =
            std::env::temp_dir().join(format!("vnc-preview-parallel-{}", security::random_key()));
        let mut entries = Vec::new();
        for i in 0..8 {
            let entry = Entry {
                id: format!("session-{i}"),
                name: format!("PC {i}"),
                host: format!("192.0.2.{}", i + 1),
                port: 5900,
                password: "????".into(),
                ..Entry::default()
            };
            book::save(&dir, entry.clone()).unwrap();
            entries.push(entry);
        }
        let book_path = dir.join("Data/connections.json");
        let original = fs::read(&book_path).unwrap();
        let timestamp = fs::metadata(&book_path).unwrap().modified().unwrap();
        let mut workers = Vec::new();
        for entry in entries {
            let spec = AppSpec {
                dir: dir.clone(),
                exe: dir.join("VncViewer.exe"),
                role: "V".into(),
                name: "test".into(),
                title: "test".into(),
                custom_name: false,
                config: serde_json::json!({"Role":"V"}),
            };
            workers.push(std::thread::spawn(move || {
                let capture = Capture::create(false).unwrap();
                let frame = encode(&vec![17; (WIDTH * HEIGHT * 4) as usize]);
                fs::write(capture.folder.join("frame_0001.bmp"), &frame).unwrap();
                assert!(capture.collect(&spec, &entry).unwrap());
                let modified = fs::metadata(path(&spec.dir, &entry))
                    .unwrap()
                    .modified()
                    .unwrap();
                for i in 2..10 {
                    fs::write(capture.folder.join(format!("frame_{i:04}.bmp")), &frame).unwrap();
                    assert!(!capture.collect(&spec, &entry).unwrap());
                }
                assert_eq!(
                    fs::metadata(path(&spec.dir, &entry))
                        .unwrap()
                        .modified()
                        .unwrap(),
                    modified
                );
            }));
        }
        for worker in workers {
            worker.join().unwrap();
        }
        assert_eq!(fs::read(&book_path).unwrap(), original);
        assert_eq!(
            fs::metadata(&book_path).unwrap().modified().unwrap(),
            timestamp
        );
        assert_eq!(
            fs::read_dir(dir.join("Data/Thumbnails")).unwrap().count(),
            8
        );
        assert_eq!(dir.parent(), Some(std::env::temp_dir().as_path()));
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn preview_defers_during_edit_then_saves_without_overwriting_the_edit() {
        let dir = std::env::temp_dir().join(format!("vnc-preview-edit-{}", security::random_key()));
        let entry = Entry {
            id: "session".into(),
            name: "before".into(),
            host: "localhost".into(),
            port: 5900,
            ..Entry::default()
        };
        book::save(&dir, entry.clone()).unwrap();
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let copy = dir.clone();
        let edit = std::thread::spawn(move || {
            book::update(&copy, |book| {
                entered_tx.send(()).unwrap();
                release_rx.recv().unwrap();
                book.entries[0].name = "after".into();
                Ok(())
            })
            .unwrap()
        });
        entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let spec = AppSpec {
            dir: dir.clone(),
            exe: dir.join("VncViewer.exe"),
            role: "V".into(),
            name: "test".into(),
            title: "test".into(),
            custom_name: false,
            config: serde_json::json!({"Role":"V"}),
        };
        let capture = Capture::create(false).unwrap();
        fs::write(
            capture.folder.join("frame_0001.bmp"),
            encode(&vec![23; (WIDTH * HEIGHT * 4) as usize]),
        )
        .unwrap();
        let started = std::time::Instant::now();
        assert!(!capture.collect(&spec, &entry).unwrap());
        assert!(started.elapsed() < Duration::from_millis(300));
        release_tx.send(()).unwrap();
        edit.join().unwrap();
        assert!(capture.collect(&spec, &entry).unwrap());
        assert_eq!(book::read(&dir).unwrap().entries[0].name, "after");
        drop(capture);
        assert_eq!(dir.parent(), Some(std::env::temp_dir().as_path()));
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn resize_preserves_aspect_ratio_and_writes_opaque_thumbnail() {
        let temp =
            std::env::temp_dir().join(format!("vnc-thumbnail-test-{}.bmp", security::random_key()));
        let mut source = vec![0u8; 480 * 100 * 4];
        for pixel in source.chunks_exact_mut(4) {
            pixel.copy_from_slice(&[0, 0, 255, 255]);
        }
        let mut bmp = encode(&source);
        bmp[18..22].copy_from_slice(&480i32.to_le_bytes());
        bmp[22..26].copy_from_slice(&(-100i32).to_le_bytes());
        fs::write(&temp, bmp).unwrap();
        let image = resize_file(&temp).unwrap();
        fs::remove_file(temp).unwrap();
        assert_eq!(i32::from_le_bytes(image[18..22].try_into().unwrap()), WIDTH);
        assert_eq!(
            i32::from_le_bytes(image[22..26].try_into().unwrap()),
            -HEIGHT
        );
        assert_eq!(&image[54..58], &[36, 31, 28, 255]);
        let center = 54 + ((HEIGHT / 2 * WIDTH + WIDTH / 2) * 4) as usize;
        assert_eq!(&image[center..center + 4], &[0, 0, 255, 255]);
        assert_eq!(image.len(), 54 + (WIDTH * HEIGHT * 4) as usize);
    }
}
