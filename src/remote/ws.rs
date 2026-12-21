//! Pure-Rust RFC 6455 WebSocket framing, RFC 3174 SHA-1 handshake, and `ws://` + `wss://`
//! client transport (backed by `rustls` + `webpki-roots`, already in `Cargo.lock`).
use base64::Engine as _;
use rustls_pki_types::{CertificateDer, ServerName};
use std::{
    io::{self, Read, Write},
    net::TcpStream,
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
const MAX_WS_PAYLOAD: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WsMessage {
    Text(String),
    Ping(Vec<u8>),
    Pong(Vec<u8>),
    Close,
}

/// Pure-Rust SHA-1 (RFC 3174) used solely for RFC 6455 Sec-WebSocket-Accept.
pub fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h0: u32 = 0x67452301;
    let mut h1: u32 = 0xEFCDAB89;
    let mut h2: u32 = 0x98BADCFE;
    let mut h3: u32 = 0x10325476;
    let mut h4: u32 = 0xC3D2E1F0;

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }

        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (i, &word) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A827999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDCu32),
                _ => (b ^ c ^ d, 0xCA62C1D6u32),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }

    let mut out = [0u8; 20];
    for (i, h) in [h0, h1, h2, h3, h4].into_iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&h.to_be_bytes());
    }
    out
}

pub fn accept_key(sec_websocket_key: &str) -> String {
    let mut input = Vec::with_capacity(sec_websocket_key.len() + WS_GUID.len());
    input.extend_from_slice(sec_websocket_key.trim().as_bytes());
    input.extend_from_slice(WS_GUID.as_bytes());
    let digest = sha1(&input);
    base64::engine::general_purpose::STANDARD.encode(digest)
}

pub fn write_handshake(stream: &mut TcpStream, sec_websocket_key: &str) -> io::Result<()> {
    let accept = accept_key(sec_websocket_key);
    let response = format!(
        "HTTP/1.1 101 Switching Protocols\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Accept: {accept}\r\n\r\n"
    );
    stream.write_all(response.as_bytes())?;
    stream.flush()
}

pub fn encode_frame(opcode: u8, payload: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(payload.len() + 10);
    frame.push(0x80 | (opcode & 0x0F));
    let len = payload.len();
    if len <= 125 {
        frame.push(len as u8);
    } else if len <= 65_535 {
        frame.push(126);
        frame.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        frame.push(127);
        frame.extend_from_slice(&(len as u64).to_be_bytes());
    }
    frame.extend_from_slice(payload);
    frame
}

pub fn write_text(stream: &mut impl Write, text: &str) -> io::Result<()> {
    stream.write_all(&encode_frame(0x1, text.as_bytes()))?;
    stream.flush()
}

pub fn write_pong(stream: &mut impl Write, payload: &[u8]) -> io::Result<()> {
    let bounded = &payload[..payload.len().min(125)];
    stream.write_all(&encode_frame(0xA, bounded))?;
    stream.flush()
}

pub fn write_close(stream: &mut impl Write) -> io::Result<()> {
    stream.write_all(&encode_frame(0x8, &[]))?;
    stream.flush()
}

/// Encodes a client-to-server masked RFC 6455 frame.
#[cfg_attr(test, allow(dead_code))] // Used by the non-test rpc::run_cloud.
pub fn encode_client_frame(opcode: u8, payload: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(payload.len() + 14);
    frame.push(0x80 | (opcode & 0x0F));
    let len = payload.len();
    if len <= 125 {
        frame.push(0x80 | (len as u8));
    } else if len <= 65_535 {
        frame.push(0x80 | 126);
        frame.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        frame.push(0x80 | 127);
        frame.extend_from_slice(&(len as u64).to_be_bytes());
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0x55AA_33CC);
    let mask = [
        (nanos & 0xFF) as u8 ^ 0xA5,
        ((nanos >> 8) & 0xFF) as u8 ^ 0x5A,
        ((nanos >> 16) & 0xFF) as u8 ^ 0x3C,
        ((nanos >> 24) & 0xFF) as u8 ^ 0xC3,
    ];
    frame.extend_from_slice(&mask);
    for (i, b) in payload.iter().enumerate() {
        frame.push(b ^ mask[i % 4]);
    }
    frame
}

