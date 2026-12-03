use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    os::windows::io::AsRawHandle,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{Foundation::*, Storage::FileSystem::*, System::IO::OVERLAPPED};
pub const MAX_BYTES: u64 = 5 * 1024 * 1024;
pub const MAX_FILES: usize = 5;

pub struct RollingLog {
    path: PathBuf,
    file: Option<File>,
    size: u64,
    max: u64,
    count: usize,
}
impl RollingLog {
    pub fn new(path: &Path) -> io::Result<Self> {
        Self::with_limits(path, MAX_BYTES, MAX_FILES)
    }
    pub fn with_limits(path: &Path, max: u64, count: usize) -> io::Result<Self> {
        if max == 0 || count == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid log limits",
            ));
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
            let prefix = format!("{}.", path.file_name().unwrap().to_string_lossy());
            for entry in fs::read_dir(parent)? {
                let entry = entry?;
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if let Some(suffix) = name.strip_prefix(&prefix) {
                    if let Ok(index) = suffix.parse::<usize>() {
                        if index == 0 || index >= count {
                            fs::remove_file(entry.path())?;
                        }
                    }
                }
            }
        }
        for index in 0..count {
            let candidate = if index == 0 {
                path.to_owned()
            } else {
                backup(path, index)
            };
            trim_oversized(&candidate, max)?;
        }
        let file = OpenOptions::new().create(true).append(true).open(path)?;
        let size = file.metadata()?.len();
        Ok(Self {
            path: path.to_owned(),
            file: Some(file),
            size,
            max,
            count,
        })
    }
    fn rotate(&mut self) -> io::Result<()> {
        self.file.take();
        if self.count > 1 {
            let oldest = backup(&self.path, self.count - 1);
            if oldest.exists() {
                fs::remove_file(oldest)?;
            }
            for index in (1..self.count - 1).rev() {
                let old = backup(&self.path, index);
                if old.exists() {
                    fs::rename(old, backup(&self.path, index + 1))?;
                }
            }
            if self.path.exists() {
                fs::rename(&self.path, backup(&self.path, 1))?;
            }
        }
        self.file = Some(
            OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&self.path)?,
        );
        self.size = 0;
        Ok(())
    }
    pub fn write_all(&mut self, mut bytes: &[u8]) -> io::Result<()> {
        while !bytes.is_empty() {
            if self.size >= self.max {
                self.rotate()?;
            }
            let length = bytes.len().min((self.max - self.size) as usize);
            self.file
                .as_mut()
                .ok_or_else(|| io::Error::other("Log file unavailable"))?
                .write_all(&bytes[..length])?;
            self.size += length as u64;
            bytes = &bytes[length..];
        }
        Ok(())
    }
}
fn backup(path: &Path, index: usize) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(format!(".{index}"));
    PathBuf::from(name)
}
fn trim_oversized(path: &Path, max: u64) -> io::Result<()> {
    let length = match fs::metadata(path) {
        Ok(m) => m.len(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    if length > max {
        let mut file = File::open(path)?;
        file.seek(SeekFrom::End(-(max as i64)))?;
        let mut tail = Vec::with_capacity(max as usize);
        file.read_to_end(&mut tail)?;
        drop(file);
        let mut output = OpenOptions::new().write(true).truncate(true).open(path)?;
        output.write_all(&tail)?;
    }
    Ok(())
}
struct Lock {
    file: File,
    overlap: OVERLAPPED,
}
impl Lock {
    fn acquire(path: &Path) -> io::Result<Self> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path)?;
        let mut overlap = unsafe { std::mem::zeroed() };
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if unsafe {
                LockFileEx(
                    file.as_raw_handle() as HANDLE,
                    LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY,
                    0,
                    1,
                    0,
                    &mut overlap,
                )
            } != 0
            {
                return Ok(Self { file, overlap });
            }
            let e = io::Error::last_os_error();
            if !matches!(e.raw_os_error(), Some(32 | 33)) || Instant::now() > deadline {
                return Err(e);
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}
impl Drop for Lock {
    fn drop(&mut self) {
        unsafe {
            UnlockFileEx(
                self.file.as_raw_handle() as HANDLE,
                0,
                1,
                0,
                &mut self.overlap,
            );
        }
    }
}
pub fn append_service(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut lock_path = path.as_os_str().to_os_string();
    lock_path.push(".lock");
    let _lock = Lock::acquire(Path::new(&lock_path))?;
    let mut log = RollingLog::new(path)?;
    log.write_all(bytes)
}
pub fn collect(mut pipe: File, path: PathBuf, spec: crate::app::AppSpec) {
    let mut warned = false;
    let mut log = match RollingLog::new(&path) {
        Ok(log) => Some(log),
        Err(error) => {
            spec.log(&format!(
                "Log initialization failed for {}: {error}",
                path.display()
            ));
            warned = true;
            None
        }
    };
    let mut buffer = [0u8; 8192];
    loop {
        let size = match pipe.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        let result = (|| -> io::Result<()> {
            if log.is_none() {
                log = Some(RollingLog::new(&path)?);
            }
            log.as_mut().unwrap().write_all(&buffer[..size])
        })();
        if let Err(error) = result {
            log = None;
            if !warned {
                spec.log(&format!(
                    "Log write failed for {}: {error}; output pipe remains drained",
                    path.display()
                ));
                warned = true;
            }
        } else {
            warned = false;
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn directory() -> PathBuf {
        static NEXT_DIRECTORY: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let sequence = NEXT_DIRECTORY.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!(
            "vnc-log-test-{}-{nonce}-{sequence}",
            std::process::id()
        ));
        fs::create_dir(&p).unwrap();
        p
    }
    #[test]
    fn running_writer_keeps_only_newest_bounded_bytes() {
        let dir = directory();
        let path = dir.join("test.log");
        let payload = (0..1024).map(|n| (n % 251) as u8).collect::<Vec<_>>();
        let mut log = RollingLog::with_limits(&path, 64, 3).unwrap();
        for part in payload.chunks(13) {
            log.write_all(part).unwrap();
        }
        drop(log);
        let mut actual = Vec::new();
        for i in (1..3).rev() {
            let p = backup(&path, i);
            assert!(fs::metadata(&p).unwrap().len() <= 64);
            actual.extend(fs::read(p).unwrap());
        }
        actual.extend(fs::read(&path).unwrap());
        assert_eq!(actual, &payload[payload.len() - 192..]);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 3);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn existing_oversized_files_and_excess_backups_are_bounded() {
        let dir = directory();
        let path = dir.join("test.log");
        fs::write(&path, vec![b'a'; 500]).unwrap();
        fs::write(backup(&path, 1), vec![b'b'; 300]).unwrap();
        fs::write(backup(&path, 99), b"old").unwrap();
        let mut log = RollingLog::with_limits(&path, 64, 3).unwrap();
        log.write_all(b"new").unwrap();
        drop(log);
        assert!(!backup(&path, 99).exists());
        for file in fs::read_dir(&dir).unwrap() {
            assert!(file.unwrap().metadata().unwrap().len() <= 64);
        }
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn concurrent_service_writers_preserve_complete_messages() {
        let dir = directory();
        let path = dir.join("service.log");
        let workers = (0..4)
            .map(|thread| {
                let p = path.clone();
                std::thread::spawn(move || {
                    for n in 0..30 {
                        append_service(&p, format!("{thread}:{n}\n").as_bytes()).unwrap();
                    }
                })
            })
            .collect::<Vec<_>>();
        for worker in workers {
            worker.join().unwrap();
        }
        let text = fs::read_to_string(&path).unwrap();
        let lines = text.lines().collect::<std::collections::HashSet<_>>();
        assert_eq!(lines.len(), 120);
        fs::remove_dir_all(dir).unwrap();
    }
}
#[cfg(test)]
mod pipe_tests {
    use super::*;
    use std::os::windows::io::FromRawHandle;
    fn fixture() -> (PathBuf, crate::app::AppSpec) {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("vnc-pipe-log-test-{}-{nonce}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let spec = crate::app::AppSpec {
            dir: dir.clone(),
            exe: dir.join("Start.exe"),
            role: "A".into(),
            name: "Test".into(),
            title: "Test".into(),
            custom_name: true,
            config: serde_json::json!({}),
        };
        (dir, spec)
    }
    fn pipe() -> (File, File) {
        unsafe {
            let mut read = std::ptr::null_mut();
            let mut write = std::ptr::null_mut();
            assert_ne!(
                windows_sys::Win32::System::Pipes::CreatePipe(
                    &mut read,
                    &mut write,
                    std::ptr::null(),
                    0
                ),
                0
            );
            (File::from_raw_handle(read), File::from_raw_handle(write))
        }
    }
    #[test]
    fn pipe_output_rotates_while_the_producer_keeps_writing() {
        let (dir, spec) = fixture();
        let path = dir.join("VncTunnel.log");
        let (read, mut write) = pipe();
        let size = (MAX_BYTES * 2 + 123) as usize;
        let expected = (0..size).map(|n| (n % 251) as u8).collect::<Vec<_>>();
        let output = expected.clone();
        let producer = thread::spawn(move || {
            for chunk in output.chunks(3333) {
                write.write_all(chunk).unwrap();
            }
        });
        collect(read, path.clone(), spec);
        producer.join().unwrap();
        let mut actual = fs::read(backup(&path, 2)).unwrap();
        actual.extend(fs::read(backup(&path, 1)).unwrap());
        actual.extend(fs::read(&path).unwrap());
        assert_eq!(actual, expected);
        for i in 0..3 {
            assert!(
                fs::metadata(if i == 0 {
                    path.clone()
                } else {
                    backup(&path, i)
                })
                .unwrap()
                .len()
                    <= MAX_BYTES
            );
        }
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn log_file_failure_still_drains_the_output_pipe() {
        let (dir, spec) = fixture();
        let path = dir.join("blocked.log");
        fs::create_dir(&path).unwrap();
        let (read, mut write) = pipe();
        let producer = thread::spawn(move || write.write_all(&vec![b'x'; 65536]).unwrap());
        collect(read, path, spec);
        producer.join().unwrap();
        assert!(dir.join("Logs/service.log").exists());
        fs::remove_dir_all(dir).unwrap();
    }
}
