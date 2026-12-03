//! Company SSO runs in a dedicated STA/browser thread, never in the manager's UI pump.
use crate::{app::*, native_ui as ui};
use serde_json::{json, Value};
use std::{
    ffi::c_void,
    num::NonZeroIsize,
    path::PathBuf,
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use webview2_com::{
    ClearBrowsingDataCompletedHandler,
    Microsoft::Web::WebView2::Win32::{
        ICoreWebView2Profile2, ICoreWebView2Settings4, ICoreWebView2_13,
    },
};
use windows_core::Interface;
use windows_sys::Win32::{
    Foundation::*, Networking::WinHttp::*, System::Com::*, UI::WindowsAndMessaging::*,
};
use wry::{
    http::{Request, Response, Uri},
    raw_window_handle::{
        HandleError, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle,
    },
    WebContext, WebViewBuilder, WebViewBuilderExtWindows, WebViewExtWindows,
};

const CALLBACK: &str = "https://vncad.localhost/callback";
const AUTO_TIMEOUT: Duration = Duration::from_secs(20);
const REFRESH_INTERVAL: Duration = Duration::from_secs(60);
const SCRIPT: &str = "inxssov4.js";

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    SignedIn(UserInfo),
    ManualRequired,
    Unavailable,
}
enum Command {
    Manual,
    Renew(Renewal),
    Logout,
    Shutdown,
}
struct Renewal {
    id: String,
    epoch: u64,
    lifetime: Arc<AtomicU64>,
    reply: Sender<Result<crate::ad_protocol::Credentials, String>>,
}
impl Renewal {
    fn finish(self, user: Option<&UserInfo>) {
        let result = if self.lifetime.load(Ordering::SeqCst) != self.epoch {
            Err("登入狀態已變更，請從管理器重新連線。".into())
        } else {
            user.and_then(|user| user.credentials.as_ref())
                .filter(|credentials| {
                    self.id.is_empty() || self.id.eq_ignore_ascii_case(&credentials.id)
                })
                .map(|credentials| credentials.as_ref().clone())
                .ok_or_else(|| "登入已取消、逾時或帳號已變更，請從管理器重新連線。".into())
        };
        let _ = self.reply.send(result);
    }
}
#[derive(Default)]
struct Renewals(Vec<Renewal>);
impl Renewals {
    fn finish(&mut self, user: Option<&UserInfo>) {
        for request in self.0.drain(..) {
            request.finish(user);
        }
    }
}
impl Drop for Renewals {
    fn drop(&mut self) {
        self.finish(None);
    }
}
#[derive(Clone)]
pub struct RenewalHandle {
    commands: Sender<Command>,
    lifetime: Arc<AtomicU64>,
    epoch: u64,
}
impl RenewalHandle {
    pub fn renew(&self, id: &str) -> Result<crate::ad_protocol::Credentials, String> {
        if self.lifetime.load(Ordering::SeqCst) != self.epoch {
            return Err("登入狀態已變更，請從管理器重新連線。".into());
        }
        let (reply, receive) = mpsc::channel();
        self.commands
            .send(Command::Renew(Renewal {
                id: id.into(),
                epoch: self.epoch,
                lifetime: self.lifetime.clone(),
                reply,
            }))
            .map_err(|_| "SSO 登入元件已關閉，請重新開啟管理器。")?;
        receive
            .recv_timeout(Duration::from_secs(650))
            .map_err(|_| "SSO 重新登入已取消或逾時。".to_owned())?
    }
}
struct Verified {
    generation: u64,
    user: UserInfo,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UserInfo {
    pub name: String,
    // Only this redacted copy crosses into the manager UI. Never save it to disk.
    pub details: Value,
    pub credentials: Option<Arc<crate::ad_protocol::Credentials>>,
}

impl UserInfo {
    pub fn summary(&self) -> [String; 4] {
        fn field(value: &Value, aliases: &[&str]) -> Option<String> {
            let fields = value.as_object()?;
            aliases.iter().find_map(|alias| {
                fields
                    .iter()
                    .find(|(key, _)| key.eq_ignore_ascii_case(alias))
                    .and_then(|(_, value)| match value {
                        Value::String(text) if !text.trim().is_empty() => {
                            Some(text.trim().to_owned())
                        }
                        Value::Number(number) => Some(number.to_string()),
                        _ => None,
                    })
            })
        }
        [
            field(
                &self.details,
                &[
                    "MemAD",
                    "AD",
                    "ADAccount",
                    "ADName",
                    "Account",
                    "AccountName",
                    "SamAccountName",
                    "UserPrincipalName",
                ],
            ),
            field(
                &self.details,
                &["MemID", "ID", "UserID", "EmployeeID", "EmpID"],
            ),
            field(
                &self.details,
                &["MemName", "Name", "DisplayName", "UserName"],
            )
            .or_else(|| Some(self.name.clone())),
            field(
                &self.details,
                &[
                    "IP",
                    "MemIP",
                    "ClientIP",
                    "UserIP",
                    "LoginIP",
                    "IPAddress",
                    "RemoteIP",
                ],
            ),
        ]
        .map(|value| value.unwrap_or_else(|| "—".into()))
    }
    fn from_verified(value: &Value) -> Result<Self, String> {
        Ok(Self {
            name: member_name(value)?,
            details: redact_details(value),
            credentials: Some(Arc::new(crate::ad_protocol::Credentials::from_sso(value)?)),
        })
    }
}

fn redact_details(value: &Value) -> Value {
    match value {
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, value)| {
                    let normalized: String = key
                        .chars()
                        .filter(|c| c.is_ascii_alphanumeric())
                        .flat_map(char::to_lowercase)
                        .collect();
                    let sensitive = [
                        "token",
                        "password",
                        "passwd",
                        "secret",
                        "credential",
                        "assertion",
                        "ticket",
                        "authorization",
                        "privatekey",
                        "accesskey",
                        "sessionkey",
                        "sessionid",
                        "cookie",
                    ]
                    .iter()
                    .any(|term| normalized.contains(term));
                    (
                        key.clone(),
                        if sensitive {
                            Value::String("（已遮蔽）".into())
                        } else {
                            redact_details(value)
                        },
                    )
                })
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(redact_details).collect()),
        _ => value.clone(),
    }
}