#[allow(dead_code)] // Retained for direct plain-TCP WebSocket client helpers & tests.
pub fn write_client_text(stream: &mut impl Write, text: &str) -> io::Result<()> {
    stream.write_all(&encode_client_frame(0x1, text.as_bytes()))?;
    stream.flush()
}

#[allow(dead_code)] // Retained for direct plain-TCP WebSocket client helpers & tests.
pub fn write_client_pong(stream: &mut impl Write, payload: &[u8]) -> io::Result<()> {
    let bounded = &payload[..payload.len().min(125)];
    stream.write_all(&encode_client_frame(0xA, bounded))?;
    stream.flush()
}

#[allow(dead_code)] // Retained for direct plain-TCP WebSocket client helpers & tests.
pub fn write_client_close(stream: &mut impl Write) -> io::Result<()> {
    stream.write_all(&encode_client_frame(0x8, &[]))?;
    stream.flush()
}

/// Performs an RFC 6455 client HTTP Upgrade handshake over an existing TCP stream.
#[allow(dead_code)] // Kept for direct plain-TCP callers & tests.
pub fn connect_client(
    host: &str,
    port: u16,
    path_and_query: &str,
    bearer_token: &str,
) -> io::Result<TcpStream> {
    let addr = format!("{host}:{port}");
    let mut stream = TcpStream::connect(&addr)?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(15)));
    let req = build_upgrade_request(host, port, false, path_and_query, bearer_token);
    stream.write_all(req.as_bytes())?;
    stream.flush()?;

    // Read HTTP response headers byte-by-byte until \r\n\r\n so we don't consume WS frames.
    let mut header_buf = Vec::with_capacity(256);
    let mut byte = [0u8; 1];
    while header_buf.len() < 8192 {
        stream.read_exact(&mut byte)?;
        header_buf.push(byte[0]);
        if header_buf.ends_with(b"\r\n\r\n") {
            break;
        }
    }
    validate_upgrade_response(&header_buf)?;
    let _ = stream.set_read_timeout(None);
    Ok(stream)
}

fn format_host_header(host: &str, port: u16, tls: bool) -> String {
    if (tls && port == 443) || (!tls && port == 80) {
        host.to_owned()
    } else {
        format!("{host}:{port}")
    }
}

fn build_upgrade_request(
    host: &str,
    port: u16,
    tls: bool,
    path_and_query: &str,
    bearer_token: &str,
) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(1);
    let key = base64::engine::general_purpose::STANDARD.encode(nanos.to_le_bytes());
    let host_header = format_host_header(host, port, tls);
    format!(
        "GET {path_and_query} HTTP/1.1\r\n\
         Host: {host_header}\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Key: {key}\r\n\
         Sec-WebSocket-Version: 13\r\n\
         Authorization: Bearer {bearer_token}\r\n\r\n"
    )
}

fn validate_upgrade_response(header_buf: &[u8]) -> io::Result<()> {
    let head = String::from_utf8_lossy(header_buf);
    if !head.starts_with("HTTP/1.1 101") && !head.starts_with("HTTP/1.0 101") {
        let first = head.lines().next().unwrap_or("Unexpected response");
        return Err(io::Error::new(
            io::ErrorKind::ConnectionRefused,
            format!("Cloud RPC WebSocket upgrade failed: {first}"),
        ));
    }
    Ok(())
}

/// Parses all `-----BEGIN CERTIFICATE-----` blocks from a PEM byte slice into DER certificates.
pub fn parse_pem_certificates(pem: &[u8]) -> Vec<CertificateDer<'static>> {
    let text = String::from_utf8_lossy(pem);
    let mut certs = Vec::new();
    let mut in_block = false;
    let mut b64 = String::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed == "-----BEGIN CERTIFICATE-----" {
            in_block = true;
            b64.clear();
        } else if trimmed == "-----END CERTIFICATE-----" && in_block {
            in_block = false;
            if let Ok(der) = base64::engine::general_purpose::STANDARD.decode(&b64) {
                certs.push(CertificateDer::from(der));
            }
            b64.clear();
        } else if in_block {
            b64.push_str(trimmed);
        }
    }
    certs
}

