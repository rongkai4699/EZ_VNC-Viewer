//! Per-user, per-logon-session ownership. Windows releases an abandoned mutex
//! after a crash; neither persistent profiles nor PID files are used as locks.
use crate::{app::*, book::Entry, security};
use std::{
    marker::PhantomData,
    net::IpAddr,
    ptr::{null, null_mut},
    rc::Rc,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, OnceLock,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*, Security::*, System::Threading::*, UI::WindowsAndMessaging::*,
};

fn canonical_host(host: &str) -> String {
    let host = host.trim().trim_end_matches('.');
    host.parse::<IpAddr>()
        .map(|ip| ip.to_string())
        .unwrap_or_else(|_| host.to_ascii_lowercase())
}

pub(crate) fn endpoint(entry: &Entry) -> String {
    let proxy = canonical_host(&entry.proxy_host);
    security::fingerprint(
        &serde_json::to_vec(&(
            canonical_host(&entry.host),
            entry.port,
            &proxy,
            if proxy.is_empty() {
                0
            } else {
                entry.proxy_port
            },
        ))
        .unwrap(),
    )
}

pub(crate) fn user_scope() -> Result<String, String> {
    static SCOPE: OnceLock<Result<String, String>> = OnceLock::new();
    SCOPE
        .get_or_init(|| unsafe {
            let mut token = null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return Err(win_error("Open instance identity"));
            }
            let result = (|| {
                let mut size = 0;
                GetTokenInformation(token, TokenUser, null_mut(), 0, &mut size);
                if size == 0 {
                    return Err(win_error("Read instance identity size"));
                }
                // TOKEN_USER contains pointers, so its buffer must be aligned.
                let mut buffer =
                    vec![0usize; (size as usize).div_ceil(std::mem::size_of::<usize>())];
                if GetTokenInformation(token, TokenUser, buffer.as_mut_ptr() as _, size, &mut size)
                    == 0
                {
                    return Err(win_error("Read instance identity"));
                }
                let user = &*(buffer.as_ptr() as *const TOKEN_USER);
                let sid = std::slice::from_raw_parts(
                    user.User.Sid as *const u8,
                    GetLengthSid(user.User.Sid) as usize,
                );
                Ok(security::fingerprint(sid))
            })();
            CloseHandle(token);
            result
        })
        .clone()
}

pub fn manager() -> Result<Option<Owner>, String> {
    acquire(if is_ad_viewer() {
        "ADManager"
    } else {
        "Manager"
    })
}
pub fn session(entry: &Entry) -> Result<Option<Owner>, String> {
    acquire(&format!("Session.{}", endpoint(entry)))
}
pub fn ad_session(entry: &Entry, id: &str) -> Result<Option<Owner>, String> {
    acquire(&format!(
        "ADSession.{}.{}",
        security::fingerprint(id.trim().to_ascii_lowercase().as_bytes()),
        endpoint(entry)
    ))
}
fn acquire(role: &str) -> Result<Option<Owner>, String> {
    acquire_mode(role, true)
}
pub fn server(name: &str, show: bool) -> Result<Option<Owner>, String> {
    acquire_mode(
        &format!(
            "Server.{}",
            security::fingerprint(name.to_ascii_lowercase().as_bytes())
        ),
        show,
    )
}
fn acquire_mode(role: &str, show: bool) -> Result<Option<Owner>, String> {
    #[cfg(test)]
    let role = &match std::env::var("VNC_INSTANCE_FIXTURE_SCOPE") {
        Ok(scope) => format!("Fixture.{scope}.{role}"),
        Err(_) => role.to_owned(),
    };
    // Local isolates Windows terminal/logon sessions. The SID also separates
    // different accounts, while portable copies of the same app share a lock.
    acquire_named_mode(
        &format!("Local\\VncDesktopSuite.{}.{}", user_scope()?, role),
        show,
    )
}

