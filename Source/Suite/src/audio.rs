use crate::{app::*, book::Entry, rfb::AudioSession, security, tickets::Tickets};
use rustls::{
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime},
    DigitallySignedStruct, SignatureScheme,
};
use std::{
    collections::VecDeque,
    fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream, ToSocketAddrs},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    thread,
    time::Duration,
};
use wasapi::*;
const MAGIC: &[u8; 8] = b"VNAUD02\n";
const RATE: u32 = 48000;
const CHUNK: usize = 1920;
struct Hub {
    sequence: u64,
    frames: VecDeque<(u64, Arc<Vec<u8>>)>,
}
impl Hub {
    fn push(&mut self, data: Vec<u8>) {
        self.sequence += 1;
        self.frames.push_back((self.sequence, Arc::new(data)));
        while self.frames.len() > 64 {
            self.frames.pop_front();
        }
    }
}
pub fn ensure_certificate(spec: &AppSpec) -> Result<String, String> {
    let dir = spec.dir.join("Data");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let cert = dir.join("audio-cert.der");
    let key = dir.join("audio-key.der");
    if !cert.exists() || !key.exists() {
        let pair = rcgen::generate_simple_self_signed(vec!["vnc-audio.local".into()])
            .map_err(|e| e.to_string())?;
        security::write_private(&key, &pair.key_pair.serialize_der())?;
        fs::write(&cert, pair.cert.der()).map_err(|e| e.to_string())?;
    }
    Ok(security::fingerprint(
        &fs::read(cert).map_err(|e| e.to_string())?,
    ))
}
pub fn server_config(spec: &AppSpec) -> Result<Arc<rustls::ServerConfig>, String> {
    let cert = fs::read(spec.dir.join("Data/audio-cert.der")).map_err(|e| e.to_string())?;
    let key = fs::read(spec.dir.join("Data/audio-key.der")).map_err(|e| e.to_string())?;
    let config = rustls::ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(cert)],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key)),
        )
        .map_err(|e| e.to_string())?;
    Ok(Arc::new(config))
}
fn capture(hub: Arc<Mutex<Hub>>, stop: Arc<AtomicBool>, spec: AppSpec, synthetic: bool) {
    if synthetic {
        let mut phase = 0f32;
        while !stop.load(Ordering::Relaxed) {
            let mut data = Vec::with_capacity(CHUNK);
            for _ in 0..CHUNK / 4 {
                let n = (phase.sin() * 1000.0) as i16;
                data.extend(n.to_le_bytes());
                data.extend(n.to_le_bytes());
                phase += 440.0 * std::f32::consts::TAU / RATE as f32;
            }
            hub.lock().unwrap().push(data);
            thread::sleep(Duration::from_millis(10));
        }
        return;
    }
    initialize_mta().ok().ok();
    while !stop.load(Ordering::Relaxed) {
        let outcome = (|| -> Result<(), String> {
            let enumerator = DeviceEnumerator::new().map_err(|e| e.to_string())?;
            let device = enumerator
                .get_default_device(Direction::Render)
                .map_err(|e| e.to_string())?;
            let mut client = device.get_iaudioclient().map_err(|e| e.to_string())?;
            let format = WaveFormat::new(16, 16, SampleType::Int, RATE as usize, 2, None);
            client
                .initialize_client(
                    &format,
                    Direction::Capture,
                    StreamMode::PollingShared {
                        autoconvert: true,
                        buffer_duration_hns: 1_000_000,
                    },
                    None,
                )
                .map_err(|e| e.to_string())?;
            let reader = client.get_audiocaptureclient().map_err(|e| e.to_string())?;
            client.start_stream().map_err(|e| e.to_string())?;
            let mut queue = VecDeque::new();
            spec.log("WASAPI system loopback capture started: PCM16 48000 Hz stereo");
            while !stop.load(Ordering::Relaxed) {
                reader
                    .read_from_device_to_deque(&mut queue)
                    .map_err(|e| e.to_string())?;
                while queue.len() >= CHUNK {
                    let chunk = queue.drain(..CHUNK).collect();
                    hub.lock().unwrap().push(chunk);
                }
                thread::sleep(Duration::from_millis(5));
            }
            let _ = client.stop_stream();
            Ok(())
        })();
        if let Err(error) = outcome {
            spec.log(&format!("Audio capture unavailable, retrying: {error}"));
            for _ in 0..30 {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                thread::sleep(Duration::from_millis(100));
            }
        } else {
            break;
        }
    }
}
pub fn serve(
    spec: AppSpec,
    stop: Arc<AtomicBool>,
    synthetic: bool,
    ready: Option<std::sync::mpsc::Sender<Result<(), String>>>,
    tickets: Arc<Tickets>,
) -> Result<(), String> {
    let result = (|| -> Result<_, String> {
        let config = server_config(&spec)?;
        let bind = spec.config["AudioListen"].as_str().unwrap_or("0.0.0.0");
        let port = spec.port("AudioPort", 5910)?;
        let listener = TcpListener::bind((bind, port)).map_err(|e| e.to_string())?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        Ok((config, listener))
    })();
    let (config, listener) = match result {
        Ok(result) => {
            if let Some(tx) = ready {
                let _ = tx.send(Ok(()));
            }
            result
        }
        Err(error) => {
            if let Some(tx) = ready {
                let _ = tx.send(Err(error.clone()));
            }
            return Err(error);
        }
    };
    let hub = Arc::new(Mutex::new(Hub {
        sequence: 0,
        frames: VecDeque::new(),
    }));
    let h = hub.clone();
    let s = stop.clone();
    let capture_spec = spec.clone();
    let worker = thread::spawn(move || capture(h, s, capture_spec, synthetic));
    let count = Arc::new(AtomicUsize::new(0));
    let mut peers: Vec<(std::thread::JoinHandle<()>, TcpStream)> = Vec::new();
    while !stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((socket, _)) => {
                socket.set_nonblocking(false).map_err(|e| e.to_string())?;
                if count.fetch_add(1, Ordering::SeqCst) >= 8 {
                    count.fetch_sub(1, Ordering::SeqCst);
                    continue;
                }
                let counter = count.clone();
                let closer = socket.try_clone().map_err(|e| e.to_string())?;
                let config = config.clone();
                let grants = tickets.clone();
                let h = hub.clone();
                let s = stop.clone();
                let log = spec.clone();
                peers.push((
                    thread::spawn(move || {
                        let outcome = (|| -> Result<(), String> {
                            socket.set_read_timeout(Some(Duration::from_secs(10))).ok();
                            socket.set_write_timeout(Some(Duration::from_secs(3))).ok();
                            socket.set_nodelay(true).ok();
                            let conn =
                                rustls::ServerConnection::new(config).map_err(|e| e.to_string())?;
                            let mut tls = rustls::StreamOwned::new(conn, socket);
                            while tls.conn.is_handshaking() {
                                tls.conn
                                    .complete_io(&mut tls.sock)
                                    .map_err(|e| e.to_string())?;
                            }
                            // Session authorization is issued automatically by successful VNCAuth.
                            tls.sock.set_read_timeout(Some(Duration::from_secs(1))).ok();
                            let mut auth = [0u8; 40];
                            let deadline = std::time::Instant::now() + Duration::from_secs(15);
                            let mut received = 0;
                            while received < auth.len() {
                                if s.load(Ordering::Relaxed) {
                                    return Ok(());
                                }
                                if std::time::Instant::now() >= deadline {
                                    return Err("Audio authentication timed out".into());
                                }
                                match tls.read(&mut auth[received..]) {
                                    Ok(0) => {
                                        return Err(
                                            "Audio client disconnected before authentication"
                                                .into(),
                                        )
                                    }
                                    Ok(n) => received += n,
                                    Err(e)
                                        if matches!(
                                            e.kind(),
                                            std::io::ErrorKind::WouldBlock
                                                | std::io::ErrorKind::TimedOut
                                        ) => {}
                                    Err(e) => return Err(e.to_string()),
                                }
                            }
                            if &auth[..8] != MAGIC {
                                return Err("Audio authentication rejected".into());
                            }
                            let active = grants
                                .take(&auth[8..])
                                .ok_or("Audio requires an active authenticated VNC session")?;
                            tls.write_all(MAGIC)
                                .and_then(|_| tls.write_all(&RATE.to_be_bytes()))
                                .and_then(|_| tls.write_all(&2u16.to_be_bytes()))
                                .and_then(|_| tls.write_all(&16u16.to_be_bytes()))
                                .map_err(|e| e.to_string())?;
                            let mut cursor = h.lock().unwrap().sequence;
                            let mut heartbeat = 0;
                            while !s.load(Ordering::Relaxed) && active.load(Ordering::Relaxed) {
                                let frames = {
                                    let h = h.lock().unwrap();
                                    h.frames
                                        .iter()
                                        .filter(|(n, _)| *n > cursor)
                                        .cloned()
                                        .collect::<Vec<_>>()
                                };
                                if frames.is_empty() {
                                    heartbeat += 1;
                                    if heartbeat >= 20 {
                                        tls.write_all(&0u32.to_be_bytes())
                                            .and_then(|_| tls.flush())
                                            .map_err(|e| e.to_string())?;
                                        heartbeat = 0;
                                    }
                                    thread::sleep(Duration::from_millis(10));
                                    continue;
                                }
                                heartbeat = 0;
                                for (n, frame) in frames {
                                    tls.write_all(&(frame.len() as u32).to_be_bytes())
                                        .and_then(|_| tls.write_all(&frame))
                                        .map_err(|e| e.to_string())?;
                                    cursor = n;
                                }
                                tls.flush().map_err(|e| e.to_string())?;
                            }
                            Ok(())
                        })();
                        if let Err(error) = outcome {
                            log.log(&format!("Audio peer closed: {error}"));
                        }
                        counter.fetch_sub(1, Ordering::SeqCst);
                    }),
                    closer,
                ));
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(30))
            }
            Err(e) => {
                stop.store(true, Ordering::SeqCst);
                let _ = worker.join();
                return Err(e.to_string());
            }
        }
        peers.retain(|(t, _)| !t.is_finished());
    }
    let _ = worker.join();
    for (_, socket) in &peers {
        let _ = socket.shutdown(std::net::Shutdown::Both);
    }
    for (peer, _) in peers {
        let _ = peer.join();
    }
    Ok(())
}
#[derive(Debug)]
struct AcceptAnyServerCertificate;
impl ServerCertVerifier for AcceptAnyServerCertificate {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        // User-selected policy: accept any server certificate, including
        // self-signed, expired, name-mismatched or replaced certificates.
        // TLS handshake signatures and VNC password authentication still run.
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        s: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            m,
            c,
            s,
            &rustls::crypto::ring::default_provider().signature_verification_algorithms,
        )
    }
    fn verify_tls13_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        s: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            m,
            c,
            s,
            &rustls::crypto::ring::default_provider().signature_verification_algorithms,
        )
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        rustls::crypto::ring::default_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}
pub fn connect(entry: &Entry, port: u16) -> Result<TcpStream, String> {
    let host = if entry.proxy_host.is_empty() {
        &entry.host
    } else {
        &entry.proxy_host
    };
    let connect_port = if entry.proxy_host.is_empty() {
        port
    } else {
        entry.proxy_port
    };
    let addresses = (host.as_str(), connect_port)
        .to_socket_addrs()
        .map_err(|e| e.to_string())?;
    let mut last = "No address".to_string();
    for address in addresses {
        match TcpStream::connect_timeout(&address, Duration::from_secs(8)) {
            Ok(mut socket) => {
                socket.set_read_timeout(Some(Duration::from_secs(10))).ok();
                socket.set_write_timeout(Some(Duration::from_secs(5))).ok();
                socket.set_nodelay(true).ok();
                if is_ad_viewer() && !entry.proxy_host.is_empty() {
                    return crate::ad_access::connect(socket, entry, port);
                }
                if !entry.proxy_host.is_empty() {
                    let mut hello = [0u8; 12];
                    socket.read_exact(&mut hello).map_err(|e| e.to_string())?;
                    if &hello != b"RFB 000.000\n" {
                        return Err("Proxy is not an UltraVNC Mode I repeater".into());
                    }
                    let target = format!("{}::{port}", entry.host);
                    if target.len() >= 250 {
                        return Err("Target host is too long for Repeater".into());
                    }
                    let mut request = [0u8; 250];
                    request[..target.len()].copy_from_slice(target.as_bytes());
                    socket.write_all(&request).map_err(|e| e.to_string())?;
                }
                return Ok(socket);
            }
            Err(e) => last = e.to_string(),
        }
    }
    Err(last)
}
pub fn receive(
    entry: &Entry,
    session: &AudioSession,
    stop: Arc<AtomicBool>,
    mut output: impl FnMut(Vec<u8>),
) -> Result<(), String> {
    let socket = connect(entry, session.port)?;
    let mut tls = client_tls(socket)?;
    let key = security::unhex(&session.ticket)?;
    tls.write_all(MAGIC)
        .and_then(|_| tls.write_all(&key))
        .and_then(|_| tls.flush())
        .map_err(|e| e.to_string())?;
    let mut header = [0u8; 16];
    tls.read_exact(&mut header).map_err(|e| e.to_string())?;
    if &header[..8] != MAGIC
        || u32::from_be_bytes(header[8..12].try_into().unwrap()) != RATE
        || header[12..] != [0, 2, 0, 16]
    {
        return Err("Unsupported audio format".into());
    }
    while !stop.load(Ordering::Relaxed) {
        let mut size = [0u8; 4];
        tls.read_exact(&mut size).map_err(|e| e.to_string())?;
        let size = u32::from_be_bytes(size) as usize;
        if size == 0 {
            continue;
        }
        if size > 65536 || size % 4 != 0 {
            return Err("Invalid audio packet".into());
        }
        let mut data = vec![0; size];
        tls.read_exact(&mut data).map_err(|e| e.to_string())?;
        output(data);
    }
    Ok(())
}
pub fn client_tls(
    socket: TcpStream,
) -> Result<rustls::StreamOwned<rustls::ClientConnection, TcpStream>, String> {
    let config = rustls::ClientConfig::builder()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AcceptAnyServerCertificate))
        .with_no_client_auth();
    let conn = rustls::ClientConnection::new(
        Arc::new(config),
        ServerName::try_from("vnc-audio.local").unwrap(),
    )
    .map_err(|e| e.to_string())?;
    let mut tls = rustls::StreamOwned::new(conn, socket);
    while tls.conn.is_handshaking() {
        tls.conn
            .complete_io(&mut tls.sock)
            .map_err(|e| e.to_string())?;
    }
    Ok(tls)
}
pub fn peer_pin(
    tls: &rustls::StreamOwned<rustls::ClientConnection, TcpStream>,
) -> Result<String, String> {
    let cert = tls
        .conn
        .peer_certificates()
        .and_then(|p| p.first())
        .ok_or("Audio server supplied no certificate")?;
    Ok(security::fingerprint(cert.as_ref()))
}
pub fn playback(
    receiver: std::sync::mpsc::Receiver<Vec<u8>>,
    stop: Arc<AtomicBool>,
) -> Result<(), String> {
    initialize_mta().ok().map_err(|e| e.to_string())?;
    let enumerator = DeviceEnumerator::new().map_err(|e| e.to_string())?;
    let device = enumerator
        .get_default_device(Direction::Render)
        .map_err(|e| e.to_string())?;
    let mut client = device.get_iaudioclient().map_err(|e| e.to_string())?;
    let format = WaveFormat::new(16, 16, SampleType::Int, RATE as usize, 2, None);
    client
        .initialize_client(
            &format,
            Direction::Render,
            StreamMode::PollingShared {
                autoconvert: true,
                buffer_duration_hns: 1_000_000,
            },
            None,
        )
        .map_err(|e| e.to_string())?;
    let writer = client.get_audiorenderclient().map_err(|e| e.to_string())?;
    client.start_stream().map_err(|e| e.to_string())?;
    let mut queue = VecDeque::new();
    while !stop.load(Ordering::Relaxed) {
        loop {
            match receiver.try_recv() {
                Ok(data) => queue.extend(data),
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    let _ = client.stop_stream();
                    return Ok(());
                }
            }
        }
        while queue.len() > RATE as usize {
            for _ in 0..4 {
                queue.pop_front();
            }
        }
        let space = client
            .get_available_space_in_frames()
            .map_err(|e| e.to_string())? as usize;
        if space > 0 {
            while queue.len() < space * 4 {
                queue.push_back(0);
            }
            writer
                .write_to_device_from_deque(space, &mut queue, None)
                .map_err(|e| e.to_string())?;
        }
        thread::sleep(Duration::from_millis(5));
    }
    let _ = client.stop_stream();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tls_accepts_expired_self_signed_certificate_with_different_hostname() {
        let mut params =
            rcgen::CertificateParams::new(vec!["different-server.invalid".into()]).unwrap();
        params.not_before = rcgen::date_time_ymd(2000, 1, 1);
        params.not_after = rcgen::date_time_ymd(2001, 1, 1);
        let key = rcgen::KeyPair::generate().unwrap();
        let certificate = params.self_signed(&key).unwrap();
        let expected = security::fingerprint(certificate.der().as_ref());
        let server = rustls::ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(
                vec![certificate.der().clone()],
                PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der())),
            )
            .unwrap();
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let worker = thread::spawn(move || {
            let (socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(10)))
                .unwrap();
            let conn = rustls::ServerConnection::new(Arc::new(server)).unwrap();
            let mut tls = rustls::StreamOwned::new(conn, socket);
            let mut request = [0; 4];
            tls.read_exact(&mut request).unwrap();
            assert_eq!(&request, b"ping");
            tls.write_all(b"pong").unwrap();
            tls.flush().unwrap();
        });
        let socket = TcpStream::connect(address).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut tls = client_tls(socket).unwrap();
        assert_eq!(peer_pin(&tls).unwrap(), expected);
        tls.write_all(b"ping").unwrap();
        tls.flush().unwrap();
        let mut reply = [0; 4];
        tls.read_exact(&mut reply).unwrap();
        assert_eq!(&reply, b"pong");
        worker.join().unwrap();
    }
}
