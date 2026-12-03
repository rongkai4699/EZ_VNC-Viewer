use serde::{Deserialize, Serialize};
use std::{
    fs,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::Foundation::GetLastError;

pub fn is_ad_viewer() -> bool {
    env!("CARGO_BIN_NAME") == "VncADViewer"
}

pub fn wide(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(Some(0)).collect()
}
pub fn win_error(context: &str) -> String {
    let code = unsafe { GetLastError() };
    format!(
        "{context}: {} (Win32 {code})",
        std::io::Error::from_raw_os_error(code as i32)
    )
}
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
pub fn read_json(path: &Path) -> Result<serde_json::Value, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| e.to_string())
}
#[derive(Clone, Debug)]
pub struct AppSpec {
    pub dir: PathBuf,
    pub exe: PathBuf,
    pub role: String,
    pub name: String,
    pub title: String,
    pub custom_name: bool,
    pub config: serde_json::Value,
}
impl AppSpec {
    pub fn load(args: &[String]) -> Result<Self, String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let dir = exe
            .parent()
            .ok_or("Missing executable directory")?
            .to_path_buf();
        let config = read_json(&dir.join("config.json"))?;
        let role = config["Role"]
            .as_str()
            .ok_or("config.json 缺少 Role")?
            .to_string();
        let (name, title) = match role.as_str() {
            "S" => ("VncServerAudio", "VNC123-Server"),
            "V" => ("VncViewerUnused", "VNC123-Viewer"),

            _ => return Err("Role must be S (Server) or V (Viewer)".into()),
        };
        let custom = args
            .iter()
            .position(|s| s == "--service-name")
            .map(|i| args.get(i + 1).cloned().ok_or("Missing service name"))
            .transpose()?;
        let service_name = custom.clone().unwrap_or_else(|| name.into());
        if service_name.is_empty()
            || service_name.len() > 120
            || !service_name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            return Err("Invalid service name".into());
        }
        Ok(Self {
            dir,
            exe,
            role,
            name: service_name,
            title: title.into(),
            custom_name: custom.is_some(),
            config,
        })
    }
    pub fn command(&self) -> String {
        if self.role == "D" {
            return format!("\"{}\" -service", self.exe.display());
        }
        let extra = if self.custom_name {
            format!(" --service-name {}", self.name)
        } else {
            String::new()
        };
        format!("\"{}\" --service{extra}", self.exe.display())
    }
    pub fn operation_file(&self, id: &str) -> PathBuf {
        self.dir.join("Logs/Operations").join(format!("{id}.json"))
    }
    pub fn port(&self, key: &str, default: u16) -> Result<u16, String> {
        let n = self.config[key].as_u64().unwrap_or(default as u64);
        u16::try_from(n)
            .ok()
            .filter(|n| *n > 0)
            .ok_or_else(|| format!("Invalid {key}"))
    }
    pub fn validate_files(&self) -> Result<(), String> {
        let file = match self.role.as_str() {
            "S" => self.dir.join("Core/winvnc.exe"),
            "V" => self.dir.join("Core/vncviewer.exe"),
            "D" => self.exe.clone(),
            _ => return Err("Unknown role".into()),
        };
        if !file.is_file() {
            return Err(format!("Missing {}", file.display()));
        }
        Ok(())
    }
    pub fn repeater_ports(&self) -> Result<(u16, u16), String> {
        let data = fs::read(self.dir.join("Repeater/settings2.txt")).map_err(|e| e.to_string())?;
        if data.len() < 3176 {
            return Err("Repeater/settings2.txt 格式錯誤".into());
        }
        let a = u32::from_le_bytes(data[0..4].try_into().unwrap());
        let http = u32::from_le_bytes(data[3168..3172].try_into().unwrap());
        if a == 0 || a > 65535 || http == 0 || http > 65535 {
            return Err("Repeater 埠設定錯誤".into());
        }
        Ok((a as u16, http as u16))
    }
    pub fn log(&self, message: &str) {
        let line = format!("[{}] {}\n", now(), message);
        let _ = crate::logging::append_service(&self.dir.join("Logs/service.log"), line.as_bytes());
    }
    pub fn save_runtime(&self, state: &str, message: &str, children: Vec<ChildStatus>) {
        let value = RuntimeStatus {
            state: state.into(),
            message: message.into(),
            updated: now(),
            service_pid: std::process::id(),
            children,
        };
        let _ = fs::create_dir_all(self.dir.join("Logs"));
        if let Ok(data) = serde_json::to_vec_pretty(&value) {
            let tmp = self
                .dir
                .join(format!("Logs/runtime.{}.tmp", std::process::id()));
            if fs::write(&tmp, data).is_ok() {
                let _ = fs::rename(tmp, self.dir.join("Logs/runtime.json"));
            }
        }
    }
}
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ActionResult {
    pub ok: bool,
    pub message: String,
}
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ChildStatus {
    pub name: String,
    pub pid: u32,
    pub running: bool,
}
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct RuntimeStatus {
    pub state: String,
    pub message: String,
    pub updated: u64,
    pub service_pid: u32,
    pub children: Vec<ChildStatus>,
}
