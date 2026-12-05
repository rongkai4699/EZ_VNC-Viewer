use crate::{app::*, audio, book, rfb, security};
use crate::viewer_launch::{Event, Reporter, Stage};
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    os::windows::process::CommandExt,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    time::Duration,
};
pub fn run(spec: AppSpec, id: &str, probe: bool, progress: &Reporter) -> Result<(), String> {
    let entry = book::read(&spec.dir)?
        .entries
        .into_iter()
        .find(|e| e.id == id)
        .ok_or("Connection no longer exists")?;
    run_entry(spec, entry, probe, true, progress)
}
pub fn run_direct(spec: AppSpec, host: &str, port: u16, progress: &Reporter) -> Result<(), String> {
    let entry = crate::quick_connect::direct_entry(host, port)?;
    run_entry(spec, entry, false, false, progress)
}
fn run_entry(
    spec: AppSpec,
    entry: book::Entry,
    probe: bool,
    persist: bool,
    progress: &Reporter,
) -> Result<(), String> {
    let native_probe = std::env::args().any(|arg| arg == "--native-probe");
    let upload_probe = native_probe && std::env::args().any(|arg| arg == "--native-upload-probe");
    entry.validate()?;
    if is_ad_viewer() {
        crate::ad_access::validate_route(&entry)?;
    }
    let mut instance = if probe {
        None
    } else {
        let owner = if is_ad_viewer() && !entry.proxy_host.is_empty() {
            crate::single_instance::ad_session(&entry, crate::ad_access::current_id()?)?
        } else {
            crate::single_instance::session(&entry)?
        };
        let Some(owner) = owner else {
            spec.log("Existing Viewer activated; duplicate session skipped");
            progress.send(Event::ExistingSession);
            return Ok(());
        };
        Some(owner)
    };
    progress.send(Event::Step(Stage::PrepareConnection));
    // Authorize before showing the native Viewer, and reuse that exact socket.
    let mut prepared = if is_ad_viewer() && !entry.proxy_host.is_empty() {
        Some(audio::connect(&entry, entry.port)?)
    } else {
        None
    };
    let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let stop = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel();
    let (s, e, p) = (stop.clone(), entry.clone(), spec.clone());
    let bridge_progress = progress.clone();
    let bridge = std::thread::spawn(move || {
        while !s.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((local, _)) => {
                    // The core connects to this private listener when it starts its RFB session.
                    bridge_progress.send(Event::Connecting);
                    let mut target = e.clone();
                    if let Ok(book) = book::read(&p.dir) {
                        if let Some(saved) = book.entries.iter().find(|item| {
                            item.id == e.id
                                && item.host == e.host
                                && item.port == e.port
                                && item.proxy_host == e.proxy_host
                                && item.proxy_port == e.proxy_port
                        }) {
                            target.server_pin = saved.server_pin.clone();
                        }
                    }
                    let result = if let Some(remote) = prepared.take() {
                        rfb::bridge_connected(local, remote, &target, s.clone(), tx.clone())
                    } else {
                        rfb::bridge(local, &target, s.clone(), tx.clone())
                    };
                    if let Err(ref error) = result {
                        p.log(&format!("VNC session transport: {error}"));
                    }
                    // Keep listening while the native Viewer retries a password
                    // or reconnects. Closing its window sets the stop flag.
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(20))
                }
                Err(error) => return Err(error.to_string()),
            }
        }
        Ok(())
    });
    if probe {
        let outcome = probe_session(&spec, &entry, port, rx, stop.clone());
        stop.store(true, Ordering::SeqCst);
        let _ = bridge.join();
        return outcome;
    }
    // Feed the core's clear-password input for every saved credential. RSA-AES
    // and several other authentication paths ignore .vnc encrypted passwords.
    let capture = crate::thumbnails::Capture::create(entry.low_bandwidth)?;
    if entry.proxy_host.is_empty() {
        let endpoint = crate::single_instance::endpoint(&entry);
        capture.set_credential_host(&format!("VncDesktopSuite.{endpoint}"))?;
    }
    let success_report = if persist {
        None
    } else {
        Some(capture.enable_success_report()?)
    };
    let mut command = std::process::Command::new(spec.dir.join("Core/vncviewer.exe"));
    // Keep the manager's SSO and launch-progress pipes out of the native core.
    let null = std::process::Stdio::null;
    command.stdin(null()).stdout(null()).stderr(null());
    command.arg("-config").arg(&capture.options);
    command.args([
        "-connect",
        &format!("127.0.0.1::{port}"),
        "-autoscaling",
        "-directx",
    ]);
    command.creation_flags(0x08000000);
    if !entry.password.is_empty() {
        command.args(["-password", &entry.password]);
    }
    if native_probe {
        if std::env::args().any(|arg| arg == "--native-fullscreen-probe") {
            command.arg("-fullscreen");
        }
        // Integration fixture: use only dummy files beside this test runtime.
        // Exercises the real native file-transfer dialog, including its UI gate.
        if upload_probe {
            command
                .arg("-uploadlocal")
                .arg(spec.dir.join("Data").join("native-upload-source.bin"))
                .arg("-uploadremote")
                .arg(
                    spec.dir
                        .join("Data")
                        .join("NativeUploadReceived")
                        .join("native-upload-source.bin"),
                );
        }
        if entry.password.is_empty() {
            let file = spec.dir.join("Data/probe-password.dat");
            let password = zeroize::Zeroizing::new(security::unprotect(
                &std::fs::read(&file).map_err(|e| e.to_string())?,
            )?);
            let _ = std::fs::remove_file(file);
            command.args([
                "-password",
                std::str::from_utf8(&password).map_err(|e| e.to_string())?,
            ]);
        }
        std::fs::create_dir_all(spec.dir.join("Logs")).map_err(|e| e.to_string())?;
        command
            .args([
                "-viewonly",
                "-disableclipboard",
                "-nostatus",
                "-notoolbar",
                "-nohotkeys",
                "-loglevel",
                "10",
                "-logfile",
            ])
            .arg(spec.dir.join("Logs/native-probe.log"));
    }
    spec.log(if entry.password.is_empty() {
        "Starting native Viewer; saved password absent"
    } else {
        "Starting native Viewer; saved password supplied"
    });
    progress.send(Event::Step(Stage::OpenViewer));
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => {
            stop.store(true, Ordering::SeqCst);
            let _ = bridge.join();
            return Err(e.to_string());
        }
    };
    progress.send(Event::Step(Stage::WaitForViewer));
    if let Some(owner) = instance.as_mut() {
        owner.watch_process(child.id());
    }
    let (preview_spec, preview_entry, preview_stop, preview_pid) =
        (spec.clone(), entry.clone(), stop.clone(), child.id());
    let preview_worker = std::thread::spawn(move || {
        if let Some(report) = success_report {
            loop {
                match crate::connection_success::read_password(&report) {
                    Ok(Some(password)) => {
                        match crate::connection_success::save_profile(
                            &preview_spec.dir,
                            &preview_entry,
                            &password,
                        ) {
                            Ok(saved) => {
                                let _ = std::fs::remove_file(&report);
                                preview_spec.log("Authenticated direct-IP desktop saved to Home");
                                capture.run(preview_spec, saved, preview_pid, preview_stop);
                                return;
                            }
                            Err(error) => {
                                preview_spec.log(&format!("Auto-save failed: {error}"));
                                while !preview_stop.load(Ordering::Relaxed) {
                                    std::thread::sleep(Duration::from_millis(100));
                                }
                                return;
                            }
                        }
                    }
                    Ok(None) => {}
                    Err(error) => {
                        preview_spec.log(&format!("Auto-save unavailable: {error}"));
                        while !preview_stop.load(Ordering::Relaxed) {
                            std::thread::sleep(Duration::from_millis(100));
                        }
                        return;
                    }
                }
                if preview_stop.load(Ordering::Relaxed) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        capture.run(preview_spec, preview_entry, preview_pid, preview_stop);
    });
    if persist {
        let _ = book::update(&spec.dir, |book| {
            if let Some(item) = book.entries.iter_mut().find(|e| e.id == entry.id) {
                item.last_connected = now();
            }
            Ok(())
        });
    }
    let (s, p, e) = (stop.clone(), spec.clone(), entry.clone());
    let audio_worker = std::thread::spawn(move || loop {
        let negotiated = loop {
            if s.load(Ordering::Relaxed) {
                return;
            }
            match rx.recv_timeout(Duration::from_millis(200)) {
                Ok(value) => break value,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => return,
            }
        };
        if persist {
            remember(&p, &e, &negotiated);
        }
        let Some(session) = negotiated.audio else {
            p.log("Target has no suite audio; desktop continues");
            continue;
        };
        if e.low_bandwidth {
            p.log("Low-bandwidth mode: audio stream skipped");
            continue;
        }
        p.log("Audio supported; receiving automatically after VNC login");
        if native_probe {
            if std::env::args().any(|arg| arg == "--video-only-probe") {
                p.log("Video-only diagnostic; audio not requested");
                continue;
            }
            let audio_stop = Arc::new(AtomicBool::new(false));
            let flag = audio_stop.clone();
            let mut frames = 0;
            let outcome = audio::receive(&e, &session, audio_stop, |_| {
                frames += 1;
                if frames >= 20 {
                    flag.store(true, Ordering::SeqCst);
                }
            });
            let _ = std::fs::write(
                p.dir.join("Data/native-audio-probe.json"),
                serde_json::to_vec(&serde_json::json!({"frames":frames,"ok":outcome.is_ok()}))
                    .unwrap(),
            );
            if let Err(error) = outcome {
                p.log(&format!("Native probe audio: {error}"));
            }
            continue;
        }
        let (tx, rx) = mpsc::sync_channel(32);
        let (play_stop, play_spec) = (s.clone(), p.clone());
        let playback = std::thread::spawn(move || {
            if let Err(error) = audio::playback(rx, play_stop) {
                play_spec.log(&format!("Audio playback unavailable: {error}"));
            }
        });
        let outcome = audio::receive(&e, &session, s.clone(), |data| {
            let _ = tx.try_send(data);
        });
        if let Err(error) = outcome {
            if !s.load(Ordering::Relaxed) {
                p.log(&format!("Automatic audio ended: {error}"));
            }
        }
        drop(tx);
        let _ = playback.join();
    });
    let result = if native_probe {
        let deadline = std::time::Instant::now()
            + Duration::from_secs(if upload_probe {
                35
            } else if std::env::args().any(|arg| arg == "--native-startup-probe") {
                20
            } else {
                12
            });
        while std::time::Instant::now() < deadline {
            if child.try_wait().map_err(|e| e.to_string())?.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if child.try_wait().map_err(|e| e.to_string())?.is_none() {
            let _ = child.kill();
        }
        child.wait().map_err(|e| e.to_string())
    } else {
        child.wait().map_err(|e| e.to_string())
    };
    stop.store(true, Ordering::SeqCst);
    let _ = preview_worker.join();
    let _ = bridge.join();
    drop(audio_worker);
    result.map(|_| ())
}
fn remember(spec: &AppSpec, entry: &book::Entry, negotiated: &rfb::Negotiated) {
    let _ = book::update(&spec.dir, |book| {
        if let Some(item) = book.entries.iter_mut().find(|p| {
            p.id == entry.id
                && p.host == entry.host
                && p.port == entry.port
                && p.proxy_host == entry.proxy_host
                && p.proxy_port == entry.proxy_port
        }) {
            if !negotiated.pin.is_empty() {
                item.server_pin = negotiated.pin.clone();
            }
            item.audio_supported = Some(negotiated.audio.is_some());
        }
        Ok(())
    });
}
// Test-only client; the password comes from a per-user DPAPI file, never CLI.
fn probe_session(
    spec: &AppSpec,
    entry: &book::Entry,
    port: u16,
    rx: mpsc::Receiver<rfb::Negotiated>,
    stop: Arc<AtomicBool>,
) -> Result<(), String> {
    use des::{
        cipher::{generic_array::GenericArray, BlockEncrypt, KeyInit},
        Des,
    };
    let mut client = TcpStream::connect(("127.0.0.1", port)).map_err(|e| e.to_string())?;
    crate::wire::configure(&client)?;
    let mut hello = [0; 12];
    client.read_exact(&mut hello).map_err(|e| e.to_string())?;
    client
        .write_all(b"RFB 003.008\n")
        .map_err(|e| e.to_string())?;
    let mut count = [0];
    client.read_exact(&mut count).map_err(|e| e.to_string())?;
    let mut types = vec![0; count[0] as usize];
    client.read_exact(&mut types).map_err(|e| e.to_string())?;
    if !types.contains(&2) {
        return Err("Probe requires standard VNCAuth".into());
    }
    client.write_all(&[2]).map_err(|e| e.to_string())?;
    let file = spec.dir.join("Data/probe-password.dat");
    let secret = zeroize::Zeroizing::new(security::unprotect(
        &std::fs::read(&file).map_err(|e| e.to_string())?,
    )?);
    let _ = std::fs::remove_file(file);
    if secret.len() > 8 {
        return Err("Invalid test password".into());
    }
    let mut key = zeroize::Zeroizing::new([0u8; 8]);
    key[..secret.len()].copy_from_slice(&secret);
    for b in key.iter_mut() {
        *b = b.reverse_bits();
    }
    let cipher = Des::new_from_slice(key.as_ref()).unwrap();
    let mut response = [0; 16];
    client
        .read_exact(&mut response)
        .map_err(|e| e.to_string())?;
    for part in response.chunks_exact_mut(8) {
        cipher.encrypt_block(GenericArray::from_mut_slice(part));
    }
    client.write_all(&response).map_err(|e| e.to_string())?;
    let mut result = [0; 4];
    client.read_exact(&mut result).map_err(|e| e.to_string())?;
    if result != [0; 4] {
        return Err("VNC password rejected".into());
    }
    client.write_all(&[1]).map_err(|e| e.to_string())?;
    let mut init = [0; 24];
    client.read_exact(&mut init).map_err(|e| e.to_string())?;
    let length = u32::from_be_bytes(init[20..24].try_into().unwrap()) as usize;
    if length > 1048576 {
        return Err("Invalid desktop name length".into());
    }
    let mut name = vec![0; length];
    client.read_exact(&mut name).map_err(|e| e.to_string())?;
    // Verify desktop data continues through the negotiated relay.
    let width = u16::from_be_bytes(init[..2].try_into().unwrap()).min(160);
    let height = u16::from_be_bytes(init[2..4].try_into().unwrap()).min(120);
    client
        .write_all(&[2, 0, 0, 1, 0, 0, 0, 0])
        .map_err(|e| e.to_string())?;
    let mut request = vec![3, 0, 0, 0, 0, 0];
    request.extend(width.to_be_bytes());
    request.extend(height.to_be_bytes());
    client.write_all(&request).map_err(|e| e.to_string())?;
    let mut update = [0; 4];
    client.read_exact(&mut update).map_err(|e| e.to_string())?;
    if update[0] != 0 {
        return Err("Expected framebuffer update".into());
    }
    let mut pixel_bytes = 0usize;
    for _ in 0..u16::from_be_bytes(update[2..].try_into().unwrap()) {
        let mut rect = [0; 12];
        client.read_exact(&mut rect).map_err(|e| e.to_string())?;
        if rect[8..] != [0; 4] {
            return Err("Expected raw encoding".into());
        }
        let size = u16::from_be_bytes(rect[4..6].try_into().unwrap()) as usize
            * u16::from_be_bytes(rect[6..8].try_into().unwrap()) as usize
            * (init[4] as usize / 8);
        if size > 16 * 1024 * 1024 {
            return Err("Invalid rectangle size".into());
        }
        let mut pixels = vec![0; size];
        client.read_exact(&mut pixels).map_err(|e| e.to_string())?;
        pixel_bytes += size;
    }
    if pixel_bytes == 0 {
        return Err("No framebuffer data".into());
    }
    let negotiated = rx
        .recv_timeout(Duration::from_secs(10))
        .map_err(|e| e.to_string())?;
    remember(spec, entry, &negotiated);
    let (mut count, mut bytes) = (0usize, 0usize);
    let mut digest = ring::digest::Context::new(&ring::digest::SHA256);
    if let Some(session) = &negotiated.audio {
        audio::receive(entry, session, stop.clone(), |data| {
            count += 1;
            bytes += data.len();
            digest.update(&data);
            if count >= 20 {
                stop.store(true, Ordering::SeqCst);
            }
        })?;
    }
    std::fs::write(spec.dir.join("Data/audio-probe.json"),serde_json::to_vec_pretty(&serde_json::json!({"available":negotiated.audio.is_some(),"frames":count,"bytes":bytes,"sha256":security::hex(digest.finish().as_ref())})).unwrap()).map_err(|e|e.to_string())?;
    Ok(())
}
