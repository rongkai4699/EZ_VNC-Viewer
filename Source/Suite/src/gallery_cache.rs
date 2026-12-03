use crate::{book::Entry, thumbnails};
use std::{
    collections::HashMap,
    fs,
    io::Read,
    path::PathBuf,
    sync::{mpsc, Arc, Mutex},
    thread,
    time::{Duration, SystemTime},
};
pub const LIMIT: usize = 128;
#[derive(Clone)]
pub struct Image {
    pub revision: u64,
    pub bytes: Option<Arc<Vec<u8>>>,
}
#[derive(Clone, PartialEq, Eq)]
struct Request {
    key: String,
    path: PathBuf,
}
enum Command {
    Wake,
    Stop,
}
pub struct Cache {
    dir: PathBuf,
    requests: Arc<Mutex<Vec<Request>>>,
    images: Arc<Mutex<HashMap<String, Image>>>,
    commands: mpsc::Sender<Command>,
}
impl Cache {
    pub fn new(dir: PathBuf) -> Self {
        Self::new_using(dir, |path| {
            let size = 54 + (thumbnails::WIDTH * thumbnails::HEIGHT * 4) as usize;
            let file = fs::File::open(path).ok()?;
            let mut bytes = Vec::with_capacity(size);
            file.take((size + 1) as u64).read_to_end(&mut bytes).ok()?;
            Some(bytes)
        })
    }
    fn new_using(
        dir: PathBuf,
        mut read: impl FnMut(&std::path::Path) -> Option<Vec<u8>> + Send + 'static,
    ) -> Self {
        let requests = Arc::new(Mutex::new(Vec::<Request>::new()));
        let input = requests.clone();
        let images = Arc::new(Mutex::new(HashMap::<String, Image>::new()));
        let output = images.clone();
        let (commands, signal) = mpsc::channel();
        thread::spawn(move || {
            let mut stamps = HashMap::<String, Option<(u64, Option<SystemTime>)>>::new();
            let mut revision = 0;
            loop {
                let requests = input.lock().unwrap().clone();
                stamps.retain(|key, _| requests.iter().any(|r| &r.key == key));
                output
                    .lock()
                    .unwrap()
                    .retain(|key, _| requests.iter().any(|r| &r.key == key));
                for request in requests {
                    let stamp = fs::metadata(&request.path)
                        .ok()
                        .map(|meta| (meta.len(), meta.modified().ok()));
                    if stamps.get(&request.key) == Some(&stamp) {
                        continue;
                    }
                    let bytes = read(&request.path).map(Arc::new);
                    if stamp.is_some() && bytes.is_none() {
                        continue;
                    }
                    let mut output = output.lock().unwrap();
                    if output
                        .get(&request.key)
                        .is_none_or(|old| old.bytes != bytes)
                    {
                        revision += 1;
                        output.insert(request.key.clone(), Image { revision, bytes });
                    }
                    stamps.insert(request.key, stamp);
                }
                match signal.recv_timeout(Duration::from_millis(500)) {
                    Ok(Command::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    _ => {}
                }
            }
        });
        Self {
            dir,
            requests,
            images,
            commands,
        }
    }
    pub fn request(&self, entries: impl IntoIterator<Item = Entry>) {
        let requests = entries
            .into_iter()
            .take(LIMIT)
            .map(|entry| Request {
                key: thumbnails::key(&entry),
                path: thumbnails::path(&self.dir, &entry),
            })
            .collect::<Vec<_>>();
        let mut current = self.requests.lock().unwrap();
        if *current != requests {
            *current = requests;
            drop(current);
            let _ = self.commands.send(Command::Wake);
        }
    }
    pub fn get(&self, entry: &Entry) -> Option<Image> {
        self.images
            .lock()
            .unwrap()
            .get(&thumbnails::key(entry))
            .cloned()
    }
}
impl Drop for Cache {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Stop);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;
    #[test]
    fn slow_thumbnail_io_never_holds_ui_cache_lock_or_blocks_close() {
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let cache = Cache::new_using(std::env::temp_dir(), move |_| {
            entered_tx.send(()).unwrap();
            release_rx.recv().unwrap();
            None
        });
        let entry = Entry {
            id: "slow".into(),
            ..Entry::default()
        };
        cache.request([entry.clone()]);
        entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let started = Instant::now();
        assert!(cache.get(&entry).is_none());
        drop(cache);
        assert!(started.elapsed() < Duration::from_millis(200));
        release_tx.send(()).unwrap();
    }
}
