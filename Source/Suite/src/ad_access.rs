use crate::{ad_protocol as protocol, app::*, book::Entry, sso::UserInfo, wire};
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{ChildStderr, Command, Stdio},
    sync::{atomic::AtomicBool, Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};
struct Context {
    credentials: Mutex<Option<Arc<protocol::Credentials>>>,
    id: String,
    renewal: bool,
    broker: Mutex<()>,
    dir: PathBuf,
}
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SessionInit {
    version: u32,
    credentials: Option<protocol::Credentials>,
    #[serde(default)]
    renewal: bool,
}
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RenewRequest {
    version: u32,
    id: String,
}
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RenewReply {
    version: u32,
    credentials: Option<protocol::Credentials>,
}
const LOGIN_REQUIRED: &str = "此 Gateway 需要 AD 驗證，請先完成公司 SSO 登入。";
const LOGIN_EXPIRED: &str = "Gateway 拒絕：公司 SSO 登入已失效，請重新登入。";
#[derive(serde::Deserialize)]
#[serde(untagged)]
enum SessionInput {
    Current(SessionInit),
    Previous(protocol::Credentials),
}
static CONTEXT: OnceLock<Context> = OnceLock::new();
pub fn current_id() -> Result<&'static str, String> {
    CONTEXT
        .get()
        .map(|context| context.id.as_str())
        .ok_or_else(|| "請先透過管理器登入".into())
}
pub fn initialize_session(spec: &AppSpec) -> Result<(), String> {
    let input: SessionInput = protocol::read_frame(&mut std::io::stdin().lock())
        .map_err(|_| "請透過 VncADViewer 管理器開啟連線")?;
    let (credentials, renewal) = match input {
        SessionInput::Current(input) => {
            if input.version != 1 && input.version != 2 {
                return Err("登入管道版本不正確".into());
            }
            (input.credentials, input.version == 2 && input.renewal)
        }
        SessionInput::Previous(credentials) => (Some(credentials), false),
    };
    if credentials.as_ref().is_some_and(|credentials| {
        !protocol::valid_id(&credentials.id) || credentials.token.is_empty()
    }) {
        return Err("請先完成公司 SSO 登入".into());
    }
    CONTEXT
        .set(Context {
            id: credentials
                .as_ref()
                .map_or(String::new(), |credentials| credentials.id.clone()),
            credentials: Mutex::new(credentials.map(Arc::new)),
            renewal,
            broker: Mutex::new(()),
            dir: spec.dir.clone(),
        })
        .map_err(|_| "Session already initialized".into())
}
fn load_tls(dir: &Path) -> Result<Arc<rustls::ClientConfig>, String> {
    let value = read_json(&dir.join("ad-gateway-trust.json"))?;
    let pins = value["CertificateSha256"]
        .as_array()
        .ok_or("缺少 Gateway 信任設定")?
        .iter()
        .map(|v| v.as_str().unwrap_or_default().to_owned())
        .collect();
    Ok(Arc::new(protocol::client_config(pins)?))
}
pub fn validate_route(entry: &Entry) -> Result<(), String> {
    if !entry.proxy_host.is_empty() {
        crate::security::validate_host(&entry.proxy_host)?;
        if entry.proxy_port == 0 {
            return Err("請設定有效的中繼埠。".into());
        }
    }
    Ok(())
}
pub fn launch(
    command: &mut Command,
    user: Option<&UserInfo>,
    renewal: Option<crate::sso::RenewalHandle>,
) -> Result<ChildStderr, String> {
    command.stderr(Stdio::piped());
    if !is_ad_viewer() {
        return command
            .spawn()
            .map_err(|e| e.to_string())?
            .stderr
            .ok_or_else(|| "Missing Viewer progress pipe".into());
    }
    let credentials = user
        .and_then(|user| user.credentials.as_ref())
        .map(|credentials| credentials.as_ref().clone());
    let mut expected_id = credentials
        .as_ref()
        .map_or(String::new(), |credentials| credentials.id.clone());
    command
        .arg("--ad-session")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    let mut child = command.spawn().map_err(|e| e.to_string())?;
    let progress = child.stderr.take().ok_or("Missing Viewer progress pipe")?;
    let mut input = child.stdin.take().ok_or("建立登入憑證管道失敗")?;
    let outcome = protocol::write_frame(
        &mut input,
        &SessionInit {
            version: 2,
            credentials,
            renewal: renewal.is_some(),
        },
    );
    if outcome.is_err() {
        let _ = child.kill();
        return Err("傳送登入狀態失敗".into());
    }
    let mut output = child.stdout.take().ok_or("建立登入狀態管道失敗")?;
    std::thread::spawn(move || {
        if let Some(renewal) = renewal {
            while let Ok(request) = protocol::read_frame::<RenewRequest>(&mut output) {
                if request.version != 1 || request.id != expected_id {
                    break;
                }
                let credentials = renewal.renew(&expected_id).ok();
                if let Some(credentials) = &credentials {
                    expected_id = credentials.id.clone();
                }
                let failed = credentials.is_none();
                if protocol::write_frame(
                    &mut input,
                    &RenewReply {
                        version: 1,
                        credentials,
                    },
                )
                .is_err()
                    || failed
                {
                    break;
                }
            }
        }
        drop(input);
        drop(output);
        let _ = child.wait();
    });
    Ok(progress)
}
pub fn connect(socket: TcpStream, entry: &Entry, port: u16) -> Result<TcpStream, String> {
    validate_route(entry)?;
    // An explicitly direct connection is ordinary RFB, never a Gateway probe.
    // Do not load SSO credentials, AD trust or send a Repeater target block.
    if entry.proxy_host.is_empty() {
        return Ok(socket);
    }
    let context = CONTEXT.get().ok_or("請透過 VncADViewer 管理器連線")?;
    let peer = socket.peer_addr().map_err(|_| "無法取得 Gateway 位址。")?;
    let credentials = context.credentials.lock().unwrap().clone();
    let first = connect_with(socket, entry, port, credentials.as_deref(), || {
        load_tls(&context.dir)
    });
    if !context.renewal
        || !matches!(&first, Err(error) if error == LOGIN_REQUIRED || error == LOGIN_EXPIRED)
    {
        return first;
    }
    // Serialize desktop/audio renewals and share the new ticket within this session.
    let _guard = context.broker.lock().unwrap();
    let current = context.credentials.lock().unwrap().clone();
    if current == credentials {
        let bound_id = current
            .as_ref()
            .map_or(context.id.as_str(), |credentials| credentials.id.as_str());
        protocol::write_frame(
            &mut std::io::stdout().lock(),
            &RenewRequest {
                version: 1,
                id: bound_id.to_owned(),
            },
        )?;
        let reply: RenewReply = protocol::read_frame(&mut std::io::stdin().lock())
            .map_err(|_| "管理器已關閉，請重新開啟管理器並登入。")?;
        let credentials = reply
            .credentials
            .filter(|credentials| {
                reply.version == 1
                    && protocol::valid_id(&credentials.id)
                    && !credentials.token.is_empty()
                    && (bound_id.is_empty() || bound_id.eq_ignore_ascii_case(&credentials.id))
            })
            .ok_or("重新登入已取消、逾時或帳號已變更，請從管理器重新連線。")?;
        *context.credentials.lock().unwrap() = Some(Arc::new(credentials));
    }
    let credentials = context.credentials.lock().unwrap().clone();
    let socket = TcpStream::connect_timeout(&peer, Duration::from_secs(8))
        .map_err(|_| "重新登入成功，但無法連接 Gateway。")?;
    connect_with(socket, entry, port, credentials.as_deref(), || {
        load_tls(&context.dir)
    })
}
const LEGACY_GREETING: &[u8; 12] = b"RFB 000.000\n";
fn legacy_greeting(socket: &TcpStream, wait: Duration) -> Result<bool, String> {
    let deadline = Instant::now() + wait;
    let mut hello = [0u8; 12];
    let mut received = false;
    loop {
        socket
            .set_read_timeout(Some(
                deadline
                    .saturating_duration_since(Instant::now())
                    .max(Duration::from_millis(1)),
            ))
            .ok();
        match socket.peek(&mut hello) {
            Ok(0) => return Err("Gateway 已關閉連線。".into()),
            Ok(n) => {
                received = true;
                if hello[..n] != LEGACY_GREETING[..n] {
                    return Err("中繼端未回傳支援的 Gateway／Repeater 協定。".into());
                }
                if n == hello.len() {
                    return Ok(true);
                }
            }
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                ) =>
            {
                return if received {
                    Err("Repeater 握手資料不完整。".into())
                } else {
                    Ok(false)
                }
            }
            Err(_) => return Err("無法讀取 Gateway 握手。".into()),
        }
        if Instant::now() >= deadline {
            return Err("Repeater 握手資料不完整。".into());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}
fn legacy_connect(mut socket: TcpStream, entry: &Entry, port: u16) -> Result<TcpStream, String> {
    wire::configure(&socket)?;
    let mut hello = [0u8; 12];
    socket
        .read_exact(&mut hello)
        .map_err(|_| "無法讀取 Repeater 握手。")?;
    if &hello != LEGACY_GREETING {
        return Err("中繼端不是一般 Mode I Repeater。".into());
    }
    let target = format!("{}::{port}", entry.host);
    if target.len() >= 250 {
        return Err("Repeater 目標主機名稱過長。".into());
    }
    let mut request = [0u8; 250];
    request[..target.len()].copy_from_slice(target.as_bytes());
    socket
        .write_all(&request)
        .map_err(|_| "無法傳送 Repeater 目標。")?;
    Ok(socket)
}
fn may_be_legacy(error: &std::io::Error) -> bool {
    if let Some(error) = error
        .get_ref()
        .and_then(|error| error.downcast_ref::<rustls::Error>())
    {
        return matches!(error, rustls::Error::InvalidMessage(_));
    }
    matches!(
        error.kind(),
        std::io::ErrorKind::UnexpectedEof
            | std::io::ErrorKind::ConnectionReset
            | std::io::ErrorKind::ConnectionAborted
    )
}
fn connect_with(
    socket: TcpStream,
    entry: &Entry,
    port: u16,
    credentials: Option<&protocol::Credentials>,
    tls: impl FnOnce() -> Result<Arc<rustls::ClientConfig>, String>,
) -> Result<TcpStream, String> {
    if legacy_greeting(&socket, Duration::from_millis(350))? {
        return legacy_connect(socket, entry, port);
    }
    let config = match tls() {
        Ok(config) => config,
        Err(error) => {
            if matches!(legacy_greeting(&socket, Duration::from_secs(10)), Ok(true)) {
                return legacy_connect(socket, entry, port);
            }
            return Err(error);
        }
    };
    let peer = socket.peer_addr().map_err(|_| "無法取得 Gateway 位址。")?;
    let connection = rustls::ClientConnection::new(
        config,
        rustls::pki_types::ServerName::try_from("vnc-ad-gateway.local")
            .unwrap()
            .to_owned(),
    )
    .map_err(|_| "建立 AD Gateway TLS 失敗")?;
    socket.set_read_timeout(Some(Duration::from_secs(10))).ok();
    socket.set_write_timeout(Some(Duration::from_secs(10))).ok();
    let mut tls = rustls::StreamOwned::new(connection, socket);
    while tls.conn.is_handshaking() {
        if let Err(error) = tls.conn.complete_io(&mut tls.sock) {
            if may_be_legacy(&error) {
                drop(tls);
                if let Ok(plain) = TcpStream::connect_timeout(&peer, Duration::from_secs(8)) {
                    if legacy_greeting(&plain, Duration::from_secs(10))? {
                        return legacy_connect(plain, entry, port);
                    }
                }
            }
            return Err("無法驗證 AD Gateway 身分或建立加密連線。".into());
        }
    }
    if tls.conn.alpn_protocol() != Some(protocol::ALPN) {
        return Err("Gateway 不支援 AD 連線協定，且未提供一般 Repeater 握手。".into());
    }
    tls.sock
        .set_read_timeout(Some(Duration::from_secs(45)))
        .ok();
    let credentials = credentials.ok_or(LOGIN_REQUIRED)?;
    tls.write_all(protocol::MAGIC)
        .map_err(|_| "無法驗證 AD Gateway 身分或建立加密連線")?;
    let request = protocol::Request {
        version: 1,
        client: "VncADViewer".into(),
        credentials: credentials.clone(),
        host: entry.host.clone(),
        port,
        channel: if port == entry.port {
            "desktop"
        } else {
            "audio"
        }
        .into(),
    };
    request.validate()?;
    protocol::write_frame(&mut tls, &request)?;
    let response: protocol::Reply = protocol::read_frame(&mut tls)
        .map_err(|_| "AD Gateway 沒有回應，請確認使用新版 VncADGateway")?;
    if !response.ok {
        return Err(match response.code.as_str() {
            "id_not_allowed" => "Gateway 拒絕：登入 ID 不在白名單。",
            "sso_rejected" | "invalid_sso_response" => LOGIN_EXPIRED,
            "identity_mismatch" => "Gateway 拒絕：SSO 帳號身分不一致，請從管理器重新登入。",
            "sso_unavailable" => "Gateway 無法連接公司 SSO，暫時拒絕連線。",
            "agent_unavailable" => "Gateway 已驗證身分，但 Agent 尚未連上。",
            "invalid_whitelist" => "Gateway 白名單設定錯誤，已拒絕連線。",
            _ => "AD Gateway 拒絕連線，請查看 Gateway 連線紀錄。",
        }
        .into());
    }
    let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
    let local = TcpStream::connect(listener.local_addr().unwrap()).map_err(|e| e.to_string())?;
    let (bridge, _) = listener.accept().map_err(|e| e.to_string())?;
    std::thread::spawn(move || {
        let _ = wire::tls(
            tls.conn.into(),
            tls.sock,
            bridge,
            Arc::new(AtomicBool::new(false)),
        );
    });
    wire::configure(&local)?;
    Ok(local)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn direct_desktop_and_audio_ports_preserve_bytes_without_sso_or_gateway_probe() {
        for through_connector in [false, true] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let entry = Entry {
                name: "direct".into(),
                host: "127.0.0.1".into(),
                port: 1,
                proxy_port: 0,
                ..Entry::default()
            };
            let server = std::thread::spawn(move || {
                let (mut socket, _) = listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                socket.write_all(b"RFB 003.008\n").unwrap();
                let mut response = [0; 12];
                socket.read_exact(&mut response).unwrap();
                assert_eq!(&response, b"RFB 003.008\n");
                socket.write_all(b"raw-audio-or-desktop").unwrap();
            });
            let mut connected = if through_connector {
                crate::audio::connect(&entry, port).unwrap()
            } else {
                connect(
                    TcpStream::connect(("127.0.0.1", port)).unwrap(),
                    &entry,
                    port,
                )
                .unwrap()
            };
            let mut greeting = [0; 12];
            connected.read_exact(&mut greeting).unwrap();
            assert_eq!(&greeting, b"RFB 003.008\n");
            connected.write_all(&greeting).unwrap();
            let mut body = [0; 20];
            connected.read_exact(&mut body).unwrap();
            assert_eq!(&body, b"raw-audio-or-desktop");
            server.join().unwrap();
        }
    }
    fn entry() -> Entry {
        Entry {
            name: "fixture".into(),
            host: "192.0.2.25".into(),
            port: 5900,
            proxy_host: "127.0.0.1".into(),
            proxy_port: 5901,
            ..Entry::default()
        }
    }
    fn accept_plain(listener: TcpListener, delay: Duration) -> std::thread::JoinHandle<Vec<u8>> {
        std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(4)))
                .unwrap();
            std::thread::sleep(delay);
            for fragment in [b"RFB ".as_slice(), b"000.", b"000\n"] {
                socket.write_all(fragment).unwrap();
                std::thread::sleep(Duration::from_millis(10));
            }
            let mut route = vec![0u8; 250];
            socket.read_exact(&mut route).unwrap();
            socket.write_all(b"RFB 003.008\n").unwrap();
            route
        })
    }
    fn tls_setup() -> (
        TcpListener,
        Arc<rustls::ServerConfig>,
        Arc<rustls::ClientConfig>,
    ) {
        let pair = rcgen::generate_simple_self_signed(vec!["vnc-ad-gateway.local".into()]).unwrap();
        let client = Arc::new(
            protocol::client_config(vec![protocol::fingerprint(pair.cert.der())]).unwrap(),
        );
        let mut server = rustls::ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(
                vec![pair.cert.der().clone()],
                rustls::pki_types::PrivateKeyDer::Pkcs8(
                    rustls::pki_types::PrivatePkcs8KeyDer::from(pair.key_pair.serialize_der()),
                ),
            )
            .unwrap();
        server.alpn_protocols = vec![protocol::ALPN.to_vec()];
        (
            TcpListener::bind(("127.0.0.1", 0)).unwrap(),
            Arc::new(server),
            client,
        )
    }
    #[test]
    fn legacy_repeater_connects_without_sso_or_trust_file_and_never_receives_sso_credentials() {
        for credentials in [
            None,
            Some(protocol::Credentials {
                id: "000123".into(),
                token: "do-not-send-this-ticket".into(),
            }),
        ] {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let socket = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            let server = accept_plain(listener, Duration::ZERO);
            let mut connected = connect_with(socket, &entry(), 5999, credentials.as_ref(), || {
                panic!("A plain Repeater must not load AD trust or credentials")
            })
            .unwrap();
            let mut hello = [0u8; 12];
            connected.read_exact(&mut hello).unwrap();
            assert_eq!(&hello, b"RFB 003.008\n");
            let route = server.join().unwrap();
            assert_eq!(
                std::str::from_utf8(&route).unwrap().trim_end_matches('\0'),
                "192.0.2.25::5999"
            );
            assert!(!route.windows(5).any(|part| part == b"ticket"));
        }
    }
    #[test]
    fn delayed_plain_greeting_is_detected_even_without_ad_trust() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let socket = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let server = accept_plain(listener, Duration::from_millis(500));
        let mut connected =
            connect_with(socket, &entry(), 5900, None, || Err("no-trust-file".into())).unwrap();
        let mut hello = [0; 12];
        connected.read_exact(&mut hello).unwrap();
        assert_eq!(&hello, b"RFB 003.008\n");
        server.join().unwrap();
    }
    #[test]
    fn late_plain_gateway_after_tls_probe_requires_a_fresh_positive_repeater_greeting() {
        let (_, _, config) = tls_setup();
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let socket = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let server = std::thread::spawn(move || {
            let (mut first, _) = listener.accept().unwrap();
            first
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            std::thread::sleep(Duration::from_millis(500));
            first.write_all(LEGACY_GREETING).unwrap();
            let mut hello = [0u8; 4096];
            let count = first.read(&mut hello).unwrap();
            assert!(count > 0);
            assert!(!hello[..count].windows(13).any(|p| p == b"private-token"));
            drop(first);
            let (mut second, _) = listener.accept().unwrap();
            second
                .set_read_timeout(Some(Duration::from_secs(4)))
                .unwrap();
            second.write_all(LEGACY_GREETING).unwrap();
            let mut route = [0u8; 250];
            second.read_exact(&mut route).unwrap();
            second.write_all(b"RFB 003.008\n").unwrap();
            route
        });
        let credentials = protocol::Credentials {
            id: "000123".into(),
            token: "private-token".into(),
        };
        let mut connected =
            connect_with(socket, &entry(), 5900, Some(&credentials), || Ok(config)).unwrap();
        let mut hello = [0; 12];
        connected.read_exact(&mut hello).unwrap();
        assert_eq!(&hello, b"RFB 003.008\n");
        assert!(server.join().unwrap().starts_with(b"192.0.2.25::5900\0"));
    }
    #[test]
    fn ad_gateway_requires_sso_and_keeps_whitelist_denials_and_success_on_ad_protocol() {
        for code in ["no_login", "id_not_allowed", "allowed"] {
            let (listener, server_config, config) = tls_setup();
            let observer = listener.try_clone().unwrap();
            let socket = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            let server = std::thread::spawn(move || {
                let (socket, _) = listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(4)))
                    .unwrap();
                let mut tls = rustls::StreamOwned::new(
                    rustls::ServerConnection::new(server_config).unwrap(),
                    socket,
                );
                let mut magic = [0u8; 8];
                let result = tls.read_exact(&mut magic);
                if code == "no_login" {
                    assert!(result.is_err());
                    assert_eq!(magic, [0; 8]);
                    return;
                }
                result.unwrap();
                assert_eq!(&magic, protocol::MAGIC);
                let request: protocol::Request = protocol::read_frame(&mut tls).unwrap();
                assert_eq!(request.credentials.id, "000123");
                assert_eq!(request.host, "192.0.2.25");
                protocol::write_frame(
                    &mut tls,
                    &protocol::Reply {
                        ok: code == "allowed",
                        code: code.into(),
                    },
                )
                .unwrap();
                if code == "allowed" {
                    tls.write_all(b"RFB 003.008\n").unwrap();
                    tls.flush().unwrap();
                    let mut ping = [0; 4];
                    tls.read_exact(&mut ping).unwrap();
                    assert_eq!(&ping, b"ping");
                    tls.write_all(b"pong").unwrap();
                    tls.flush().unwrap();
                }
            });
            let credentials = protocol::Credentials {
                id: "000123".into(),
                token: "fixture-ticket".into(),
            };
            let result = connect_with(
                socket,
                &entry(),
                5900,
                if code == "no_login" {
                    None
                } else {
                    Some(&credentials)
                },
                || Ok(config),
            );
            if code == "allowed" {
                let mut connected = result.unwrap();
                let mut hello = [0; 12];
                connected.read_exact(&mut hello).unwrap();
                assert_eq!(&hello, b"RFB 003.008\n");
                connected.write_all(b"ping").unwrap();
                let mut pong = [0; 4];
                connected.read_exact(&mut pong).unwrap();
                assert_eq!(&pong, b"pong");
            } else {
                let error = result.unwrap_err();
                assert!(error.contains(if code == "no_login" {
                    "SSO"
                } else {
                    "白名單"
                }));
            }
            server.join().unwrap();
            observer.set_nonblocking(true).unwrap();
            assert!(
                matches!(observer.accept(),Err(error) if error.kind()==std::io::ErrorKind::WouldBlock),
                "An AD rejection must not start a plain fallback connection"
            );
        }
    }
    #[test]
    fn untrusted_ad_gateway_never_gets_credentials_or_plain_fallback() {
        let (listener, server_config, _) = tls_setup();
        let observer = listener.try_clone().unwrap();
        let socket = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let server = std::thread::spawn(move || {
            let (socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut tls = rustls::StreamOwned::new(
                rustls::ServerConnection::new(server_config).unwrap(),
                socket,
            );
            let mut magic = [0; 8];
            assert!(tls.read_exact(&mut magic).is_err());
            assert_eq!(magic, [0; 8]);
        });
        let config = Arc::new(protocol::client_config(vec!["00".repeat(32)]).unwrap());
        let credentials = protocol::Credentials {
            id: "000123".into(),
            token: "private-ticket".into(),
        };
        assert!(connect_with(socket, &entry(), 5900, Some(&credentials), || Ok(config)).is_err());
        server.join().unwrap();
        observer.set_nonblocking(true).unwrap();
        assert!(
            matches!(observer.accept(),Err(error) if error.kind()==std::io::ErrorKind::WouldBlock)
        );
    }
    #[test]
    fn direct_and_gateway_routes_allow_optional_login_but_reject_invalid_relay_settings() {
        let mut entry = Entry {
            host: "192.0.2.25".into(),
            port: 5900,
            ..Entry::default()
        };
        assert!(validate_route(&entry).is_ok());
        entry.proxy_host = "192.0.2.1".into();
        assert!(validate_route(&entry).is_err());
        entry.proxy_port = 5901;
        assert!(validate_route(&entry).is_ok());
        entry.proxy_host = "bad host".into();
        assert!(validate_route(&entry).is_err());
        let init = SessionInit {
            version: 1,
            credentials: None,
            renewal: false,
        };
        let value = serde_json::to_vec(&init).unwrap();
        assert!(serde_json::from_slice::<SessionInit>(&value)
            .unwrap()
            .credentials
            .is_none());
    }
}
