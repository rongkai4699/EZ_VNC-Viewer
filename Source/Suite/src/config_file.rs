use crate::app::wide;
use serde_json::Value;
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::Storage::FileSystem::MoveFileW;

pub type InitialConfig = fn() -> Result<Value, String>;

fn parse(text: &str) -> Result<Value, String> {
    serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|error| error.to_string())
}

pub fn read_json(path: &Path) -> Result<Value, String> {
    let text = fs::read_to_string(path).map_err(|error| file_error(path, error))?;
    parse(&text)
}

fn file_error(path: &Path, error: io::Error) -> String {
    format!("{}: {error}", path.display())
}

pub fn load(path: &Path, initializer: Option<InitialConfig>) -> Result<Value, String> {
    match fs::read_to_string(path) {
        Ok(text) => parse(&text),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let init = initializer.ok_or_else(|| file_error(path, error))?;
            let config = init()?;
            let mut data = serde_json::to_vec_pretty(&config).map_err(|error| error.to_string())?;
            data.push(b'\n');
            create(path, &data).map_err(|error| file_error(path, error))?;
            // A concurrent launch or installer may have created the file first.
            read_json(path)
        }
        Err(error) => Err(file_error(path, error)),
    }
}

fn create(path: &Path, data: &[u8]) -> io::Result<()> {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let sequence = NEXT_TEMP.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temp = path.with_file_name(format!(
        ".config-init-{}-{nonce}-{sequence}.tmp",
        std::process::id()
    ));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let written = file.write_all(data).and_then(|_| file.sync_all());
    drop(file);
    let result = written.and_then(|_| {
        // MoveFileW publishes the complete file in place and never replaces a destination.
        if unsafe { MoveFileW(wide(&temp).as_ptr(), wide(path).as_ptr()) } != 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if error.kind() == io::ErrorKind::AlreadyExists {
            Ok(())
        } else {
            Err(error)
        }
    });
    if result.is_err() || temp.exists() {
        let _ = fs::remove_file(&temp);
    }
    result
}

static NEXT_TEMP: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::atomic::Ordering, thread};

    fn initial() -> Result<Value, String> {
        let number = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        Ok(serde_json::json!({"Default": number}))
    }

    #[test]
    fn missing_config_is_created_once_and_existing_contents_are_preserved() {
        let directory = std::env::temp_dir().join(format!(
            "vnc-first-run-test-{}-{}",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&directory).unwrap();
        let path = directory.join("config.json");
        assert!(load(&path, None).is_err());
        assert!(!path.exists());
        let first = thread::scope(|scope| {
            let first = scope.spawn(|| load(&path, Some(initial)).unwrap());
            let next = scope.spawn(|| load(&path, Some(initial)).unwrap());
            let result = first.join().unwrap();
            assert_eq!(result, next.join().unwrap());
            result
        });
        assert_eq!(read_json(&path).unwrap(), first);
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 1);
        let custom = b"{\"Existing\":true}\r\n";
        fs::write(&path, custom).unwrap();
        assert_eq!(load(&path, Some(initial)).unwrap()["Existing"], true);
        assert_eq!(fs::read(&path).unwrap(), custom);
        fs::write(&path, b"invalid json").unwrap();
        assert!(load(&path, Some(initial)).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"invalid json");
        fs::remove_file(path).unwrap();
        fs::remove_dir(directory).unwrap();
    }
}
