use super::*;
use crate::protocol::{InlineVisual, Message, SlashCommand, Tool};
use std::{
    io::{Read, Write},
    net::TcpStream,
    time::Duration,
};

#[test]
fn sha1_matches_rfc3174_and_rfc6455_accept_key() {
    let hex = |bytes: [u8; 20]| -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() };
    assert_eq!(
        hex(ws::sha1(b"")),
        "da39a3ee5e6b4b0d3255bfef95601890afd80709"
    );
    assert_eq!(
        hex(ws::sha1(b"abc")),
        "a9993e364706816aba3e25717850c26c9cd0d89d"
    );
    assert_eq!(
        ws::accept_key("dGhlIHNhbXBsZSBub25jZQ=="),
        "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
    );
}

#[test]
fn websocket_frame_encode_and_masked_decode_roundtrip() {
    let payload = "hello from pui mobile 🚀";
    let mut masked = vec![0x81u8, 0x80 | (payload.len() as u8)];
    let mask = [0x12, 0x34, 0x56, 0x78];
    masked.extend_from_slice(&mask);
    for (i, b) in payload.as_bytes().iter().enumerate() {
        masked.push(b ^ mask[i % 4]);
    }
    let mut cursor = std::io::Cursor::new(masked);
    assert_eq!(
        ws::read_message(&mut cursor).unwrap(),
        ws::WsMessage::Text(payload.to_owned())
    );

    let encoded = ws::encode_frame(0x1, payload.as_bytes());
    let mut cursor2 = std::io::Cursor::new(encoded);
    assert_eq!(
        ws::read_message(&mut cursor2).unwrap(),
        ws::WsMessage::Text(payload.to_owned())
    );
}

#[test]
fn tailscale_ip_range_and_pairing_uri_work() {
    assert!(tailscale::is_tailscale_ipv4(Ipv4Addr::new(100, 64, 0, 1)));
    assert!(tailscale::is_tailscale_ipv4(Ipv4Addr::new(100, 101, 42, 7)));
    assert!(tailscale::is_tailscale_ipv4(Ipv4Addr::new(
        100, 127, 255, 254
    )));
    assert!(!tailscale::is_tailscale_ipv4(Ipv4Addr::new(
        100, 63, 255, 255
    )));
    assert!(!tailscale::is_tailscale_ipv4(Ipv4Addr::new(100, 128, 0, 1)));
    assert!(!tailscale::is_tailscale_ipv4(Ipv4Addr::new(
        192, 168, 1, 10
    )));

    let uri = tailscale::pairing_uri("100.88.12.3", 4817, "abc123", "Shai's Mac", false);
    assert!(uri.starts_with("pui://pair?v=1&host=100.88.12.3&port=4817&token=abc123"));
    assert!(uri.contains("name=Shai%27s%20Mac"));
    assert!(uri.ends_with("&tls=0"));
}

#[test]
fn qr_encoder_produces_valid_matrix_for_pairing_uri() {
    let token = generate_token();
    let uri = tailscale::pairing_uri("100.88.12.3", 4817, &token, "Shai MacBook Pro", false);
    let matrix = qr::encode(&uri).expect("pairing URI should fit in QR versions 1..=10");
    assert!(matrix.size >= 21 && (matrix.size - 17) % 4 == 0);
    assert_eq!(matrix.modules.len(), matrix.size * matrix.size);
    // Top-left finder pattern center (3,3) and corners (0,0), (6,6) must be dark.
    assert!(matrix.get(0, 0));
    assert!(matrix.get(3, 3));
    assert!(matrix.get(6, 6));
    assert!(!matrix.get(1, 1));
    // Dark module at (8, size - 8).
    assert!(matrix.get(8, matrix.size - 8));

    #[cfg(target_os = "macos")]
    {
        let quiet = 4usize;
        let scale = 6u32;
        let dim = ((matrix.size + quiet * 2) as u32) * scale;
        let mut img = image::GrayImage::from_pixel(dim, dim, image::Luma([255u8]));
        for y in 0..matrix.size {
            for x in 0..matrix.size {
                if matrix.get(x, y) {
                    for dy in 0..scale {
                        for dx in 0..scale {
                            img.put_pixel(
                                ((x + quiet) as u32) * scale + dx,
                                ((y + quiet) as u32) * scale + dy,
                                image::Luma([0u8]),
                            );
                        }
                    }
                }
            }
        }
        let png_path =
            std::env::temp_dir().join(format!("pui-qr-verify-{}.png", uuid::Uuid::new_v4()));
        img.save(&png_path).unwrap();
        let output = std::process::Command::new("swift")
            .args([
                "-e",
                &format!(
                    r#"import Foundation; import CoreImage; let url = URL(fileURLWithPath: "{}"); let ci = CIImage(contentsOf: url)!; let det = CIDetector(ofType: CIDetectorTypeQRCode, context: nil, options: [CIDetectorAccuracy: CIDetectorAccuracyHigh])!; let feats = det.features(in: ci) as? [CIQRCodeFeature] ?? []; print(feats.first?.messageString ?? "DECODE_FAILED")"#,
                    png_path.display()
                ),
            ])
            .output()
            .expect("run swift qr decoder");
        let _ = std::fs::remove_file(&png_path);
        let decoded = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        assert_eq!(
            decoded, uri,
            "CoreImage must decode the generated QR code identically"
        );
    }
}