fn build_tls_client_config(extra_ca_pem: Option<&[u8]>) -> io::Result<Arc<rustls::ClientConfig>> {
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());

    // Best-effort system CA bundle (macOS / Linux) + corporate custom CA env vars.
    let mut ca_paths: Vec<String> = Vec::new();
    for var in ["PUI_CLOUD_CA_CERT", "SSL_CERT_FILE", "NODE_EXTRA_CA_CERTS"] {
        if let Ok(p) = std::env::var(var)
            && !p.trim().is_empty()
        {
            ca_paths.push(p);
        }
    }
    if cfg!(unix) {
        ca_paths.push("/etc/ssl/cert.pem".to_owned());
    }
    for path in ca_paths {
        if let Ok(bytes) = std::fs::read(&path) {
            for cert in parse_pem_certificates(&bytes) {
                let _ = roots.add(cert);
            }
        }
    }
    if let Some(pem) = extra_ca_pem {
        for cert in parse_pem_certificates(pem) {
            let _ = roots.add(cert);
        }
    }

    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| io::Error::other(format!("TLS config error: {e}")))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Arc::new(config))
}

#[derive(Debug)]
enum OutboundFrame {
    Text(String),
    Close,
}

/// Thread-safe handle for writing RFC 6455 frames to a full-duplex `ws://` or `wss://` client.
#[derive(Clone)]
pub struct WsClientWriter {
    tx: Sender<OutboundFrame>,
    #[cfg(unix)]
    wake_fd: Arc<WakePipeWriter>,
}

#[cfg(unix)]
struct WakePipeWriter(std::os::fd::RawFd);

#[cfg(unix)]
impl WakePipeWriter {
    fn wake(&self) {
        let byte = [1u8; 1];
        unsafe {
            let _ = libc::write(self.0, byte.as_ptr().cast(), 1);
        }
    }
}

#[cfg(unix)]
impl Drop for WakePipeWriter {
    fn drop(&mut self) {
        unsafe {
            libc::close(self.0);
        }
    }
}

#[cfg(unix)]
struct WakePipeReader(std::os::fd::RawFd);

#[cfg(unix)]
impl WakePipeReader {
    fn drain(&self) {
        let mut buf = [0u8; 64];
        loop {
            let n = unsafe { libc::read(self.0, buf.as_mut_ptr().cast(), buf.len()) };
            if n <= 0 {
                break;
            }
        }
    }
}

#[cfg(unix)]
impl Drop for WakePipeReader {
    fn drop(&mut self) {
        unsafe {
            libc::close(self.0);
        }
    }
}

#[cfg(unix)]
fn create_wake_pipe() -> io::Result<(WakePipeReader, Arc<WakePipeWriter>)> {
    let mut fds = [0 as libc::c_int; 2];
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    for fd in fds {
        unsafe {
            let flags = libc::fcntl(fd, libc::F_GETFL);
            if flags >= 0 {
                let _ = libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
            }
            let fd_flags = libc::fcntl(fd, libc::F_GETFD);
            if fd_flags >= 0 {
                let _ = libc::fcntl(fd, libc::F_SETFD, fd_flags | libc::FD_CLOEXEC);
            }
        }
    }
    Ok((WakePipeReader(fds[0]), Arc::new(WakePipeWriter(fds[1]))))
}

impl WsClientWriter {
    pub fn send_text(&self, text: String) -> io::Result<()> {
        self.tx
            .send(OutboundFrame::Text(text))
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "WebSocket client closed"))?;
        #[cfg(unix)]
        self.wake_fd.wake();
        Ok(())
    }

    pub fn close(&self) {
        let _ = self.tx.send(OutboundFrame::Close);
        #[cfg(unix)]
        self.wake_fd.wake();
    }
}

/// Guard owning the background I/O thread for a split [`WsClientConnection`].
pub struct WsClientHandle {
    writer: WsClientWriter,
    io_thread: Option<JoinHandle<()>>,
}