pub struct Client {
    commands: Sender<Command>,
    events: Receiver<(u64, Event)>,
    // Invalidate requests synchronously on logout, even while the worker initializes.
    generation: Arc<AtomicU64>,
    lifetime: Arc<AtomicU64>,
}
impl Client {
    pub fn start(dir: PathBuf) -> Result<Self, String> {
        let (commands, receive) = mpsc::channel();
        let (send, events) = mpsc::channel();
        let generation = Arc::new(AtomicU64::new(1));
        let worker_generation = generation.clone();
        std::thread::Builder::new()
            .name("company-sso".into())
            .spawn(move || {
                if worker(dir, receive, send.clone(), worker_generation.clone()).is_err() {
                    // Never include URLs, tickets or HTTP response bodies in logs/UI.
                    let _ =
                        send.send((worker_generation.load(Ordering::SeqCst), Event::Unavailable));
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            commands,
            events,
            generation,
            lifetime: Arc::new(AtomicU64::new(1)),
        })
    }
    pub fn manual(&self) -> Result<(), String> {
        self.commands.send(Command::Manual).map_err(|_| "SSO 登入元件無法啟動，請確認已安裝 Microsoft Edge WebView2 Runtime，然後重新開啟管理器。".into())
    }
    pub fn logout(&self) {
        self.lifetime.fetch_add(1, Ordering::SeqCst);
        self.generation.fetch_add(1, Ordering::SeqCst);
        let _ = self.commands.send(Command::Logout);
    }
    pub fn renewal_handle(&self) -> RenewalHandle {
        RenewalHandle {
            commands: self.commands.clone(),
            lifetime: self.lifetime.clone(),
            epoch: self.lifetime.load(Ordering::SeqCst),
        }
    }
    pub fn poll(&self) -> Vec<Event> {
        self.events
            .try_iter()
            .filter_map(|(generation, event)| {
                (generation == self.generation.load(Ordering::SeqCst)).then_some(event)
            })
            .collect()
    }
}
impl Drop for Client {
    fn drop(&mut self) {
        self.lifetime.fetch_add(1, Ordering::SeqCst);
        self.generation.fetch_add(1, Ordering::SeqCst);
        let _ = self.commands.send(Command::Shutdown);
    }
}

fn base_address(script: &str) -> Result<String, String> {
    let line = script
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("var baseAddr = "))
        .ok_or("SSO base address missing")?;
    let base = line
        .split('\'')
        .nth(1)
        .ok_or("SSO base address invalid")?
        .trim_end_matches('/');
    let uri: Uri = base.parse().map_err(|_| "SSO base address invalid")?;
    if uri.scheme_str() != Some("https")
        || uri.host().is_none()
        || uri.path() != "/"
        || uri.query().is_some()
        || uri.authority().unwrap().as_str().contains('@')
    {
        return Err("SSO requires an HTTPS origin".into());
    }
    Ok(base.to_owned())
}

