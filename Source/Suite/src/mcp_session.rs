use serde::Serialize;
use std::{
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{
        ERROR_IO_PENDING, ERROR_PIPE_BUSY, GENERIC_READ, GENERIC_WRITE, HANDLE, HWND,
        INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
    },
    Storage::FileSystem::{CreateFileW, ReadFile, WriteFile, FILE_FLAG_OVERLAPPED, OPEN_EXISTING},
    System::{
        Pipes::{GetNamedPipeServerProcessId, WaitNamedPipeW},
        Threading::{CreateEventW, WaitForSingleObject},
        IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
    },
    UI::WindowsAndMessaging::{
        EnumWindows, GetClassNameW, GetPropW, GetWindowTextW, GetWindowThreadProcessId,
    },
};

const TIMEOUT: Duration = Duration::from_secs(8);
const MAX_PNG: u32 = 16 * 1024 * 1024;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

#[derive(Serialize)]
pub struct Session {
    pub id: String,
    title: String,
    #[serde(skip)]
    pid: u32,
}

pub fn sessions() -> Vec<Session> {
    unsafe extern "system" fn visit(window: HWND, context: isize) -> i32 {
        let prop = wide("VncSuite.Mcp.1");
        let grant = GetPropW(window, prop.as_ptr()) as usize;
        if grant == 0 {
            return 1;
        }
        let mut class = [0; 64];
        let len = GetClassNameW(window, class.as_mut_ptr(), class.len() as i32);
        if len <= 0 || String::from_utf16_lossy(&class[..len as usize]) != "VNCMDI_Window" {
            return 1;
        }
        let mut title = [0; 512];
        let len = GetWindowTextW(window, title.as_mut_ptr(), title.len() as i32).max(0);
        let mut pid = 0;
        GetWindowThreadProcessId(window, &mut pid);
        if pid != 0 {
            let sessions = &mut *(context as *mut Vec<Session>);
            sessions.push(Session {
                id: format!("{pid}-{:x}-{grant:x}", window as usize),
                title: String::from_utf16_lossy(&title[..len as usize]),
                pid,
            });
        }
        1
    }
    let mut found = Vec::new();
    unsafe { EnumWindows(Some(visit), (&mut found as *mut Vec<Session>) as isize) };
    found
}

pub struct Request {
    pub fields: [u32; 8],
    text: Vec<u16>,
}

impl Request {
    pub fn new(action: u32) -> Self {
        let mut fields = [0; 8];
        fields[0] = action;
        Self {
            fields,
            text: Vec::new(),
        }
    }

    pub fn add_text(&mut self, value: &str, max: usize) -> Result<(), String> {
        if value.is_empty() || value.encode_utf16().count() > max ||
            value.chars().any(|c| c.is_control() || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')) {
            return Err(format!("Text must be one visible line, up to {max} UTF-16 units."));
        }
        let encoded = wide(value);
        if self.text.len() + encoded.len() > 1024 {
            return Err("Text is too long for the Viewer request.".into());
        }
        self.text.extend(encoded);
        Ok(())
    }

    fn encode(&self) -> [u8; 2080] {
        let mut bytes = [0; 2080];
        for (n, field) in self.fields.iter().enumerate() {
            bytes[n * 4..n * 4 + 4].copy_from_slice(&field.to_le_bytes());
        }
        for (n, unit) in self.text.iter().enumerate() {
            bytes[32 + n * 2..34 + n * 2].copy_from_slice(&unit.to_le_bytes());
        }
        bytes
    }
}

pub struct Reply {
    pub status: u32,
    pub frame: u32,
    pub width: u32,
    pub height: u32,
    pub remote_width: u32,
    pub remote_height: u32,
    pub png: Vec<u8>,
}

fn connect(session: &Session, deadline: Instant) -> io::Result<OwnedHandle> {
    let pipe = wide(&format!(r"\\.\pipe\VncSuiteMcp-{}", session.id));
    loop {
        let handle = unsafe {
            CreateFileW(
                pipe.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                null_mut(),
            )
        };
        if handle != INVALID_HANDLE_VALUE {
            let owned = unsafe { OwnedHandle::from_raw_handle(handle) };
            let mut actual_pid = 0;
            if unsafe { GetNamedPipeServerProcessId(handle, &mut actual_pid) } == 0
                || actual_pid != session.pid
            {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "Viewer process changed",
                ));
            }
            return Ok(owned);
        }
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(ERROR_PIPE_BUSY as i32) {
            return Err(error);
        }
        let remaining = deadline
            .saturating_duration_since(Instant::now())
            .as_millis() as u32;
        if remaining == 0 || unsafe { WaitNamedPipeW(pipe.as_ptr(), remaining) } == 0 {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "Viewer pipe busy"));
        }
    }
}

fn transfer(handle: HANDLE, data: &mut [u8], write: bool, deadline: Instant) -> io::Result<usize> {
    let event = unsafe { CreateEventW(null(), 1, 0, null()) };
    if event.is_null() {
        return Err(io::Error::last_os_error());
    }
    let _event = unsafe { OwnedHandle::from_raw_handle(event) };
    let mut over = OVERLAPPED {
        hEvent: event,
        ..unsafe { std::mem::zeroed() }
    };
    let mut count = 0;
    let len = data.len() as u32;
    let done = unsafe {
        if write {
            WriteFile(handle, data.as_ptr(), len, &mut count, &mut over)
        } else {
            ReadFile(handle, data.as_mut_ptr(), len, &mut count, &mut over)
        }
    };
    if done != 0 {
        return Ok(count as usize);
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() != Some(ERROR_IO_PENDING as i32) {
        return Err(error);
    }
    let remaining = deadline
        .saturating_duration_since(Instant::now())
        .as_millis() as u32;
    unsafe {
        if WaitForSingleObject(event, remaining) != WAIT_OBJECT_0 {
            CancelIoEx(handle, &over);
            GetOverlappedResult(handle, &over, &mut count, 1);
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Viewer reply timed out",
            ));
        }
        if GetOverlappedResult(handle, &over, &mut count, 0) == 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(count as usize)
}

fn receive(handle: HANDLE, mut data: &mut [u8], deadline: Instant) -> io::Result<()> {
    while !data.is_empty() {
        let n = transfer(handle, data, false, deadline)?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        data = &mut data[n..];
    }
    Ok(())
}

pub fn request(session: &Session, request: Request) -> io::Result<Reply> {
    let deadline = Instant::now() + TIMEOUT;
    let pipe = connect(session, deadline)?;
    let handle = pipe.as_raw_handle();
    let mut bytes = request.encode();
    if transfer(handle, &mut bytes, true, deadline)? != bytes.len() {
        return Err(io::ErrorKind::WriteZero.into());
    }
    let mut header = [0; 28];
    receive(handle, &mut header, deadline)?;
    let field = |n: usize| u32::from_le_bytes(header[n * 4..(n + 1) * 4].try_into().unwrap());
    let len = field(6);
    if len > MAX_PNG || (len != 0 && request.fields[0] != 2) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut png = vec![0; len as usize];
    receive(handle, &mut png, deadline)?;
    Ok(Reply {
        status: field(0),
        frame: field(1),
        width: field(2),
        height: field(3),
        remote_width: field(4),
        remote_height: field(5),
        png,
    })
}