#[test]
fn session_origin_roundtrips_through_jsonl_entry() {
    let origin = SessionOrigin {
        platform: OriginPlatform::Android,
        device: Some("Pixel 9 Pro".into()),
        client: Some("pui-mobile".into()),
        created_at: Some(1_763_913_600_000),
    };
    let entry = origin.custom_jsonl_entry();
    let parsed = SessionOrigin::from_jsonl_entry(&entry).expect("parse origin");
    assert_eq!(parsed, origin);
    assert_eq!(parsed.badge_tooltip(), "Started from Android (Pixel 9 Pro)");
}

#[test]
fn slack_session_origin_roundtrips_and_formats_clean_tooltip() {
    let dm_origin = SessionOrigin {
        platform: OriginPlatform::Slack,
        device: Some("Slack (DM)".into()),
        client: Some("pui-slack-hub".into()),
        created_at: Some(1_763_913_600_000),
    };
    assert!(dm_origin.platform.is_remote());
    assert_eq!(dm_origin.badge_tooltip(), "Started from Slack (DM)");

    let entry = dm_origin.custom_jsonl_entry();
    let parsed = SessionOrigin::from_jsonl_entry(&entry).expect("parse slack origin");
    assert_eq!(parsed, dm_origin);

    let channel_origin = SessionOrigin {
        platform: OriginPlatform::Slack,
        device: Some("Slack (#C01ENG)".into()),
        client: Some("pui-slack-hub".into()),
        created_at: None,
    };
    assert_eq!(
        channel_origin.badge_tooltip(),
        "Started from Slack (#C01ENG)"
    );

    let bare_origin = SessionOrigin {
        platform: OriginPlatform::Slack,
        device: Some("Slack".into()),
        client: None,
        created_at: None,
    };
    assert_eq!(bare_origin.badge_tooltip(), "Started from Slack");
}

fn send_http(addr: SocketAddr, request: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(addr).expect("connect remote server");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    stream.write_all(request.as_bytes()).unwrap();
    stream.flush().unwrap();
    let mut raw = Vec::new();
    let _ = stream.read_to_end(&mut raw);
    let text = String::from_utf8_lossy(&raw).into_owned();
    let status = text
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .unwrap_or(0);
    let body = text
        .split_once("\r\n\r\n")
        .map(|(_, b)| b.to_owned())
        .unwrap_or_default();
    (status, body)
}

