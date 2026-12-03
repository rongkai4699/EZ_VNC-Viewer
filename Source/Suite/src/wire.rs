use std::{
    collections::VecDeque,
    io::{Read, Write},
    net::{Shutdown, TcpStream},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};
pub fn configure(socket: &TcpStream) -> Result<(), String> {
    socket.set_nonblocking(false).map_err(|e| e.to_string())?;
    socket.set_nodelay(true).ok();
    // The native Viewer may wait for a person to enter the ordinary VNC password.
    socket.set_read_timeout(Some(Duration::from_secs(120))).ok();
    socket.set_write_timeout(Some(Duration::from_secs(5))).ok();
    Ok(())
}
pub fn transfer<const N: usize>(
    from: &mut impl Read,
    to: &mut impl Write,
) -> Result<[u8; N], String> {
    let mut bytes = [0; N];
    from.read_exact(&mut bytes).map_err(|e| e.to_string())?;
    to.write_all(&bytes).map_err(|e| e.to_string())?;
    to.flush().map_err(|e| e.to_string())?;
    Ok(bytes)
}
fn pending(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
    )
}
fn drain(queue: &mut VecDeque<u8>, to: &mut impl Write) -> Result<(), String> {
    drain_inner(queue, to, false)
}
fn drain_inner(
    queue: &mut VecDeque<u8>,
    to: &mut impl Write,
    backpressure: bool,
) -> Result<(), String> {
    if queue.is_empty() {
        return Ok(());
    }
    let (first, second) = queue.as_slices();
    let bytes = if first.is_empty() { second } else { first };
    match to.write(bytes) {
        Ok(0) if backpressure => Ok(()),
        Ok(0) => Err("Connection closed while writing".into()),
        Ok(n) => {
            queue.drain(..n);
            Ok(())
        }
        Err(e) if pending(&e) => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}
const LIMIT: usize = 256 * 1024;
fn drain_plaintext(
    conn: &mut rustls::Connection,
    inbound: &mut VecDeque<u8>,
) -> Result<bool, String> {
    let mut data = [0; 32768];
    while inbound.len() < LIMIT {
        let size = data.len().min(LIMIT - inbound.len());
        match conn.reader().read(&mut data[..size]) {
            Ok(0) => return Ok(true),
            Ok(n) => inbound.extend(&data[..n]),
            Err(error) if pending(&error) => break,
            // Some VNC peers close TCP without a TLS close_notify. Deliver all
            // plaintext already queued before completing that disconnect.
            Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(true),
            Err(error) => return Err(error.to_string()),
        }
    }
    Ok(false)
}
pub fn plain(mut a: TcpStream, mut b: TcpStream, stop: Arc<AtomicBool>) -> Result<(), String> {
    a.set_nonblocking(true).map_err(|e| e.to_string())?;
    b.set_nonblocking(true).map_err(|e| e.to_string())?;
    let (mut ab, mut ba) = (VecDeque::new(), VecDeque::new());
    let mut eof = false;
    let mut data = [0; 32768];
    let result = (|| {
        while !stop.load(Ordering::Relaxed) {
            if ab.len() < LIMIT && !eof {
                match a.read(&mut data) {
                    Ok(0) => eof = true,
                    Ok(n) => ab.extend(&data[..n]),
                    Err(e) if pending(&e) => {}
                    Err(e) => return Err(e.to_string()),
                }
            }
            if ba.len() < LIMIT && !eof {
                match b.read(&mut data) {
                    Ok(0) => eof = true,
                    Ok(n) => ba.extend(&data[..n]),
                    Err(e) if pending(&e) => {}
                    Err(e) => return Err(e.to_string()),
                }
            }
            drain(&mut ab, &mut b)?;
            drain(&mut ba, &mut a)?;
            if eof && ab.is_empty() && ba.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        Ok(())
    })();
    let _ = a.shutdown(Shutdown::Both);
    let _ = b.shutdown(Shutdown::Both);
    result
}
pub fn tls(
    mut conn: rustls::Connection,
    mut network: TcpStream,
    mut local: TcpStream,
    stop: Arc<AtomicBool>,
) -> Result<(), String> {
    network.set_nonblocking(true).map_err(|e| e.to_string())?;
    local.set_nonblocking(true).map_err(|e| e.to_string())?;
    conn.set_buffer_limit(Some(LIMIT));
    let (mut outbound, mut inbound) = (VecDeque::new(), VecDeque::new());
    let mut eof = false;
    let mut data = [0; 32768];
    let result = (|| {
        while !stop.load(Ordering::Relaxed) {
            if outbound.len() < LIMIT && !eof {
                match local.read(&mut data) {
                    Ok(0) => eof = true,
                    Ok(n) => outbound.extend(&data[..n]),
                    Err(e) if pending(&e) => {}
                    Err(e) => return Err(e.to_string()),
                }
            }
            // rustls returns zero when its bounded plaintext buffer is full.
            // Flush encrypted output before retrying rather than treating it as EOF.
            drain_inner(&mut outbound, &mut conn.writer(), true)?;
            while conn.wants_write() {
                match conn.write_tls(&mut network) {
                    Ok(0) => break,
                    Ok(_) => {}
                    Err(e) if pending(&e) => break,
                    Err(e) => return Err(e.to_string()),
                }
            }
            // Consume buffered application data before asking rustls to accept
            // more records. A full plaintext buffer is normal backpressure.
            eof |= drain_plaintext(&mut conn, &mut inbound)?;
            drain(&mut inbound, &mut local)?;
            if inbound.len() < LIMIT && !eof && conn.wants_read() {
                match conn.read_tls(&mut network) {
                    Ok(0) => eof = true,
                    Ok(_) => {
                        conn.process_new_packets().map_err(|e| e.to_string())?;
                    }
                    Err(e) if pending(&e) => {}
                    Err(e) => return Err(e.to_string()),
                }
            }
            eof |= drain_plaintext(&mut conn, &mut inbound)?;
            drain(&mut inbound, &mut local)?;
            if eof && outbound.is_empty() && inbound.is_empty() && !conn.wants_write() {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        Ok(())
    })();
    let _ = network.shutdown(Shutdown::Both);
    let _ = local.shutdown(Shutdown::Both);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn queued_tls_plaintext_is_drained_before_reading_more_records() {
        use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
        fn pair() -> (TcpStream, TcpStream) {
            let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            (listener.accept().unwrap().0, client)
        }
        let (server_net, client_net) = pair();
        let (relay_local, mut consumer) = pair();
        server_net
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        consumer
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let pair = rcgen::generate_simple_self_signed(vec!["vnc-audio.local".into()]).unwrap();
        let config = rustls::ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(
                vec![CertificateDer::from(pair.cert.der().to_vec())],
                PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(pair.key_pair.serialize_der())),
            )
            .unwrap();
        let payload = vec![0x5au8; 2 * 1024 * 1024];
        let expected = payload.clone();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let sender = std::thread::spawn(move || {
            let mut stream = crate::audio::client_tls(client_net).unwrap();
            stream.write_all(&payload).unwrap();
            stream.flush().unwrap();
            let _ = done_rx.recv_timeout(Duration::from_secs(10));
        });
        let mut stream = rustls::StreamOwned::new(
            rustls::ServerConnection::new(Arc::new(config)).unwrap(),
            server_net,
        );
        while stream.conn.is_handshaking() {
            stream.conn.complete_io(&mut stream.sock).unwrap();
        }
        // A legitimate burst can fill rustls before the relay starts or before
        // its slow downstream has drained. This is backpressure, not disconnect.
        loop {
            match stream.conn.read_tls(&mut stream.sock) {
                Ok(n) => {
                    assert!(n > 0);
                    stream.conn.process_new_packets().unwrap();
                }
                Err(error)
                    if error.kind() == std::io::ErrorKind::Other
                        && error.to_string().contains("plaintext buffer full") =>
                {
                    break
                }
                Err(error) => panic!("Unexpected setup error: {error}"),
            }
        }
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let reader = std::thread::spawn(move || {
            let mut bytes = vec![0; expected.len()];
            let result = consumer.read_exact(&mut bytes);
            flag.store(true, Ordering::SeqCst);
            result.unwrap();
            assert_eq!(bytes, expected);
        });
        let result = tls(stream.conn.into(), stream.sock, relay_local, stop);
        let _ = done_tx.send(());
        let reader_result = reader.join();
        sender.join().unwrap();
        assert!(
            result.is_ok(),
            "Relay mistook backpressure for disconnect: {result:?}"
        );
        reader_result.unwrap();
    }
}