fn member_name(value: &Value) -> Result<String, String> {
    let id = value["MemID"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or("SSO missing MemID")?;
    let token = value["SSOToken"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 32768)
        .ok_or("SSO missing token")?;
    if token.chars().any(|c| c.is_control() || c == ';') {
        return Err("SSO invalid token".into());
    }
    let name = value["MemName"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(id)
        .trim();
    if name.chars().count() > 256 || name.chars().any(char::is_control) {
        return Err("SSO invalid member name".into());
    }
    Ok(name.to_owned())
}

fn verify(base: &str, body: &[u8]) -> Result<(Value, String), String> {
    if body.len() > 65536 {
        return Err("SSO request too large".into());
    }
    let request: Value = serde_json::from_slice(body).map_err(|_| "SSO invalid request")?;
    let token = request["Token"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 32768)
        .ok_or("SSO missing token")?;
    // The caller cannot change the verified server, SysID or IP-check policy.
    let data = serde_json::to_vec(&json!({"Token":token,"IsCheckIP":true,"SysID":null})).unwrap();
    let response = post_json(&format!("{base}/api/SSO/VerifyToken"), &data)?;
    let name = member_name(&response)?;
    Ok((response, name))
}

struct Internet(*mut c_void);
impl Internet {
    fn new(handle: *mut c_void) -> Result<Self, String> {
        if handle.is_null() {
            Err("SSO HTTPS connection failed".into())
        } else {
            Ok(Self(handle))
        }
    }
}
impl Drop for Internet {
    fn drop(&mut self) {
        unsafe {
            WinHttpCloseHandle(self.0);
        }
    }
}

fn post_json(address: &str, body: &[u8]) -> Result<Value, String> {
    let uri: Uri = address.parse().map_err(|_| "Invalid SSO address")?;
    let secure = uri.scheme_str() == Some("https");
    if !secure && !cfg!(test) {
        return Err("SSO requires HTTPS".into());
    }
    unsafe {
        let session = Internet::new(WinHttpOpen(
            wide("VncADViewer/SSO").as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            null(),
            null(),
            0,
        ))?;
        if WinHttpSetTimeouts(session.0, 5000, 5000, 5000, 8000) == 0 {
            return Err("SSO timeout configuration failed".into());
        }
        let connection = Internet::new(WinHttpConnect(
            session.0,
            wide(uri.host().ok_or("Invalid SSO host")?).as_ptr(),
            uri.port_u16().unwrap_or(if secure { 443 } else { 80 }),
            0,
        ))?;
        let request = Internet::new(WinHttpOpenRequest(
            connection.0,
            wide("POST").as_ptr(),
            wide(uri.path_and_query().ok_or("Invalid SSO path")?.as_str()).as_ptr(),
            null(),
            null(),
            null(),
            if secure { WINHTTP_FLAG_SECURE } else { 0 },
        ))?;
        // Do not forward a bearer ticket to a redirected host.
        let redirects = WINHTTP_DISABLE_REDIRECTS;
        if WinHttpSetOption(
            request.0,
            WINHTTP_OPTION_DISABLE_FEATURE,
            &redirects as *const _ as _,
            4,
        ) == 0
        {
            return Err("SSO redirect policy failed".into());
        }
        if WinHttpSendRequest(
            request.0,
            wide("Content-Type: application/json\r\n").as_ptr(),
            u32::MAX,
            body.as_ptr() as _,
            body.len() as u32,
            body.len() as u32,
            0,
        ) == 0
            || WinHttpReceiveResponse(request.0, null_mut()) == 0
        {
            return Err("SSO HTTPS request failed".into());
        }
        let mut status = 0u32;
        let mut size = 4;
        if WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            &mut status as *mut _ as _,
            &mut size,
            null_mut(),
        ) == 0
            || status != 200
        {
            return Err("SSO verification rejected".into());
        }
        let mut bytes = Vec::new();
        loop {
            let mut buffer = [0u8; 8192];
            let mut read = 0;
            if WinHttpReadData(
                request.0,
                buffer.as_mut_ptr() as _,
                buffer.len() as u32,
                &mut read,
            ) == 0
            {
                return Err("SSO response failed".into());
            }
            if read == 0 {
                break;
            }
            bytes.extend_from_slice(&buffer[..read as usize]);
            if bytes.len() > 262144 {
                return Err("SSO response too large".into());
            }
        }
        serde_json::from_slice(&bytes).map_err(|_| "Invalid SSO response".into())
    }
}

fn response(status: u16, content_type: &str, body: impl Into<Vec<u8>>) -> Response<Vec<u8>> {
    Response::builder()
        .status(status)
        .header("Content-Type", content_type)
        .header("Cache-Control", "no-store")
        .header("X-Content-Type-Options", "nosniff")
        .body(body.into())
        .unwrap()
}

fn attempt(request: &Request<Vec<u8>>) -> Option<u64> {
    request
        .uri()
        .query()?
        .split('&')
        .find_map(|part| part.strip_prefix("attempt=")?.parse().ok())
}

struct NativeWindow(HWND);
impl HasWindowHandle for NativeWindow {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let handle = Win32WindowHandle::new(
            NonZeroIsize::new(self.0 as isize).ok_or(HandleError::Unavailable)?,
        );
        Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::Win32(handle)) })
    }
}
struct BrowserWindow(HWND);
impl Drop for BrowserWindow {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.0);
        }
    }
}
struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}

fn clear_login_data(view: &wry::WebView) -> Result<Receiver<bool>, String> {
    let (send, receive) = mpsc::channel();
    unsafe {
        let browser = view
            .controller()
            .CoreWebView2()
            .map_err(|_| "SSO browser unavailable")?;
        browser.Stop().map_err(|_| "SSO stop failed")?;
        // Clear the whole app-only profile, including the corporate origin's
        // HttpOnly cookies, DOM storage and saved form/password data.
        let profile = browser
            .cast::<ICoreWebView2_13>()
            .and_then(|browser| browser.Profile())
            .and_then(|profile| profile.cast::<ICoreWebView2Profile2>())
            .map_err(|_| "SSO profile cleanup unavailable")?;
        profile
            .ClearBrowsingDataAll(&ClearBrowsingDataCompletedHandler::create(Box::new(
                move |result| {
                    let _ = send.send(result.is_ok());
                    Ok(())
                },
            )))
            .map_err(|_| "SSO profile cleanup failed")?;
    }
    Ok(receive)
}
unsafe extern "system" fn browser_proc(hwnd: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if message == WM_NCCREATE {
        SetWindowLongPtrW(
            hwnd,
            GWLP_USERDATA,
            (*(l as *const CREATESTRUCTW)).lpCreateParams as isize,
        );
    }
    if message == WM_CLOSE {
        let cancelled = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const AtomicBool;
        if !cancelled.is_null() {
            (*cancelled).store(true, Ordering::SeqCst);
        }
        ShowWindow(hwnd, SW_HIDE);
        return 0;
    }
    if message == WM_DESTROY {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
    }
    DefWindowProcW(hwnd, message, w, l)
}

fn worker(
    dir: PathBuf,
    commands: Receiver<Command>,
    events: Sender<(u64, Event)>,
    generation: Arc<AtomicU64>,
) -> Result<(), String> {
    let script = std::fs::read_to_string(dir.join(SCRIPT)).map_err(|_| "SSO script missing")?;
    let base = base_address(&script)?;
    // A separate, per-Windows-user profile retains only this application's SSO session.
    let profile = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA missing")?)
        .join("VncADViewer/SSO");
    run_browser(
        BrowserSettings {
            script,
            base,
            profile,
            timeout: AUTO_TIMEOUT,
            refresh_interval: REFRESH_INTERVAL,
        },
        commands,
        events,
        generation,
    )
}

struct BrowserSettings {
    script: String,
    base: String,
    profile: PathBuf,
    timeout: Duration,
    refresh_interval: Duration,
}