impl WsClientHandle {
    pub fn close_and_join(mut self) {
        self.writer.close();
        if let Some(handle) = self.io_thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for WsClientHandle {
    fn drop(&mut self) {
        self.writer.close();
        if let Some(handle) = self.io_thread.take() {
            let _ = handle.join();
        }
    }
}

/// Full-duplex RFC 6455 client connection supporting both `ws://` and `wss://` (TLS).
pub struct WsClientConnection {
    pub writer: WsClientWriter,
    pub incoming: Receiver<WsMessage>,
    io_thread: Option<JoinHandle<()>>,
}

impl WsClientConnection {
    pub fn split(self) -> (WsClientWriter, Receiver<WsMessage>, WsClientHandle) {
        let handle = WsClientHandle {
            writer: self.writer.clone(),
            io_thread: self.io_thread,
        };
        (self.writer, self.incoming, handle)
    }
}

/// Incremental RFC 6455 frame parser that consumes complete frames from `buf` and reassembles
/// fragmented Text frames across calls without losing partial trailing bytes.
struct IncrementalWsDecoder {
    buf: Vec<u8>,
    assembled: Vec<u8>,
    initial_opcode: Option<u8>,
}

impl IncrementalWsDecoder {
    fn new(initial_bytes: Vec<u8>) -> Self {
        Self {
            buf: initial_bytes,
            assembled: Vec::new(),
            initial_opcode: None,
        }
    }

    fn push(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    fn drain_messages(&mut self) -> io::Result<Vec<WsMessage>> {
        let mut out = Vec::new();
        loop {
            if self.buf.len() < 2 {
                break;
            }
            let b0 = self.buf[0];
            let b1 = self.buf[1];
            let fin = (b0 & 0x80) != 0;
            let opcode = b0 & 0x0F;
            let masked = (b1 & 0x80) != 0;
            let mut pos = 2usize;
            let mut len = (b1 & 0x7F) as usize;

            if len == 126 {
                if self.buf.len() < pos + 2 {
                    break;
                }
                len = u16::from_be_bytes([self.buf[pos], self.buf[pos + 1]]) as usize;
                pos += 2;
            } else if len == 127 {
                if self.buf.len() < pos + 8 {
                    break;
                }
                let raw = u64::from_be_bytes(self.buf[pos..pos + 8].try_into().unwrap());
                if raw > MAX_WS_PAYLOAD as u64 {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "WebSocket frame too large",
                    ));
                }
                len = raw as usize;
                pos += 8;
            }
            if len > MAX_WS_PAYLOAD {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "WebSocket frame too large",
                ));
            }
            let mask_len = if masked { 4 } else { 0 };
            if self.buf.len() < pos + mask_len + len {
                break;
            }

            let mut payload = self.buf[pos + mask_len..pos + mask_len + len].to_vec();
            if masked {
                let mask = &self.buf[pos..pos + 4];
                for (i, b) in payload.iter_mut().enumerate() {
                    *b ^= mask[i % 4];
                }
            }
            self.buf.drain(..pos + mask_len + len);

            match opcode {
                0x8 => {
                    out.push(WsMessage::Close);
                    break;
                }
                0x9 => out.push(WsMessage::Ping(payload)),
                0xA => out.push(WsMessage::Pong(payload)),
                0x0..=0x2 => {
                    if opcode != 0x0 {
                        self.initial_opcode = Some(opcode);
                    }
                    if self.assembled.len() + payload.len() > MAX_WS_PAYLOAD {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "Fragmented WebSocket message too large",
                        ));
                    }
                    self.assembled.extend_from_slice(&payload);
                    if fin {
                        let msg_bytes = std::mem::take(&mut self.assembled);
                        let kind = self.initial_opcode.take().unwrap_or(0x1);
                        if kind == 0x1 {
                            let text = String::from_utf8(msg_bytes).map_err(|_| {
                                io::Error::new(io::ErrorKind::InvalidData, "Invalid UTF-8")
                            })?;
                            out.push(WsMessage::Text(text));
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(out)
    }
}

enum ClientTransport {
    Plain {
        tcp: TcpStream,
        out_buf: Vec<u8>,
    },
    Tls {
        tcp: TcpStream,
        tls: Box<rustls::ClientConnection>,
    },
}

impl ClientTransport {
    fn tcp(&self) -> &TcpStream {
        match self {
            Self::Plain { tcp, .. } | Self::Tls { tcp, .. } => tcp,
        }
    }

    fn wants_write(&self) -> bool {
        match self {
            Self::Plain { out_buf, .. } => !out_buf.is_empty(),
            Self::Tls { tls, .. } => tls.wants_write(),
        }
    }

    fn queue_bytes(&mut self, data: &[u8]) -> io::Result<()> {
        match self {
            Self::Plain { out_buf, .. } => {
                out_buf.extend_from_slice(data);
                Ok(())
            }
            Self::Tls { tls, .. } => {
                tls.writer().write_all(data)?;
                Ok(())
            }
        }
    }

    fn flush_write(&mut self) -> io::Result<()> {
        match self {
            Self::Plain { tcp, out_buf } => {
                while !out_buf.is_empty() {
                    match tcp.write(out_buf) {
                        Ok(0) => {
                            return Err(io::Error::new(
                                io::ErrorKind::WriteZero,
                                "Socket closed while writing",
                            ));
                        }
                        Ok(n) => {
                            out_buf.drain(..n);
                        }
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        Err(e) => return Err(e),
                    }
                }
                Ok(())
            }
            Self::Tls { tcp, tls } => {
                while tls.wants_write() {
                    match tls.write_tls(tcp) {
                        Ok(0) => break,
                        Ok(_) => {}
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        Err(e) => return Err(e),
                    }
                }
                Ok(())
            }
        }
    }

    /// Reads available plaintext bytes from the socket. Returns `Ok(true)` on clean EOF.
    fn read_plaintext(&mut self, into: &mut IncrementalWsDecoder) -> io::Result<bool> {
        match self {
            Self::Plain { tcp, .. } => {
                let mut tmp = [0u8; 8192];
                loop {
                    match tcp.read(&mut tmp) {
                        Ok(0) => return Ok(true),
                        Ok(n) => into.push(&tmp[..n]),
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(false),
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        Err(e) => return Err(e),
                    }
                }
            }
            Self::Tls { tcp, tls } => {
                let mut eof = false;
                loop {
                    match tls.read_tls(tcp) {
                        Ok(0) => {
                            eof = true;
                            break;
                        }
                        Ok(_) => {
                            tls.process_new_packets().map_err(|e| {
                                io::Error::new(
                                    io::ErrorKind::InvalidData,
                                    format!("TLS error: {e}"),
                                )
                            })?;
                        }
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        Err(e) => return Err(e),
                    }
                }
                let mut tmp = [0u8; 8192];
                loop {
                    match tls.reader().read(&mut tmp) {
                        Ok(0) => break,
                        Ok(n) => into.push(&tmp[..n]),
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => {
                            eof = true;
                            break;
                        }
                        Err(e) => return Err(e),
                    }
                }
                Ok(eof)
            }
        }
    }
}

/// Connects a full-duplex RFC 6455 WebSocket client over either `ws://` (`tls = false`) or
/// `wss://` (`tls = true`) with standard system + Mozilla root certificates.
pub fn connect_cloud_client(
    host: &str,
    port: u16,
    path_and_query: &str,
    bearer_token: &str,
    tls: bool,
) -> io::Result<WsClientConnection> {
    connect_cloud_client_with_ca(host, port, path_and_query, bearer_token, tls, None)
}

/// Same as [`connect_cloud_client`], optionally trusting additional PEM CA certificates.
pub fn connect_cloud_client_with_ca(
    host: &str,
    port: u16,
    path_and_query: &str,
    bearer_token: &str,
    tls: bool,
    extra_ca_pem: Option<&[u8]>,
) -> io::Result<WsClientConnection> {
    let addr = format!("{host}:{port}");
    let mut tcp = TcpStream::connect(&addr)?;
    let _ = tcp.set_read_timeout(Some(Duration::from_secs(15)));
    let _ = tcp.set_write_timeout(Some(Duration::from_secs(15)));

    let req = build_upgrade_request(host, port, tls, path_and_query, bearer_token);

    let (mut transport, initial_bytes) = if tls {
        let tls_cfg = build_tls_client_config(extra_ca_pem)?;
        let server_name = ServerName::try_from(host.to_owned()).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("Invalid TLS host name: {host}"),
            )
        })?;
        let mut conn = rustls::ClientConnection::new(tls_cfg, server_name)
            .map_err(|e| io::Error::other(format!("TLS init failed: {e}")))?;
        {
            let mut tls_stream = rustls::Stream::new(&mut conn, &mut tcp);
            tls_stream.write_all(req.as_bytes())?;
            tls_stream.flush()?;

            let mut buf = Vec::with_capacity(512);
            let mut tmp = [0u8; 1024];
            let header_end = loop {
                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    break pos + 4;
                }
                if buf.len() >= 8192 {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "WebSocket upgrade response headers too large",
                    ));
                }
                let n = tls_stream.read(&mut tmp)?;
                if n == 0 {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "Connection closed during TLS WebSocket upgrade",
                    ));
                }
                buf.extend_from_slice(&tmp[..n]);
            };
            validate_upgrade_response(&buf[..header_end])?;
            let leftover = buf[header_end..].to_vec();
            (
                ClientTransport::Tls {
                    tcp,
                    tls: Box::new(conn),
                },
                leftover,
            )
        }
    } else {
        tcp.write_all(req.as_bytes())?;
        tcp.flush()?;

        let mut header_buf = Vec::with_capacity(256);
        let mut byte = [0u8; 1];
        while header_buf.len() < 8192 {
            tcp.read_exact(&mut byte)?;
            header_buf.push(byte[0]);
            if header_buf.ends_with(b"\r\n\r\n") {
                break;
            }
        }
        validate_upgrade_response(&header_buf)?;
        (
            ClientTransport::Plain {
                tcp,
                out_buf: Vec::new(),
            },
            Vec::new(),
        )
    };

    let _ = transport.tcp().set_read_timeout(None);
    let _ = transport.tcp().set_write_timeout(None);
    transport.tcp().set_nonblocking(true)?;

    let (out_tx, out_rx) = mpsc::channel::<OutboundFrame>();
    let (in_tx, in_rx) = mpsc::channel::<WsMessage>();

    #[cfg(unix)]
    let (wake_rx, wake_tx) = create_wake_pipe()?;

    let io_thread = thread::spawn(move || {
        let mut decoder = IncrementalWsDecoder::new(initial_bytes);
        let mut closing = false;

        // Immediately emit any frames that arrived alongside the HTTP 101 headers.
        if let Ok(initial_msgs) = decoder.drain_messages() {
            for msg in initial_msgs {
                match msg {
                    WsMessage::Ping(payload) => {
                        let bounded = &payload[..payload.len().min(125)];
                        let _ = transport.queue_bytes(&encode_client_frame(0xA, bounded));
                    }
                    WsMessage::Close => {
                        let _ = in_tx.send(WsMessage::Close);
                        return;
                    }
                    other => {
                        if in_tx.send(other).is_err() {
                            return;
                        }
                    }
                }
            }
        }

        loop {
            // Drain any queued outbound frames from the caller.
            while let Ok(frame) = out_rx.try_recv() {
                match frame {
                    OutboundFrame::Text(text) => {
                        if transport
                            .queue_bytes(&encode_client_frame(0x1, text.as_bytes()))
                            .is_err()
                        {
                            closing = true;
                            break;
                        }
                    }
                    OutboundFrame::Close => {
                        let _ = transport.queue_bytes(&encode_client_frame(0x8, &[]));
                        closing = true;
                        break;
                    }
                }
            }

            if transport.flush_write().is_err() {
                break;
            }
            if closing && !transport.wants_write() {
                break;
            }

            #[cfg(unix)]
            {
                use std::os::fd::AsRawFd;
                let tcp_events = if transport.wants_write() {
                    libc::POLLIN | libc::POLLOUT
                } else {
                    libc::POLLIN
                };
                let mut pfds = [
                    libc::pollfd {
                        fd: transport.tcp().as_raw_fd(),
                        events: tcp_events,
                        revents: 0,
                    },
                    libc::pollfd {
                        fd: wake_rx.0,
                        events: libc::POLLIN,
                        revents: 0,
                    },
                ];
                let rc = unsafe { libc::poll(pfds.as_mut_ptr(), 2, 1000) };
                if rc < 0 {
                    let err = io::Error::last_os_error();
                    if err.kind() == io::ErrorKind::Interrupted {
                        continue;
                    }
                    break;
                }
                if (pfds[1].revents & libc::POLLIN) != 0 {
                    wake_rx.drain();
                }
                if (pfds[0].revents & (libc::POLLERR | libc::POLLNVAL)) != 0 {
                    break;
                }
                if (pfds[0].revents & libc::POLLOUT) != 0 && transport.flush_write().is_err() {
                    break;
                }
                if (pfds[0].revents & (libc::POLLIN | libc::POLLHUP)) != 0 {
                    match transport.read_plaintext(&mut decoder) {
                        Ok(eof) => {
                            match decoder.drain_messages() {
                                Ok(msgs) => {
                                    for msg in msgs {
                                        match msg {
                                            WsMessage::Ping(payload) => {
                                                let bounded = &payload[..payload.len().min(125)];
                                                let _ = transport.queue_bytes(
                                                    &encode_client_frame(0xA, bounded),
                                                );
                                                let _ = transport.flush_write();
                                            }
                                            WsMessage::Close => {
                                                let _ = in_tx.send(WsMessage::Close);
                                                closing = true;
                                                break;
                                            }
                                            other => {
                                                if in_tx.send(other).is_err() {
                                                    closing = true;
                                                    break;
                                                }
                                            }
                                        }
                                    }
                                }
                                Err(_) => break,
                            }
                            if eof || closing {
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                }
            }

            #[cfg(not(unix))]
            {
                match transport.read_plaintext(&mut decoder) {
                    Ok(eof) => {
                        if let Ok(msgs) = decoder.drain_messages() {
                            for msg in msgs {
                                match msg {
                                    WsMessage::Ping(payload) => {
                                        let bounded = &payload[..payload.len().min(125)];
                                        let _ = transport
                                            .queue_bytes(&encode_client_frame(0xA, bounded));
                                    }
                                    WsMessage::Close => {
                                        let _ = in_tx.send(WsMessage::Close);
                                        closing = true;
                                        break;
                                    }
                                    other => {
                                        if in_tx.send(other).is_err() {
                                            closing = true;
                                            break;
                                        }
                                    }
                                }
                            }
                        } else {
                            break;
                        }
                        if eof || closing {
                            break;
                        }
                    }
                    Err(_) => break,
                }
                thread::sleep(Duration::from_millis(10));
            }
        }

        let _ = transport.tcp().shutdown(std::net::Shutdown::Both);
    });

    Ok(WsClientConnection {
        writer: WsClientWriter {
            tx: out_tx,
            #[cfg(unix)]
            wake_fd: wake_tx,
        },
        incoming: in_rx,
        io_thread: Some(io_thread),
    })
}

pub fn read_message(stream: &mut impl Read) -> io::Result<WsMessage> {
    let mut assembled = Vec::new();
    let mut initial_opcode: Option<u8> = None;

    loop {
        let mut header = [0u8; 2];
        stream.read_exact(&mut header)?;
        let fin = (header[0] & 0x80) != 0;
        let opcode = header[0] & 0x0F;
        let masked = (header[1] & 0x80) != 0;
        let mut len = (header[1] & 0x7F) as u64;

        if len == 126 {
            let mut ext = [0u8; 2];
            stream.read_exact(&mut ext)?;
            len = u16::from_be_bytes(ext) as u64;
        } else if len == 127 {
            let mut ext = [0u8; 8];
            stream.read_exact(&mut ext)?;
            len = u64::from_be_bytes(ext);
        }

        if len as usize > MAX_WS_PAYLOAD
            || assembled.len().saturating_add(len as usize) > MAX_WS_PAYLOAD
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "WebSocket payload exceeds limit",
            ));
        }

        let mask = if masked {
            let mut m = [0u8; 4];
            stream.read_exact(&mut m)?;
            Some(m)
        } else {
            None
        };

        let mut payload = vec![0u8; len as usize];
        stream.read_exact(&mut payload)?;
        if let Some(m) = mask {
            for (i, b) in payload.iter_mut().enumerate() {
                *b ^= m[i % 4];
            }
        }

        match opcode {
            0x8 => return Ok(WsMessage::Close),
            0x9 => return Ok(WsMessage::Ping(payload)),
            0xA => return Ok(WsMessage::Pong(payload)),
            0x1 | 0x2 => {
                if initial_opcode.is_some() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "Unexpected new data frame during fragmentation",
                    ));
                }
                initial_opcode = Some(opcode);
                assembled.extend_from_slice(&payload);
                if fin {
                    let text = String::from_utf8(assembled).map_err(|_| {
                        io::Error::new(io::ErrorKind::InvalidData, "Invalid UTF-8 in WS message")
                    })?;
                    return Ok(WsMessage::Text(text));
                }
            }
            0x0 => {
                if initial_opcode.is_none() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "Unexpected continuation frame",
                    ));
                }
                assembled.extend_from_slice(&payload);
                if fin {
                    let text = String::from_utf8(assembled).map_err(|_| {
                        io::Error::new(io::ErrorKind::InvalidData, "Invalid UTF-8 in WS message")
                    })?;
                    return Ok(WsMessage::Text(text));
                }
            }
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Unsupported WebSocket opcode",
                ));
            }
        }
    }
}