pub struct Owner {
    mutex: HANDLE,
    event: HANDLE,
    property: Vec<u16>,
    stop: Arc<AtomicBool>,
    watcher: Option<JoinHandle<()>>,
    // Mutex ownership is thread-affine, including ReleaseMutex in Drop.
    _same_thread: PhantomData<Rc<()>>,
}

fn acquire_named(name: &str) -> Result<Option<Owner>, String> {
    acquire_named_mode(name, true)
}
fn acquire_named_mode(name: &str, show: bool) -> Result<Option<Owner>, String> {
    unsafe {
        let property = wide(format!("{name}.Window"));
        let mutex = CreateMutexW(null(), 0, wide(name).as_ptr());
        if mutex.is_null() {
            return Err(win_error("Create instance mutex"));
        }
        let event = CreateEventW(null(), 0, 0, wide(format!("{name}.Activate")).as_ptr());
        if event.is_null() {
            CloseHandle(mutex);
            return Err(win_error("Create activation event"));
        }
        let deadline = Instant::now() + Duration::from_millis(1500);
        let result = loop {
            match WaitForSingleObject(mutex, 0) {
                WAIT_OBJECT_0 | WAIT_ABANDONED => {
                    return Ok(Some(Owner {
                        mutex,
                        event,
                        property,
                        stop: Arc::new(AtomicBool::new(false)),
                        watcher: None,
                        _same_thread: PhantomData,
                    }));
                }
                WAIT_TIMEOUT if !show => break Ok(None),
                WAIT_TIMEOUT => {}
                _ => break Err(win_error("Check instance mutex")),
            }
            SetEvent(event);
            if let Some(hwnd) = find_property(&property) {
                let mut pid = 0;
                GetWindowThreadProcessId(hwnd, &mut pid);
                // A newly user-launched process can grant activation permission
                // to the existing owner (or its native Viewer child).
                AllowSetForegroundWindow(pid);
                activate(hwnd);
                break Ok(None);
            }
            if Instant::now() >= deadline {
                break Ok(None);
            }
            thread::sleep(Duration::from_millis(25));
        };
        CloseHandle(event);
        CloseHandle(mutex);
        result
    }
}

enum Target {
    Window(usize),
    RestorableWindow(usize, u32),
    Process(u32),
}
impl Owner {
    pub fn watch_restorable_window(&mut self, hwnd: HWND, message: u32) {
        self.watch(Target::RestorableWindow(hwnd as usize, message));
    }
    pub fn watch_window(&mut self, hwnd: HWND) {
        self.watch(Target::Window(hwnd as usize));
    }
    pub fn watch_process(&mut self, pid: u32) {
        self.watch(Target::Process(pid));
    }
    fn watch(&mut self, target: Target) {
        assert!(self.watcher.is_none());
        let (stop, event, property) = (
            self.stop.clone(),
            self.event as usize,
            self.property.clone(),
        );
        self.watcher = Some(thread::spawn(move || unsafe {
            let mut published: HWND = null_mut();
            let marker = GetCurrentProcessId() as usize as HANDLE;
            let mut pending = false;
            while !stop.load(Ordering::Acquire) {
                if WaitForSingleObject(event as HANDLE, 100) == WAIT_OBJECT_0 {
                    pending = true;
                }
                if stop.load(Ordering::Acquire) {
                    break;
                }
                let next = match target {
                    Target::Window(hwnd) => hwnd as HWND,
                    Target::RestorableWindow(hwnd, _) => hwnd as HWND,
                    Target::Process(pid) => find_process(pid).unwrap_or(null_mut()),
                };
                if next != published {
                    remove_property(published, &property, marker);
                    published = next;
                    if !published.is_null() {
                        SetPropW(published, property.as_ptr(), marker);
                    }
                }
                if pending && !published.is_null() {
                    if let Target::RestorableWindow(_, message) = target {
                        PostMessageW(published, message, 0, 0);
                        pending = false;
                    } else if IsWindowVisible(published) != 0 {
                        activate(published);
                        pending = false;
                    }
                }
            }
            remove_property(published, &property, marker);
        }));
    }
}
impl Drop for Owner {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        unsafe {
            SetEvent(self.event);
        }
        if let Some(watcher) = self.watcher.take() {
            let _ = watcher.join();
        }
        unsafe {
            CloseHandle(self.event);
            ReleaseMutex(self.mutex);
            CloseHandle(self.mutex);
        }
    }
}
unsafe fn remove_property(hwnd: HWND, property: &[u16], marker: HANDLE) {
    if !hwnd.is_null() && GetPropW(hwnd, property.as_ptr()) == marker {
        RemovePropW(hwnd, property.as_ptr());
    }
}