#[test]
fn live_server_auth_sessions_completions_files_and_ws_push() {
    let dir = std::env::temp_dir().join(format!("pui-remote-test-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/main.rs"), "fn main() {}\n").unwrap();
    std::fs::write(dir.join("report.html"), "<h1>Hi</h1>").unwrap();
    let outside = std::env::temp_dir().join(format!("pui-outside-{}.txt", uuid::Uuid::new_v4()));
    std::fs::write(&outside, "secret").unwrap();

    let token = "test-secret-token-0123456789abcdef0123456789abcdef";
    let mut server = RemoteServer::new(
        RemoteConfig {
            enabled: false,
            bind_mode: BindMode::Localhost,
            port: 0,
            token: token.into(),
            host_name: "Test Mac".into(),
            use_tls_in_qr: false,
            public_host: String::new(),
            cloud_host: Some(crate::remote::CloudHostConfig {
                name: "pui-cloud".into(),
                host: "100.64.0.9".into(),
                port: 4817,
                token: "cloud-token".into(),
                tls: false,
            }),
        },
        || {},
    );
    // Start directly on ephemeral localhost port (0).
    server.config.enabled = true;
    server.config.port = 0;
    server.start_listener();
    let addr = server.bound_addr.expect("ephemeral bind");

    let mut msg = Message {
        role: "assistant".into(),
        text: "Done".into(),
        ..Default::default()
    };
    msg.tools.push(Tool {
        id: "t1".into(),
        name: "pui_visual".into(),
        visual: Some(InlineVisual {
            title: "Demo Card".into(),
            html: "<div>ok</div>".into(),
            height: Some(240),
        }),
        ..Default::default()
    });
    let (artifacts, allowed_artifacts) = extract_artifacts(&[msg.clone()]);
    assert_eq!(artifacts.len(), 1);
    assert_eq!(artifacts[0].kind, "visual_html");

    let session_path = "/sessions/s1.jsonl".to_owned();
    let mut details = BTreeMap::new();
    details.insert(
        session_path.clone(),
        SessionDetail {
            path: session_path.clone(),
            title: "Phone chat".into(),
            cwd: dir.to_string_lossy().into_owned(),
            project: dir.to_string_lossy().into_owned(),
            status: "Idle".into(),
            ready: true,
            origin: SessionOrigin {
                platform: OriginPlatform::Android,
                device: Some("Pixel 9".into()),
                client: Some("pui-mobile".into()),
                created_at: None,
            },
            messages: vec![msg],
            commands: vec![SlashCommand {
                name: "review".into(),
                description: Some("Review code".into()),
            }],
            artifacts,
            revision: 1,
            ..Default::default()
        },
    );
    server.update_snapshot(RemoteSnapshot {
        revision: 1,
        host_name: "Test Mac".into(),
        tailscale_ip: Some("100.64.0.9".into()),
        active_path: Some(session_path.clone()),
        projects: vec![dir.clone()],
        sessions: vec![SessionSummary {
            path: session_path.clone(),
            title: "Phone chat".into(),
            project: dir.to_string_lossy().into_owned(),
            project_name: "pui-remote-test".into(),
            cwd: dir.to_string_lossy().into_owned(),
            status: "Idle".into(),
            busy: false,
            unread: false,
            has_pending_dialog: false,
            model: "claude-sonnet".into(),
            modified_ms: 1000,
            created_ms: Some(900),
            origin: SessionOrigin {
                platform: OriginPlatform::Android,
                device: Some("Pixel 9".into()),
                client: Some("pui-mobile".into()),
                created_at: None,
            },
            parent_session: None,
            pinned: false,
            is_active: true,
        }],
        details,
        allowed_artifacts,
        usage: crate::usage::CachedUsage {
            providers: vec![crate::usage::ProviderUsage {
                id: "anthropic".into(),
                name: "Claude".into(),
                plan: Some("Max".into()),
                windows: vec![crate::usage::UsageWindow {
                    label: "Current session".into(),
                    used: 24.0,
                    resets: Some(1_763_920_000_000.0),
                    detail: None,
                }],
                models: Vec::new(),
                notes: Vec::new(),
                error: None,
            }],
            ..Default::default()
        },
    });

    // 1. Unauthenticated /v1/health succeeds, /v1/sessions fails with 401.
    let (code, body) = send_http(addr, "GET /v1/health HTTP/1.1\r\nHost: localhost\r\n\r\n");
    assert_eq!(code, 200);
    assert!(body.contains("\"protocol_version\":1"));

    let (code, _) = send_http(addr, "GET /v1/sessions HTTP/1.1\r\nHost: localhost\r\n\r\n");
    assert_eq!(code, 401);

    // 2. Authenticated /v1/sessions returns Android origin.
    let (code, body) = send_http(
        addr,
        &format!(
            "GET /v1/sessions HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {token}\r\n\r\n"
        ),
    );
    assert_eq!(code, 200);
    assert!(body.contains("\"platform\":\"android\""));
    assert!(body.contains("Pixel 9"));

    // 2a. Authenticated /v1/info advertises the linked cloud host to paired phones.
    let (code, body) = send_http(
        addr,
        &format!(
            "GET /v1/info HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {token}\r\n\r\n"
        ),
    );
    assert_eq!(code, 200);
    assert!(body.contains("\"linked_hosts\""));
    assert!(body.contains("\"host\":\"100.64.0.9\""));
    assert!(body.contains("\"token\":\"cloud-token\""));

    // 2b. Authenticated /v1/usage returns per-provider rate limits.
    let (code, body) = send_http(
        addr,
        &format!(
            "GET /v1/usage HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {token}\r\n\r\n"
        ),
    );
    assert_eq!(code, 200);
    assert!(body.contains("\"name\":\"Claude\""));
    assert!(body.contains("\"label\":\"Current session\""));

    // 3. Slash command completions include both Pui local commands and Pi commands.
    let (code, body) = send_http(
        addr,
        &format!(
            "GET /v1/completions/commands?path={}&q= HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {token}\r\n\r\n",
            http::percent_encode(&session_path)
        ),
    );
    assert_eq!(code, 200);
    assert!(body.contains("\"name\":\"compact\""));
    assert!(body.contains("\"name\":\"review\""));

    // 4. @ file mention completions & file tree & traversal rejection.
    let cwd_q = http::percent_encode(&dir.to_string_lossy());
    let (code, body) = send_http(
        addr,
        &format!(
            "GET /v1/completions/files?cwd={cwd_q}&q=main HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {token}\r\n\r\n"
        ),
    );
    assert_eq!(code, 200);
    assert!(body.contains("src/main.rs"));

    let (code, body) = send_http(
        addr,
        &format!(
            "GET /v1/files/content?cwd={cwd_q}&path=src/main.rs HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {token}\r\n\r\n"
        ),
    );
    assert_eq!(code, 200);
    assert!(body.contains("fn main()"));

    let (code, _) = send_http(
        addr,
        &format!(
            "GET /v1/files/content?cwd={cwd_q}&path=../{} HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {token}\r\n\r\n",
            outside.file_name().unwrap().to_string_lossy()
        ),
    );
    assert_eq!(code, 403);

    // 5. POST /v1/sessions queues CreateSession with Android origin.
    let payload = json!({
        "cwd": dir.to_string_lossy(),
        "permission_mode": "auto",
        "prompt": "Hello from phone",
        "origin": { "platform": "android", "device": "Pixel 9", "client": "pui-mobile" }
    })
    .to_string();
    let (code, _) = send_http(
        addr,
        &format!(
            "POST /v1/sessions HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{payload}",
            payload.len()
        ),
    );
    assert_eq!(code, 202);
    match server.cmds.try_recv().expect("queued create command") {
        RemoteCommand::CreateSession { origin, prompt, .. } => {
            assert_eq!(origin.platform, OriginPlatform::Android);
            assert_eq!(origin.device.as_deref(), Some("Pixel 9"));
            assert_eq!(prompt.as_deref(), Some("Hello from phone"));
        }
        other => panic!("unexpected command: {other:?}"),
    }

    // 6. WebSocket handshake receives hello + initial sessions_updated.
    let mut ws_stream = TcpStream::connect(addr).unwrap();
    ws_stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let upgrade = format!(
        "GET /v1/ws?token={token} HTTP/1.1\r\n\
         Host: localhost\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
         Sec-WebSocket-Version: 13\r\n\r\n"
    );
    ws_stream.write_all(upgrade.as_bytes()).unwrap();
    let mut hdr = Vec::new();
    let mut b = [0u8; 1];
    while !hdr.ends_with(b"\r\n\r\n") {
        ws_stream.read_exact(&mut b).unwrap();
        hdr.push(b[0]);
    }
    let hdr_str = String::from_utf8_lossy(&hdr);
    assert!(hdr_str.contains("101 Switching Protocols"));
    assert!(hdr_str.contains("s3pPLMBiTxaQ9kYGzzhZRbK+xOo="));

    let msg1 = ws::read_message(&mut ws_stream).unwrap();
    let msg2 = ws::read_message(&mut ws_stream).unwrap();
    match (msg1, msg2) {
        (ws::WsMessage::Text(hello), ws::WsMessage::Text(sessions)) => {
            assert!(hello.contains("\"type\":\"hello\""));
            assert!(sessions.contains("\"type\":\"sessions_updated\""));
            assert!(sessions.contains("Phone chat"));
        }
        other => panic!("unexpected WS messages: {other:?}"),
    }

    server.stop_listener();
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_file(&outside);
}