fn run_browser(
    settings: BrowserSettings,
    commands: Receiver<Command>,
    events: Sender<(u64, Event)>,
    generation: Arc<AtomicU64>,
) -> Result<(), String> {
    let BrowserSettings {
        script,
        base,
        profile,
        timeout,
        refresh_interval,
    } = settings;
    std::fs::create_dir_all(&profile).map_err(|_| "SSO profile unavailable")?;
    unsafe {
        if CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) < 0 {
            return Err("SSO COM initialization failed".into());
        }
    }
    let _apartment = Apartment;
    unsafe {
        ui::register("VncCompanySSO", Some(browser_proc))?;
    }
    let cancelled = Arc::new(AtomicBool::new(false));
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            wide("VncCompanySSO").as_ptr(),
            wide("公司 SSO 登入").as_ptr(),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            760,
            680,
            null_mut(),
            null_mut(),
            windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(null()),
            Arc::as_ptr(&cancelled) as _,
        )
    };
    if hwnd.is_null() {
        return Err("SSO window unavailable".into());
    }
    let _window = BrowserWindow(hwnd);
    let native = NativeWindow(hwnd);
    let mut context = WebContext::new(Some(profile));
    let (verified_send, verified) = mpsc::channel();
    let pending = Arc::new(Mutex::new(None::<Verified>));
    let current = generation.clone();
    let busy = Arc::new(AtomicU64::new(0));
    let view = WebViewBuilder::new_with_web_context(&mut context)
        .with_https_scheme(true)
        .with_focused(false)
        .with_devtools(false)
        .with_permission_handler(|_| wry::PermissionResponse::Deny)
        .with_browser_accelerator_keys(false)
        .with_navigation_handler(|address| address == "about:blank" || address.parse::<Uri>().is_ok_and(|uri| uri.scheme_str() == Some("https") || (cfg!(test) && uri.scheme_str() == Some("http") && uri.host() == Some("127.0.0.1"))))
        .with_asynchronous_custom_protocol("vncad".into(), move |_, request, responder| {
            let path = request.uri().path();
            if request.method() == "POST" && request.headers().get("Origin").and_then(|value| value.to_str().ok()) != Some("https://vncad.localhost") {
                responder.respond(response(403,"application/json",b"{}".to_vec()));
                return;
            }
            if request.method() == "POST" && path == "/complete" {
                let expected = attempt(&request).unwrap_or(0);
                if expected != 0 && expected == current.load(Ordering::SeqCst) {
                    let mut pending = pending.lock().unwrap();
                    if pending.as_ref().is_some_and(|result| result.generation == expected) {
                        let _ = verified_send.send(pending.take().unwrap());
                    }
                }
                responder.respond(response(200,"application/json",b"{}".to_vec()));
                return;
            }
            if request.method() == "POST" && path == "/verify" {
                let expected = attempt(&request).unwrap_or(0);
                if expected == 0 || expected != current.load(Ordering::SeqCst) || busy.swap(expected, Ordering::SeqCst) == expected {
                    responder.respond(response(409,"application/json",br#"{"Message":"Cancelled"}"#.to_vec()));
                    return;
                }
                let base = base.clone(); let pending = pending.clone(); let current = current.clone(); let busy = busy.clone();
                std::thread::spawn(move || {
                    let result = verify(&base,request.body());
                    let _ = busy.compare_exchange(expected,0,Ordering::SeqCst,Ordering::SeqCst);
                    if expected != current.load(Ordering::SeqCst) {
                        responder.respond(response(409,"application/json",b"{}".to_vec()));
                    } else if let Ok((value,_name)) = result {
                        if let Ok(user) = UserInfo::from_verified(&value) {
                            *pending.lock().unwrap() = Some(Verified{generation:expected,user});
                        }
                        responder.respond(response(200,"application/json",serde_json::to_vec(&value).unwrap()));
                    } else {
                        responder.respond(response(401,"application/json",br#"{"Message":"SSO verification failed"}"#.to_vec()));
                    }
                });
                return;
            }
            let page = match (request.method().as_str(),path) {
                ("GET","/callback") => response(200,"text/html; charset=utf-8",include_bytes!("../assets/sso/callback.html").to_vec()),
                ("GET","/bridge.js") => response(200,"text/javascript; charset=utf-8",include_bytes!("../assets/sso/bridge.js").to_vec()),
                ("GET","/inxssov4.js") => response(200,"text/javascript; charset=utf-8",script.as_bytes().to_vec()),
                ("GET","/signed-out") => response(200,"text/html; charset=utf-8",b"<script>document.cookie='SSOToken=;Max-Age=0;path=/';localStorage.removeItem('SAMv4VisitCount');</script>".to_vec()),
                _ => response(404,"text/plain",b"Not found".to_vec()),
            };
            responder.respond(page);
        })
        .with_url(format!("{CALLBACK}?attempt={}",generation.load(Ordering::SeqCst)))
        // This window contains only the login page. Full-window hosting also
        // attaches Wry's parent resize handler, instead of a 200x200 child view.
        .build(&native).map_err(|_| "SSO WebView2 unavailable")?;
    let browser_settings = unsafe {
        view.controller()
            .CoreWebView2()
            .and_then(|webview| webview.Settings())
    }
    .map_err(|_| "SSO settings unavailable")?;
    unsafe {
        browser_settings
            .SetAreDefaultScriptDialogsEnabled(false)
            .map_err(|_| "SSO background dialogs unavailable")?;
        if let Ok(settings) = browser_settings.cast::<ICoreWebView2Settings4>() {
            let _ = settings.SetIsPasswordAutosaveEnabled(false);
            let _ = settings.SetIsGeneralAutofillEnabled(false);
        }
    }
    let mut active = true;
    #[cfg(test)]
    tests::check_full_window_layout(&view, hwnd);
    let mut manual = false;
    let mut deadline = Instant::now() + timeout;
    let mut clearing: Option<(Receiver<bool>, Instant)> = None;
    let mut manual_after_clear = false;
    let mut resume_manual = false;
    let mut renewals = Renewals::default();
    let mut refresh_after: Option<Instant> = None;
    loop {
        if let Some((receive, deadline)) = &clearing {
            match receive.try_recv() {
                Ok(true) => {
                    clearing = None;
                    resume_manual = std::mem::take(&mut manual_after_clear);
                }
                Ok(false) | Err(mpsc::TryRecvError::Disconnected) => {
                    return Err("SSO profile cleanup failed".into())
                }
                Err(mpsc::TryRecvError::Empty) if Instant::now() >= *deadline => {
                    return Err("SSO profile cleanup timed out".into())
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if cancelled.swap(false, Ordering::SeqCst) && active {
            renewals.finish(None);
            refresh_after = None;
            active = false;
            generation.fetch_add(1, Ordering::SeqCst);
            let _ = view.load_url("about:blank");
            unsafe {
                let _ = browser_settings.SetAreDefaultScriptDialogsEnabled(false);
            }
            let _ = events.send((generation.load(Ordering::SeqCst), Event::ManualRequired));
        }
        loop {
            let command = if std::mem::take(&mut resume_manual) {
                Command::Manual
            } else {
                match commands.try_recv() {
                    Ok(command) => command,
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => return Ok(()),
                }
            };
            match command {
                Command::Shutdown => return Ok(()),
                Command::Renew(request) => {
                    if request.lifetime.load(Ordering::SeqCst) != request.epoch
                        || clearing.is_some()
                        || renewals.0.len() >= 64
                    {
                        request.finish(None);
                        continue;
                    }
                    renewals.0.push(request);
                    if !active {
                        let next = generation.fetch_add(1, Ordering::SeqCst) + 1;
                        view.load_url(&format!("{CALLBACK}?attempt={next}"))
                            .map_err(|_| "SSO navigation failed")?;
                        active = true;
                        manual = false;
                        refresh_after = None;
                        deadline = Instant::now() + AUTO_TIMEOUT;
                    }
                }
                Command::Logout => {
                    renewals.finish(None);
                    refresh_after = None;
                    active = false;
                    manual_after_clear = false;
                    unsafe {
                        let _ = browser_settings.SetAreDefaultScriptDialogsEnabled(false);
                    }
                    unsafe {
                        ShowWindow(hwnd, SW_HIDE);
                    }
                    view.load_url("about:blank")
                        .map_err(|_| "SSO logout failed")?;
                    if clearing.is_none() {
                        clearing = Some((
                            clear_login_data(&view)?,
                            Instant::now() + Duration::from_secs(20),
                        ));
                    }
                }
                Command::Manual => {
                    if clearing.is_some() {
                        manual_after_clear = true;
                        continue;
                    }
                    unsafe {
                        let _ = browser_settings.SetAreDefaultScriptDialogsEnabled(!cfg!(test));
                    }
                    if !active || !manual {
                        let next = generation.fetch_add(1, Ordering::SeqCst) + 1;
                        view.load_url(&format!("{CALLBACK}?attempt={next}"))
                            .map_err(|_| "SSO navigation failed")?;
                    }
                    active = true;
                    manual = true;
                    deadline = Instant::now() + Duration::from_secs(600);
                    if !cfg!(test) {
                        unsafe {
                            ShowWindow(hwnd, SW_SHOWNORMAL);
                            SetForegroundWindow(hwnd);
                        }
                        let _ = view.focus();
                    }
                }
            }
        }
        while let Ok(result) = verified.try_recv() {
            if active && result.generation == generation.load(Ordering::SeqCst) {
                active = false;
                renewals.finish(Some(&result.user));
                refresh_after = Some(Instant::now() + refresh_interval);
                unsafe {
                    let _ = browser_settings.SetAreDefaultScriptDialogsEnabled(false);
                }
                unsafe {
                    ShowWindow(hwnd, SW_HIDE);
                }
                let _ = events.send((result.generation, Event::SignedIn(result.user)));
            }
        }
        if active && Instant::now() >= deadline {
            if !manual && !renewals.0.is_empty() {
                manual = true;
                deadline = Instant::now() + Duration::from_secs(600);
                unsafe {
                    let _ = browser_settings.SetAreDefaultScriptDialogsEnabled(!cfg!(test));
                    if !cfg!(test) {
                        ShowWindow(hwnd, SW_SHOWNORMAL);
                        SetForegroundWindow(hwnd);
                    }
                }
            } else {
                active = false;
                refresh_after = None;
                renewals.finish(None);
                unsafe {
                    let _ = browser_settings.SetAreDefaultScriptDialogsEnabled(false);
                }
                generation.fetch_add(1, Ordering::SeqCst);
                let _ = view.load_url("about:blank");
                unsafe {
                    ShowWindow(hwnd, SW_HIDE);
                }
                let _ = events.send((generation.load(Ordering::SeqCst), Event::ManualRequired));
            }
        }
        if !active && clearing.is_none() && refresh_after.is_some_and(|at| Instant::now() >= at) {
            refresh_after = None;
            let next = generation.fetch_add(1, Ordering::SeqCst) + 1;
            view.load_url(&format!("{CALLBACK}?attempt={next}"))
                .map_err(|_| "SSO refresh failed")?;
            active = true;
            manual = false;
            deadline = Instant::now() + AUTO_TIMEOUT;
        }
        unsafe {
            let mut message = std::mem::zeroed();
            while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
            MsgWaitForMultipleObjects(0, null(), 0, 25, QS_ALLINPUT);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
    };

    fn fixture_user() -> UserInfo {
        UserInfo {
            name: "SSO 測試者".into(),
            credentials: Some(Arc::new(crate::ad_protocol::Credentials {
                id: "fixture-user".into(),
                token: "fixture-ticket".into(),
            })),
            details: json!({"MemID":"fixture-user","MemName":"SSO 測試者","SSOToken":"（已遮蔽）"}),
        }
    }

    #[test]
    fn sso_account_summary_selects_four_fields_and_leaves_missing_values_empty() {
        let user = UserInfo {
            name: "Verified name".into(),
            credentials: None,
            details: json!({"ad":"OA\\test","id":123,"name":"Test User","ip":"192.0.2.5","Other":"ignored"}),
        };
        assert_eq!(
            user.summary(),
            ["OA\\test", "123", "Test User", "192.0.2.5"]
        );
        let user = UserInfo {
            name: "Verified name".into(),
            credentials: None,
            details: json!({"MemID":"00123","SSOToken":"hidden","IP":null}),
        };
        assert_eq!(user.summary(), ["—", "00123", "Verified name", "—"]);
    }

    #[test]
    fn sso_details_preserves_unknown_fields_and_masks_nested_credentials() {
        let response = json!({"MemID":"employee1","MemName":"測試者","SSOToken":"sensitive-ticket","Department":{"Code":"IT","Manager":null,"Enabled":true,"Count":3},"Roles":["Viewer",{"access_token":"nested-ticket","Display":"Operator"}],"password":"test-password","Credentials":{"arbitrary":"private"}});
        let user = UserInfo::from_verified(&response).unwrap();
        assert_eq!(user.name, "測試者");
        assert_eq!(user.details["Department"], response["Department"]);
        assert_eq!(user.details["Roles"][0], "Viewer");
        assert_eq!(user.details["Roles"][1]["Display"], "Operator");
        assert_eq!(user.details["SSOToken"], "（已遮蔽）");
        let display = serde_json::to_string(&user.details).unwrap();
        for secret in [
            "sensitive-ticket",
            "nested-ticket",
            "test-password",
            "private",
        ] {
            assert!(!display.contains(secret));
        }
        assert_eq!(
            response["SSOToken"], "sensitive-ticket",
            "The redacted UI copy must not change the browser's original response"
        );
    }

    pub(super) fn check_full_window_layout(view: &wry::WebView, hwnd: HWND) {
        for (width, height) in [(760, 680), (480, 360), (1100, 760), (760, 680)] {
            unsafe {
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    0,
                    0,
                    width,
                    height,
                    SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOZORDER,
                );
                let mut client: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut client);
                let bounds = view.bounds().unwrap();
                let size = bounds.size.to_physical::<i32>(1.0);
                let position = bounds.position.to_physical::<i32>(1.0);
                assert_eq!((position.x, position.y), (0, 0));
                assert_eq!(
                    (size.width, size.height),
                    (client.right, client.bottom),
                    "SSO page must fill the whole client area when resized"
                );
            }
        }
    }

    struct MockCompany {
        base: String,
        mode: Arc<AtomicU64>,
        logons: Arc<AtomicU64>,
        revision: Arc<AtomicU64>,
        stop: Arc<AtomicBool>,
        thread: Option<std::thread::JoinHandle<()>>,
    }
    impl MockCompany {
        fn start() -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let base = format!("http://{}", listener.local_addr().unwrap());
            let mode = Arc::new(AtomicU64::new(0));
            let logons = Arc::new(AtomicU64::new(0));
            let revision = Arc::new(AtomicU64::new(0));
            let server_revision = revision.clone();
            let stop = Arc::new(AtomicBool::new(false));
            let (server_mode, server_logons, server_stop) =
                (mode.clone(), logons.clone(), stop.clone());
            let thread = std::thread::spawn(move || {
                while !server_stop.load(Ordering::SeqCst) {
                    let (mut socket, _) = match listener.accept() {
                        Ok(socket) => socket,
                        Err(_) => {
                            std::thread::sleep(Duration::from_millis(10));
                            continue;
                        }
                    };
                    socket
                        .set_read_timeout(Some(Duration::from_secs(3)))
                        .unwrap();
                    let mut data = Vec::new();
                    let header_end = loop {
                        let mut block = [0u8; 4096];
                        let n = match socket.read(&mut block) {
                            Ok(n) if n > 0 => n,
                            _ => break None,
                        };
                        data.extend_from_slice(&block[..n]);
                        if let Some(i) = data.windows(4).position(|s| s == b"\r\n\r\n") {
                            break Some(i + 4);
                        }
                    };
                    let Some(header_end) = header_end else {
                        continue;
                    };
                    let headers = String::from_utf8_lossy(&data[..header_end]).to_string();
                    let content_length = headers
                        .lines()
                        .find_map(|line| {
                            let (key, value) = line.split_once(':')?;
                            key.eq_ignore_ascii_case("Content-Length")
                                .then(|| value.trim().parse::<usize>().unwrap())
                        })
                        .unwrap_or(0);
                    while data.len() < header_end + content_length {
                        let mut block = [0u8; 4096];
                        let n = socket.read(&mut block).unwrap();
                        if n == 0 {
                            break;
                        }
                        data.extend_from_slice(&block[..n]);
                    }
                    let mode = server_mode.load(Ordering::SeqCst);
                    let revision = server_revision.load(Ordering::SeqCst);
                    let ticket = if revision == 0 {
                        "fixture-ticket".into()
                    } else {
                        format!("fixture-ticket-{revision}")
                    };
                    let (status, kind, body) = if headers.starts_with("POST /api/SSO/VerifyToken ")
                    {
                        let request: Value = serde_json::from_slice(&data[header_end..]).unwrap();
                        assert_eq!(request["IsCheckIP"], true);
                        assert!(request["SysID"].is_null());
                        assert!(request["Token"]
                            .as_str()
                            .unwrap()
                            .starts_with("fixture-ticket"));
                        if mode == 4 && request["Token"] != ticket {
                            (401, "application/json", "{}".to_owned())
                        } else if mode == 2 {
                            (
                                200,
                                "application/json",
                                r#"{"MemName":"Unverified"}"#.to_owned(),
                            )
                        } else {
                            (200,"application/json",json!({"MemID":"fixture-user","MemName":"SSO 測試者","SSOToken":ticket}).to_string())
                        }
                    } else if headers.starts_with("GET /form/Logon.html?") {
                        server_logons.fetch_add(1, Ordering::SeqCst);
                        let cached_cookie = headers.lines().any(|line| {
                            line.starts_with("Cookie:") && line.contains("CompanySSO=remembered")
                        });
                        let body = if mode == 0 && !cached_cookie {
                            "<html><body>Manual login required<script>if(localStorage.getItem('CompanyRemembered'))location.replace(new URL(location.href).searchParams.get('url')+'&Token=fixture-ticket')</script></body></html>"
                        } else {
                            "<script>localStorage.setItem('CompanyRemembered','yes');location.replace(new URL(location.href).searchParams.get('url')+'&Token=fixture-ticket')</script>"
                        };
                        (
                            200,
                            "text/html; charset=utf-8",
                            body.replace("fixture-ticket", &ticket),
                        )
                    } else {
                        (404, "text/plain", "Not found".into())
                    };
                    let cookie = if mode == 1 && headers.starts_with("GET /form/Logon.html?") {
                        "Set-Cookie: CompanySSO=remembered; HttpOnly; Path=/; Max-Age=3600; SameSite=Lax\r\n"
                    } else {
                        ""
                    };
                    let output = format!("HTTP/1.1 {status} OK\r\nContent-Type: {kind}\r\n{cookie}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len());
                    let _ = socket.write_all(output.as_bytes());
                }
            });
            Self {
                base,
                mode,
                logons,
                revision,
                stop,
                thread: Some(thread),
            }
        }
    }
    impl Drop for MockCompany {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            self.thread.take().unwrap().join().unwrap();
        }
    }

    fn browser_fixture(
        company: &MockCompany,
        profile: PathBuf,
    ) -> (Client, std::thread::JoinHandle<Result<(), String>>) {
        browser_fixture_interval(company, profile, REFRESH_INTERVAL)
    }
    fn browser_fixture_interval(
        company: &MockCompany,
        profile: PathBuf,
        refresh_interval: Duration,
    ) -> (Client, std::thread::JoinHandle<Result<(), String>>) {
        let fixture = std::env::var_os("VNC_SSO_TEST_SCRIPT")
            .expect("Set VNC_SSO_TEST_SCRIPT to an authorized SSO test script");
        let original = std::fs::read_to_string(fixture).expect("Read VNC_SSO_TEST_SCRIPT");
        let original_base = base_address(&original).unwrap();
        let script = original.replace(&original_base, &company.base);
        let (commands, receive) = mpsc::channel();
        let (send, events) = mpsc::channel();
        let generation = Arc::new(AtomicU64::new(1));
        let worker_generation = generation.clone();
        let base = company.base.clone();
        let thread = std::thread::spawn(move || {
            run_browser(
                BrowserSettings {
                    script,
                    base,
                    profile,
                    timeout: Duration::from_secs(2),
                    refresh_interval,
                },
                receive,
                send,
                worker_generation,
            )
        });
        (
            Client {
                commands,
                events,
                generation,
                lifetime: Arc::new(AtomicU64::new(1)),
            },
            thread,
        )
    }
    fn wait_event(client: &Client) -> Event {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(event) = client.poll().into_iter().next() {
                return event;
            }
            assert!(Instant::now() < deadline, "No SSO browser event");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    #[ignore = "requires a local SSO script and WebView2"]
    fn sso_background_refresh_uses_rotated_token_and_expired_cookie_reauthenticates() {
        let company = MockCompany::start();
        company.mode.store(1, Ordering::SeqCst);
        let profile =
            std::env::temp_dir().join(format!("VncSsoRenew-{}", crate::security::random_key()));
        let (client, thread) =
            browser_fixture_interval(&company, profile.clone(), Duration::from_secs(2));
        assert_eq!(wait_event(&client), Event::SignedIn(fixture_user()));
        company.revision.store(1, Ordering::SeqCst);
        let Event::SignedIn(user) = wait_event(&client) else {
            panic!("No background renewal");
        };
        assert_eq!(user.credentials.as_ref().unwrap().token, "fixture-ticket-1");
        // The company now rejects the cookie's ticket; the supplied JS must go
        // through Logon again and the central renewal broker must use the result.
        company.revision.store(2, Ordering::SeqCst);
        company.mode.store(4, Ordering::SeqCst);
        let before = company.logons.load(Ordering::SeqCst);
        let handle = client.renewal_handle();
        let renewing = std::thread::spawn(move || handle.renew("fixture-user"));
        assert_eq!(renewing.join().unwrap().unwrap().token, "fixture-ticket-2");
        let Event::SignedIn(user) = wait_event(&client) else {
            panic!("Manager did not receive new identity");
        };
        assert_eq!(user.credentials.as_ref().unwrap().token, "fixture-ticket-2");
        assert!(company.logons.load(Ordering::SeqCst) > before);
        let old_handle = client.renewal_handle();
        client.logout();
        assert!(old_handle.renew("fixture-user").is_err());
        drop(client);
        thread.join().unwrap().unwrap();
        assert!(profile
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("VncSsoRenew-"));
        assert_eq!(profile.parent().unwrap(), std::env::temp_dir());
        // WebView2 releases its profile files asynchronously after shutdown.
        let cleanup_deadline = Instant::now() + Duration::from_secs(5);
        while let Err(error) = std::fs::remove_dir_all(&profile) {
            assert!(
                Instant::now() < cleanup_deadline,
                "Test profile cleanup failed: {error}"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    #[ignore = "requires a local SSO script and WebView2"]
    fn renewal_never_returns_another_account_and_logout_cancels_pending_reply() {
        let lifetime = Arc::new(AtomicU64::new(1));
        let (reply, receive) = mpsc::channel();
        Renewal {
            id: "another-user".into(),
            epoch: 1,
            lifetime: lifetime.clone(),
            reply,
        }
        .finish(Some(&fixture_user()));
        assert!(receive.recv().unwrap().is_err());
        let (reply, receive) = mpsc::channel();
        let request = Renewal {
            id: "fixture-user".into(),
            epoch: 1,
            lifetime: lifetime.clone(),
            reply,
        };
        lifetime.fetch_add(1, Ordering::SeqCst);
        request.finish(Some(&fixture_user()));
        assert!(receive.recv().unwrap().is_err());
        let (reply, receive) = mpsc::channel();
        let mut requests = Renewals::default();
        requests.0.push(Renewal {
            id: "fixture-user".into(),
            epoch: 2,
            lifetime,
            reply,
        });
        drop(requests);
        assert!(receive.recv().unwrap().is_err());
    }

    #[test]
    #[ignore = "requires a local SSO script and WebView2"]
    fn sso_browser_async_timeout_manual_login_logout_and_restart_reverification() {
        let company = MockCompany::start();
        let profile =
            std::env::temp_dir().join(format!("VncSsoFixture-{}", crate::security::random_key()));
        let (client, thread) = browser_fixture(&company, profile.clone());
        assert_eq!(wait_event(&client), Event::ManualRequired);
        company.mode.store(1, Ordering::SeqCst);
        client.manual().unwrap();
        assert_eq!(wait_event(&client), Event::SignedIn(fixture_user()));
        let before = company.logons.load(Ordering::SeqCst);
        client.logout();
        assert!(client.poll().is_empty());
        client.manual().unwrap();
        assert_eq!(wait_event(&client), Event::SignedIn(fixture_user()));
        assert!(
            company.logons.load(Ordering::SeqCst) > before,
            "Logout must clear the application token cookie"
        );
        drop(client);
        thread.join().unwrap().unwrap();
        let before = company.logons.load(Ordering::SeqCst);
        let (client, thread) = browser_fixture(&company, profile.clone());
        assert_eq!(wait_event(&client), Event::SignedIn(fixture_user()));
        assert!(
            company.logons.load(Ordering::SeqCst) > before,
            "A new browser session must authenticate again when its session cookie has expired"
        );
        drop(client);
        thread.join().unwrap().unwrap();
        let _ = std::fs::remove_dir_all(profile);
    }

    #[test]
    #[ignore = "requires a local SSO script and WebView2"]
    fn sso_browser_rejects_unverified_response_and_ignores_queued_identity_after_logout() {
        let company = MockCompany::start();
        company.mode.store(2, Ordering::SeqCst);
        let profile =
            std::env::temp_dir().join(format!("VncSsoReject-{}", crate::security::random_key()));
        let (client, thread) = browser_fixture(&company, profile.clone());
        assert_eq!(wait_event(&client), Event::ManualRequired);
        drop(client);
        thread.join().unwrap().unwrap();
        let _ = std::fs::remove_dir_all(profile);
        let (commands, _receive) = mpsc::channel();
        let (send, events) = mpsc::channel();
        let client = Client {
            commands,
            events,
            generation: Arc::new(AtomicU64::new(1)),
            lifetime: Arc::new(AtomicU64::new(1)),
        };
        send.send((
            1,
            Event::SignedIn(UserInfo {
                name: "Stale identity".into(),
                credentials: None,
                details: Value::Null,
            }),
        ))
        .unwrap();
        client.logout();
        assert!(client.poll().is_empty());
    }

    #[test]
    #[ignore = "requires a local SSO script and WebView2"]
    fn sso_logout_clears_corporate_httponly_cookie_and_dom_storage_before_immediate_login() {
        let company = MockCompany::start();
        company.mode.store(1, Ordering::SeqCst);
        let profile =
            std::env::temp_dir().join(format!("VncSsoClean-{}", crate::security::random_key()));
        let (client, thread) = browser_fixture(&company, profile.clone());
        assert_eq!(wait_event(&client), Event::SignedIn(fixture_user()));
        let before = company.logons.load(Ordering::SeqCst);
        company.mode.store(0, Ordering::SeqCst);
        client.logout();
        client.manual().unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while company.logons.load(Ordering::SeqCst) == before {
            assert!(
                client.poll().is_empty(),
                "Old credentials must not restore a signed-out identity"
            );
            assert!(
                Instant::now() < deadline,
                "Manual sign-in must resume after cleanup"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        let deadline = Instant::now() + Duration::from_secs(1);
        while Instant::now() < deadline {
            assert!(
                client.poll().is_empty(),
                "Corporate cookies or DOM storage automatically logged in again"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        drop(client);
        thread.join().unwrap().unwrap();
        let _ = std::fs::remove_dir_all(profile);
    }
    #[test]
    fn sso_accepts_only_verified_member_records() {
        for value in [
            json!({}),
            json!({"MemID":"id","MemName":"name"}),
            json!({"SSOToken":"ticket","MemName":"name"}),
            json!({"MemID":"id","SSOToken":"bad;token"}),
        ] {
            assert!(member_name(&value).is_err());
        }
        assert_eq!(
            member_name(&json!({"MemID":"id","MemName":"測試者","SSOToken":"test-ticket"}))
                .unwrap(),
            "測試者"
        );
        assert_eq!(
            member_name(&json!({"MemID":"id","SSOToken":"test-ticket"})).unwrap(),
            "id"
        );
    }
    #[test]
    fn sso_script_origin_requires_https_and_ignores_comment() {
        assert_eq!(
            base_address(
                "//var baseAddr = 'https://test.invalid';\n var baseAddr = 'https://sso.example';"
            )
            .unwrap(),
            "https://sso.example"
        );
        for text in [
            "",
            "var baseAddr = 'http://sso.example';",
            "var baseAddr = 'https://sso.example/path';",
            "var baseAddr = 'https://user@sso.example';",
        ] {
            assert!(base_address(text).is_err());
        }
    }
}