struct Find<'a> {
    property: Option<&'a [u16]>,
    pid: u32,
    result: HWND,
}
unsafe extern "system" fn find(hwnd: HWND, param: LPARAM) -> BOOL {
    let state = &mut *(param as *mut Find);
    if let Some(property) = state.property {
        if !GetPropW(hwnd, property.as_ptr()).is_null() && IsWindowVisible(hwnd) != 0 {
            state.result = hwnd;
            return 0;
        }
    } else {
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == state.pid && IsWindowVisible(hwnd) != 0 {
            if state.result.is_null() {
                state.result = hwnd;
            }
            // Prefer the desktop root over a status/password dialog. Before
            // desktop initialization, keep the visible authentication dialog.
            if !FindWindowExW(hwnd, null_mut(), wide("VNCviewerwindow").as_ptr(), null()).is_null()
            {
                state.result = hwnd;
                return 0;
            }
        }
    }
    1
}
pub(crate) unsafe fn find_property(property: &[u16]) -> Option<HWND> {
    let mut state = Find {
        property: Some(property),
        pid: 0,
        result: null_mut(),
    };
    EnumWindows(Some(find), &mut state as *mut _ as _);
    (!state.result.is_null()).then_some(state.result)
}
unsafe fn find_process(pid: u32) -> Option<HWND> {
    let mut state = Find {
        property: None,
        pid,
        result: null_mut(),
    };
    EnumWindows(Some(find), &mut state as *mut _ as _);
    (!state.result.is_null()).then_some(state.result)
}
unsafe fn activate(hwnd: HWND) {
    if IsWindowVisible(hwnd) == 0 {
        return;
    }
    if IsIconic(hwnd) != 0 {
        ShowWindowAsync(hwnd, SW_RESTORE);
    }
    let popup = GetLastActivePopup(hwnd);
    let target = if !popup.is_null() && IsWindowVisible(popup) != 0 {
        popup
    } else {
        hwnd
    };
    SetWindowPos(
        hwnd,
        HWND_TOP,
        0,
        0,
        0,
        0,
        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS | SWP_DEFERERASE,
    );
    if SetForegroundWindow(target) == 0 {
        FlashWindowEx(&FLASHWINFO {
            cbSize: std::mem::size_of::<FLASHWINFO>() as u32,
            hwnd,
            dwFlags: FLASHW_TRAY,
            uCount: 3,
            dwTimeout: 0,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn name() -> String {
        format!("Local\\VncSuiteTest.{}", security::random_key())
    }
    #[test]
    fn identity_uses_endpoint_and_route_not_profile_or_password() {
        let a = Entry {
            host: "EXAMPLE.COM.".into(),
            port: 5900,
            proxy_port: 5901,
            ..Entry::default()
        };
        let mut b = a.clone();
        b.host = "example.com".into();
        b.id = "other".into();
        b.name = "alias".into();
        b.group = "group".into();
        b.password = "changed".into();
        b.proxy_port = 9999;
        assert_eq!(endpoint(&a), endpoint(&b));
        b.port = 5901;
        assert_ne!(endpoint(&a), endpoint(&b));
        b.port = a.port;
        b.proxy_host = "relay".into();
        assert_ne!(endpoint(&a), endpoint(&b));
        let mut c = b.clone();
        c.proxy_host = "RELAY.".into();
        assert_eq!(endpoint(&b), endpoint(&c));
        c.proxy_port += 1;
        assert_ne!(endpoint(&b), endpoint(&c));
        b.host = "2001:db8:0:0::1".into();
        c = b.clone();
        c.host = "2001:db8::1".into();
        assert_eq!(endpoint(&b), endpoint(&c));
        assert_eq!(user_scope().unwrap(), user_scope().unwrap());
    }
    #[test]
    fn simultaneous_launches_have_one_owner_and_release_allows_restart() {
        let key = name();
        let owner = acquire_named(&key).unwrap().unwrap();
        let threads: Vec<_> = (0..4)
            .map(|_| {
                let key = key.clone();
                thread::spawn(move || assert!(acquire_named(&key).unwrap().is_none()))
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        drop(owner);
        assert!(acquire_named(&key).unwrap().is_some());
    }
    #[test]
    fn abandoned_owner_can_be_recovered_without_stale_files() {
        let key = name();
        // Keep a second kernel handle open across owner-thread termination.
        let handle = unsafe { CreateMutexW(null(), 0, wide(&key).as_ptr()) };
        assert!(!handle.is_null());
        let k = key.clone();
        thread::spawn(move || {
            let owner = acquire_named(&k).unwrap().unwrap();
            unsafe {
                CloseHandle(owner.event);
                CloseHandle(owner.mutex);
            }
            std::mem::forget(owner);
        })
        .join()
        .unwrap();
        let owner = acquire_named(&key).unwrap().unwrap();
        drop(owner);
        unsafe {
            CloseHandle(handle);
        }
    }
    #[test]
    fn window_binding_is_removed_on_owner_drop() {
        unsafe {
            let hwnd = CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                wide("Private single-instance fixture").as_ptr(),
                WS_POPUP,
                0,
                0,
                80,
                80,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            );
            assert!(!hwnd.is_null());
            let mut owner = acquire_named(&name()).unwrap().unwrap();
            let property = owner.property.clone();
            owner.watch_window(hwnd);
            let deadline = Instant::now() + Duration::from_secs(2);
            while GetPropW(hwnd, property.as_ptr()).is_null() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(10));
            }
            assert!(!GetPropW(hwnd, property.as_ptr()).is_null());
            // Hidden component windows must never be surfaced by activation.
            SetEvent(owner.event);
            thread::sleep(Duration::from_millis(150));
            assert_eq!(IsWindowVisible(hwnd), 0);
            drop(owner);
            assert!(GetPropW(hwnd, property.as_ptr()).is_null());
            DestroyWindow(hwnd);
        }
    }
    #[test]
    fn quiet_duplicate_does_not_restore_but_user_launch_posts_restore_request() {
        unsafe {
            let hwnd = CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                wide("Own tray fixture").as_ptr(),
                WS_POPUP,
                0,
                0,
                80,
                80,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            );
            assert!(!hwnd.is_null());
            let key = name();
            let message = WM_APP + 100;
            let mut owner = acquire_named(&key).unwrap().unwrap();
            owner.watch_restorable_window(hwnd, message);
            let k = key.clone();
            thread::spawn(move || assert!(acquire_named_mode(&k, false).unwrap().is_none()))
                .join()
                .unwrap();
            thread::sleep(Duration::from_millis(150));
            let mut msg: MSG = std::mem::zeroed();
            assert_eq!(PeekMessageW(&mut msg, hwnd, message, message, PM_REMOVE), 0);
            let k = key.clone();
            let duplicate =
                thread::spawn(move || assert!(acquire_named_mode(&k, true).unwrap().is_none()));
            let deadline = Instant::now() + Duration::from_secs(2);
            while PeekMessageW(&mut msg, hwnd, message, message, PM_REMOVE) == 0 {
                assert!(Instant::now() < deadline);
                thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(
                IsWindowVisible(hwnd),
                0,
                "The owner decides when to show its UI"
            );
            duplicate.join().unwrap();
            drop(owner);
            DestroyWindow(hwnd);
        }
    }
}