#[test]
fn notifications_fire_on_finish_approval_and_questions_without_duplicates() {
    let mut cfg = RemoteConfig {
        enabled: true,
        bind_mode: BindMode::Localhost,
        port: 0,
        host_name: "Test Mac".into(),
        ..Default::default()
    };
    cfg.ensure_populated();
    let mut server = RemoteServer::new(cfg, || {});
    let path = "/tmp/notify-test.jsonl".to_owned();

    let make_snap = |rev: u64, busy: bool, text: &str, dialogs: Vec<Value>| {
        let mut details = BTreeMap::new();
        details.insert(
            path.clone(),
            SessionDetail {
                path: path.clone(),
                title: "Build mobile app".into(),
                busy,
                messages: if text.is_empty() {
                    Vec::new()
                } else {
                    vec![crate::protocol::Message {
                        role: "assistant".into(),
                        text: text.into(),
                        ..Default::default()
                    }]
                },
                dialogs,
                revision: rev,
                ..Default::default()
            },
        );
        RemoteSnapshot {
            revision: rev,
            host_name: "Test Mac".into(),
            active_path: Some(path.clone()),
            details,
            ..Default::default()
        }
    };

    // 1. Initial priming snapshot emits nothing even if a chat is already busy.
    let n0 = server.collect_notifications(&make_snap(1, true, "", vec![]));
    assert!(n0.is_empty());

    // 2. Approval dialog appears -> emits one "approval" notification.
    let approval = json!({
        "id": "dlg-1",
        "method": "confirm",
        "title": "Allow bash?",
        "message": "Run cargo test"
    });
    let n1 = server.collect_notifications(&make_snap(2, true, "", vec![approval.clone()]));
    assert_eq!(n1.len(), 1);
    assert_eq!(n1[0].kind, "approval");
    assert_eq!(n1[0].body, "Allow bash?");
    assert_eq!(n1[0].dialog_id.as_deref(), Some("dlg-1"));
    assert_eq!(n1[0].dialog_method.as_deref(), Some("confirm"));

    // Repeated snapshot with same dialog emits zero duplicates.
    let n1_dup = server.collect_notifications(&make_snap(3, true, "", vec![approval]));
    assert!(n1_dup.is_empty());

    // 3. pui_ask_questions dialog appears -> emits "question" with first question text.
    let q_payload = json!({
        "schema": "pui.questions.v1",
        "questions": [{ "id": "q1", "question": "Which push approach?" }]
    })
    .to_string();
    let q_dlg = json!({
        "id": "dlg-2",
        "method": "pui_ask_questions",
        "title": "Questions",
        "message": q_payload
    });
    let n2 = server.collect_notifications(&make_snap(4, true, "", vec![q_dlg]));
    assert_eq!(n2.len(), 1);
    assert_eq!(n2[0].kind, "question");
    assert_eq!(n2[0].body, "Which push approach?");

    // 4. Busy transitions true -> false with reply -> emits "finished".
    let n3 = server.collect_notifications(&make_snap(
        5,
        false,
        "All done! Push notifications are wired up.",
        vec![],
    ));
    assert_eq!(n3.len(), 1);
    assert_eq!(n3[0].kind, "finished");
    assert_eq!(n3[0].title, "Build mobile app");
    assert!(n3[0].body.contains("All done!"));

    // Subsequent idle snapshots emit nothing.
    let n4 = server.collect_notifications(&make_snap(6, false, "All done!", vec![]));
    assert!(n4.is_empty());

    server.stop_listener();
}

#[cfg(unix)]
fn generate_test_tls_cert_and_key() -> (Vec<u8>, rustls_pki_types::PrivateKeyDer<'static>) {
    use base64::Engine as _;
    let dir = std::env::temp_dir().join(format!("pui-wss-test-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let cert_path = dir.join("cert.pem");
    let key_path = dir.join("key.pem");
    let status = std::process::Command::new("/usr/bin/openssl")
        .args([
            "req",
            "-x509",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-keyout",
            key_path.to_str().unwrap(),
            "-out",
            cert_path.to_str().unwrap(),
            "-days",
            "1",
            "-subj",
            "/CN=localhost",
            "-addext",
            "subjectAltName=DNS:localhost,IP:127.0.0.1",
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .expect("invoke openssl for test cert");
    assert!(status.success(), "openssl req failed");
    let cert_pem = std::fs::read(&cert_path).unwrap();
    let key_pem = std::fs::read_to_string(&key_path).unwrap();
    let _ = std::fs::remove_dir_all(&dir);

    let mut b64 = String::new();
    let mut in_block = false;
    let mut is_pkcs1 = false;
    for line in key_pem.lines() {
        let t = line.trim();
        if t.starts_with("-----BEGIN ") && t.ends_with("PRIVATE KEY-----") {
            in_block = true;
            is_pkcs1 = t.contains("RSA PRIVATE KEY");
        } else if t.starts_with("-----END ") && in_block {
            break;
        } else if in_block {
            b64.push_str(t);
        }
    }
    let der = base64::engine::general_purpose::STANDARD
        .decode(&b64)
        .expect("decode private key");
    let key = if is_pkcs1 {
        rustls_pki_types::PrivateKeyDer::Pkcs1(der.into())
    } else {
        rustls_pki_types::PrivateKeyDer::Pkcs8(der.into())
    };
    (cert_pem, key)
}

#[cfg(unix)]
#[test]
fn cloud_ws_client_supports_wss_tls_handshake_frames_ping_pong_and_rejects_untrusted_cert() {
    use std::net::TcpListener;
    use std::sync::Arc;

    let (cert_pem, key_der) = generate_test_tls_cert_and_key();
    let certs = ws::parse_pem_certificates(&cert_pem);
    assert_eq!(certs.len(), 1);

    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let server_cfg = Arc::new(
        rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(certs, key_der)
            .unwrap(),
    );

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let cfg_clone = server_cfg.clone();

    // Spawn a TLS WebSocket server handling 2 connections:
    // 1) untrusted client (TLS handshake fails), 2) trusted client (full RPC roundtrip).
    let srv = std::thread::spawn(move || {
        // Conn 1: expect TLS rejection from client without extra CA.
        if let Ok((mut s1, _)) = listener.accept() {
            let mut conn1 = rustls::ServerConnection::new(cfg_clone.clone()).unwrap();
            let mut tls1 = rustls::Stream::new(&mut conn1, &mut s1);
            let mut tmp = [0u8; 64];
            let _ = tls1.read(&mut tmp);
        }

        // Conn 2: trusted WSS client full-duplex WebSocket session.
        let (mut tcp, _) = listener.accept().unwrap();
        let mut conn = rustls::ServerConnection::new(cfg_clone).unwrap();
        let mut tls = rustls::Stream::new(&mut conn, &mut tcp);

        let mut req_buf = Vec::new();
        let mut b = [0u8; 1];
        while !req_buf.ends_with(b"\r\n\r\n") {
            tls.read_exact(&mut b).unwrap();
            req_buf.push(b[0]);
        }
        let req_str = String::from_utf8_lossy(&req_buf);
        assert!(req_str.starts_with("GET /v1/rpc?path=test HTTP/1.1\r\n"));
        assert!(req_str.contains("Authorization: Bearer wss-secret-token\r\n"));
        let ws_key = req_str
            .lines()
            .find_map(|l| l.strip_prefix("Sec-WebSocket-Key:").map(str::trim))
            .expect("Sec-WebSocket-Key header");

        // Send 101 + immediate hello frame in the same write to test leftover-byte handling!
        let accept = ws::accept_key(ws_key);
        let mut resp = format!(
            "HTTP/1.1 101 Switching Protocols\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Accept: {accept}\r\n\r\n"
        )
        .into_bytes();
        resp.extend_from_slice(&ws::encode_frame(0x1, br#"{"type":"hello","tls":true}"#));
        tls.write_all(&resp).unwrap();
        tls.flush().unwrap();

        // Send Ping and expect automatic masked Pong from client.
        tls.write_all(&ws::encode_frame(0x9, b"hb")).unwrap();
        tls.flush().unwrap();
        let pong = ws::read_message(&mut tls).unwrap();
        assert_eq!(pong, ws::WsMessage::Pong(b"hb".to_vec()));

        // Receive client Text frame and echo it back.
        let msg = ws::read_message(&mut tls).unwrap();
        assert_eq!(
            msg,
            ws::WsMessage::Text(r#"{"type":"prompt","text":"hi"}"#.into())
        );
        ws::write_text(&mut tls, r#"{"type":"echo","ok":true}"#).unwrap();

        // Receive client Close frame on graceful shutdown.
        let close = ws::read_message(&mut tls).unwrap();
        assert_eq!(close, ws::WsMessage::Close);
    });

    // 1. Untrusted self-signed cert must be rejected when extra CA is not provided.
    let untrusted = ws::connect_cloud_client(
        "127.0.0.1",
        port,
        "/v1/rpc?path=test",
        "wss-secret-token",
        true,
    );
    assert!(
        untrusted.is_err(),
        "untrusted self-signed TLS cert must fail verification"
    );

    // 2. Trusted CA succeeds end-to-end over WSS.
    let conn = ws::connect_cloud_client_with_ca(
        "127.0.0.1",
        port,
        "/v1/rpc?path=test",
        "wss-secret-token",
        true,
        Some(&cert_pem),
    )
    .expect("connect over WSS with trusted CA");
    let (writer, incoming, handle) = conn.split();

    let hello = incoming.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(
        hello,
        ws::WsMessage::Text(r#"{"type":"hello","tls":true}"#.into())
    );

    writer
        .send_text(r#"{"type":"prompt","text":"hi"}"#.into())
        .unwrap();
    let echo = incoming.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(
        echo,
        ws::WsMessage::Text(r#"{"type":"echo","ok":true}"#.into())
    );

    handle.close_and_join();
    srv.join().unwrap();
}

#[test]
fn cloud_ws_client_supports_plain_ws_roundtrip() {
    use std::net::TcpListener;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let srv = std::thread::spawn(move || {
        let (mut tcp, _) = listener.accept().unwrap();
        let mut req_buf = Vec::new();
        let mut b = [0u8; 1];
        while !req_buf.ends_with(b"\r\n\r\n") {
            tcp.read_exact(&mut b).unwrap();
            req_buf.push(b[0]);
        }
        let req_str = String::from_utf8_lossy(&req_buf);
        let ws_key = req_str
            .lines()
            .find_map(|l| l.strip_prefix("Sec-WebSocket-Key:").map(str::trim))
            .unwrap();
        ws::write_handshake(&mut tcp, ws_key).unwrap();
        let msg = ws::read_message(&mut tcp).unwrap();
        assert_eq!(msg, ws::WsMessage::Text("ping-plain".into()));
        ws::write_text(&mut tcp, "pong-plain").unwrap();
        let _ = ws::read_message(&mut tcp);
    });

    let conn = ws::connect_cloud_client("127.0.0.1", port, "/v1/rpc?path=a", "tok", false)
        .expect("connect plain WS");
    let (writer, incoming, handle) = conn.split();
    writer.send_text("ping-plain".into()).unwrap();
    let reply = incoming.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(reply, ws::WsMessage::Text("pong-plain".into()));
    handle.close_and_join();
    srv.join().unwrap();
}

#[test]
fn saved_session_pui_open_artifacts_outside_workspace_stay_readable_after_snapshot_refresh() {
    let dir = std::env::temp_dir().join(format!("pui-remote-art-{}", uuid::Uuid::new_v4()));
    let workspace = dir.join("repo");
    std::fs::create_dir_all(&workspace).unwrap();
    let artifact_png = dir.join("pui-feat-workflow.png");
    let inline_md_png = dir.join("pui-feat-inline-md.png");
    // Minimal valid PNG header bytes.
    std::fs::write(&artifact_png, b"\x89PNG\r\n\x1a\nfake-png-bytes").unwrap();
    std::fs::write(&inline_md_png, b"\x89PNG\r\n\x1a\ninline-md-png-bytes").unwrap();

    // Write a saved session JSONL containing both a pui_open tool call and an inline Markdown image.
    let session_file = dir.join("saved-session.jsonl");
    let session_lines = [
        json!({
            "type": "session",
            "version": 3,
            "id": "s-art-1",
            "timestamp": "2026-11-26T09:00:00Z",
            "cwd": workspace.to_string_lossy()
        })
        .to_string(),
        json!({
            "type": "message",
            "id": "m1",
            "timestamp": "2026-11-26T09:00:01Z",
            "message": {
                "role": "assistant",
                "content": [
                    {
                        "type": "text",
                        "text": format!("Here is the screenshot:\n\n![Inline workflow]({})", inline_md_png.to_string_lossy())
                    },
                    {
                        "type": "toolCall",
                        "id": "tc-1",
                        "name": "pui_open",
                        "arguments": { "target": artifact_png.to_string_lossy() }
                    }
                ]
            }
        })
        .to_string(),
        json!({
            "type": "message",
            "id": "m2",
            "parentId": "m1",
            "timestamp": "2026-11-26T09:00:02Z",
            "message": {
                "role": "toolResult",
                "toolCallId": "tc-1",
                "toolName": "pui_open",
                "content": [{ "type": "text", "text": "Opened" }]
            }
        })
        .to_string(),
    ];
    std::fs::write(&session_file, format!("{}\n", session_lines.join("\n"))).unwrap();

    let mut cfg = RemoteConfig {
        enabled: false,
        bind_mode: BindMode::Localhost,
        port: 0,
        host_name: "TestMac".into(),
        ..Default::default()
    };
    cfg.ensure_populated();
    let token = cfg.token.clone();
    let mut server = RemoteServer::new(cfg, || {});
    server.config.enabled = true;
    server.config.port = 0;
    server.start_listener();
    let addr = server.bound_addr.expect("server bound");

    let make_snap = |rev: u64| RemoteSnapshot {
        revision: rev,
        host_name: "TestMac".into(),
        tailscale_ip: Some("100.64.0.1".into()),
        active_path: None,
        projects: vec![workspace.clone()],
        sessions: vec![SessionSummary {
            path: session_file.to_string_lossy().into_owned(),
            title: "Saved screenshot chat".into(),
            project: workspace.to_string_lossy().into_owned(),
            project_name: "repo".into(),
            cwd: workspace.to_string_lossy().into_owned(),
            status: "Saved".into(),
            busy: false,
            unread: false,
            has_pending_dialog: false,
            model: String::new(),
            modified_ms: 1_700_000_000_000,
            created_ms: Some(1_700_000_000_000),
            origin: SessionOrigin::desktop(),
            parent_session: None,
            pinned: false,
            is_active: false,
        }],
        details: BTreeMap::new(),
        allowed_artifacts: BTreeSet::new(),
        usage: Default::default(),
    };
    server.update_snapshot(make_snap(1));

    let sess_q = http::percent_encode(&session_file.to_string_lossy());
    let cwd_q = http::percent_encode(&workspace.to_string_lossy());
    let art_q = http::percent_encode(&artifact_png.to_string_lossy());

    // Loading the saved session detail hydrates its pui_open artifact paths.
    let (code, detail_body) = send_http(
        addr,
        &format!(
            "GET /v1/sessions/detail?path={sess_q} HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {token}\r\n\r\n"
        ),
    );
    assert_eq!(code, 200);
    assert!(detail_body.contains("pui-feat-workflow.png"));

    // Even after a subsequent snapshot refresh with empty allowed_artifacts, the hydrated
    // artifact remains readable via /v1/files/content and /v1/files/raw.
    server.update_snapshot(make_snap(2));

    let (code, content_body) = send_http(
        addr,
        &format!(
            "GET /v1/files/content?cwd={cwd_q}&path={art_q} HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {token}\r\n\r\n"
        ),
    );
    assert_eq!(code, 200, "body: {content_body}");
    assert!(content_body.contains("\"is_image\":true"));

    let (code, raw_body) = send_http(
        addr,
        &format!(
            "GET /v1/files/raw?cwd={cwd_q}&path={art_q} HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {token}\r\n\r\n"
        ),
    );
    assert_eq!(code, 200);
    assert!(raw_body.contains("fake-png-bytes"));

    // Inline Markdown image (`![Inline workflow](/tmp/...)`) is also authorized and served.
    let md_art_q = http::percent_encode(&inline_md_png.to_string_lossy());
    let (code, md_raw_body) = send_http(
        addr,
        &format!(
            "GET /v1/files/raw?cwd={cwd_q}&path={md_art_q} HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {token}\r\n\r\n"
        ),
    );
    assert_eq!(code, 200);
    assert!(md_raw_body.contains("inline-md-png-bytes"));

    server.stop_listener();
    let _ = std::fs::remove_dir_all(&dir);
}
