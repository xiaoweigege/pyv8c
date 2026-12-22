use anyhow::Result;
use pyv8c_core::{
    Cancel, Document, DocumentResource, Environment, Request, Response, Session, TransportConfig,
};
use std::{
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};

#[test]
fn transport_policy_inherits_fields_and_rejects_bad_merges() -> Result<()> {
    let browser = TransportConfig::default()
        .with_patch(r#"{"tls":{"min_version":"1.3"},"read_timeout_ms":90}"#)?;
    let snapshot = browser.json()?;
    for bad in [
        r#"{"read_timeout_ms":0}"#,
        r#"{"tls":{"max_version":"1.2"}}"#,
        r#"{"tls":{"verify":false}}"#,
        r#"{"tls":{"ca_pem":"garbage"}}"#,
        r#"{"tls":{"ca_pem":""}}"#,
        r#"{"connect_timeout_ms":false}"#,
        r#"{"proxy":"socks5://127.0.0.1:8080"}"#,
        r#"{"proxy":"https://127.0.0.1:0"}"#,
        r#"{"proxy":"https://127.0.0.1"}"#,
        r#"{"proxy":"http://example.test/ignored"}"#,
        r#"{"proxy":"http://user@example.test"}"#,
        r#"{"tls":{"curves":["X25519","X25519"]}}"#,
        r#"{"tls":{"curves":["X25519"],"key_shares":["P-256"]}}"#,
        r#"{"tls":{"extension_order":["server_name","server_name"]}}"#,
        r#"{"tls":{"extension_order":["unknown"]}}"#,
        r#"{"tls":{"min_version":"1.3","max_version":"1.3","sigalgs":["rsa_pkcs1_sha256"]}}"#,
        r#"{"tls":{"max_version":"1.2","curves":["X25519"],"key_shares":["X25519"]}}"#,
        r#"{"tls":{"cipher_suites":{"tls12":["not-a-cipher"],"tls13":["TLS_AES_128_GCM_SHA256"]}}}"#,
        r#"{"tls":{"cipher_suites":{"tls12":["ECDHE-RSA-AES128-GCM-SHA256"],"tls13":["TLS_AES_128_GCM_SHA256"]},"max_version":"1.2"}}"#,
    ] {
        assert!(browser.with_patch(bad).is_err(), "accepted {bad}");
    }
    let child = browser.with_patch(r#"{"tls":{"grease":false},"read_timeout_ms":null}"#)?;
    let effective: serde_json::Value = serde_json::from_str(&child.json()?)?;
    assert_eq!(effective["tls"]["grease"], false);
    assert_eq!(effective["tls"]["min_version"], "1.3");
    assert!(effective["read_timeout_ms"].is_null());
    assert_eq!(browser.json()?, snapshot);
    Ok(())
}

fn post(path: &str) -> Request {
    Request {
        url: format!("http://local.invalid/{path}"),
        method: "post".into(),
        headers: vec![("Content-Type".into(), "application/octet-stream".into())],
        body: vec![0, 255, 1],
    }
}

#[test]
fn host_requests_and_documents_share_per_hop_policy() -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(8);
    let cancel = Cancel::new();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let history = seen.clone();
    let session = Session::with_transport(
        Environment::default(),
        TransportConfig::default(),
        Some(Arc::new(move |req| {
            history.lock().unwrap().push(req.url.clone());
            if req.url.ends_with("/direct") {
                return Ok(Some(Response {
                    status: 204,
                    ..Default::default()
                }));
            }
            Ok(None)
        })),
        Some(Arc::new(|req| {
            let mut reply = Response {
                status: 200,
                ..Default::default()
            };
            match req.url.rsplit('/').next().unwrap() {
                "start" | "preserve" => {
                    assert_eq!(req.body, [0, 255, 1]);
                    assert_eq!(req.method, "POST");
                    reply.status = if req.url.ends_with("start") { 307 } else { 302 };
                    reply.headers = vec![
                        (
                            "Location".into(),
                            if reply.status == 307 {
                                b"/preserve".to_vec()
                            } else {
                                b"/data".to_vec()
                            },
                        ),
                        ("Set-Cookie".into(), b"known=1; Path=/".to_vec()),
                    ];
                }
                "data" => {
                    assert_eq!(req.method, "GET");
                    assert!(req.body.is_empty());
                    assert!(!req.headers.iter().any(|(k, _)| k == "content-type"));
                    reply.headers = vec![
                        ("x-data".into(), vec![0xff]),
                        ("x-data".into(), b"two".to_vec()),
                    ];
                    reply.body = vec![0, 254, 1];
                }
                "page" => {
                    assert!(
                        req.headers
                            .iter()
                            .any(|(k, v)| k == "cookie" && v == "known=1")
                    );
                    reply.body = b"<title>loaded</title><script src='asset'></script>".to_vec();
                }
                "asset" => reply.body = b"ok()".to_vec(),
                _ => anyhow::bail!("loader failed"),
            }
            Ok(Some(reply))
        })),
    )?;
    let response = session.request(post("start"), deadline, &cancel)?;
    assert_eq!(response.body, [0, 254, 1]);
    assert_eq!(response.url, "http://local.invalid/data");
    assert_eq!(
        response.headers,
        [
            ("x-data".into(), vec![0xff]),
            ("x-data".into(), b"two".to_vec())
        ]
    );
    assert_eq!(
        session.request(post("direct"), deadline, &cancel)?.status,
        204
    );
    let page = Document::load(&session, "http://local.invalid/page", deadline, &cancel)?;
    assert_eq!(page.title(), "loaded");
    assert_eq!(seen.lock().unwrap().len(), 5); // No eager script I/O before commit.
    let (send, receive) = mpsc::channel();
    session.submit_resource(
        DocumentResource::Script("http://local.invalid/asset".into()),
        &page.url,
        deadline,
        cancel.clone(),
        move |result| {
            send.send(result).unwrap();
        },
    )?;
    assert_eq!(
        receive.recv_timeout(Duration::from_secs(3))??.response.body,
        b"ok()"
    );
    assert_eq!(
        session
            .request(post("error"), deadline, &cancel)
            .unwrap_err()
            .to_string(),
        "loader failed"
    );
    let mut invalid = post("error");
    invalid
        .headers
        .push(("Content-Length".into(), "100".into()));
    assert!(session.request(invalid, deadline, &cancel).is_err());
    assert_eq!(seen.lock().unwrap().len(), 7);
    Ok(())
}

#[test]
fn a_late_callback_cannot_block_close_or_store_cookies() -> Result<()> {
    let (entered, wait) = mpsc::channel();
    let (release, permit) = mpsc::channel();
    let (completed, done) = mpsc::channel();
    let permit = Mutex::new(permit);
    let session = Session::with_transport(
        Environment::default(),
        TransportConfig::default(),
        None,
        Some(Arc::new(move |_| {
            entered.send(())?;
            permit
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(8))?;
            completed.send(())?;
            Ok(Some(Response {
                status: 200,
                headers: vec![("set-cookie".into(), b"late=1; Path=/".to_vec())],
                ..Default::default()
            }))
        })),
    )?;
    let (send, receive) = mpsc::channel();
    session.submit(
        post("blocked"),
        Instant::now() + Duration::from_secs(8),
        Cancel::new(),
        move |result| {
            send.send(result).unwrap();
        },
    )?;
    wait.recv_timeout(Duration::from_secs(3))?;
    session.close();
    assert_eq!(
        receive
            .recv_timeout(Duration::from_secs(3))?
            .unwrap_err()
            .to_string(),
        "profile closed"
    );
    release.send(())?;
    done.recv_timeout(Duration::from_secs(3))?;
    assert!(session.cookie("http://local.invalid/").is_empty());
    Ok(())
}

#[test]
fn page_fetch_checks_preflight_credentials_and_response_exposure() -> Result<()> {
    use pyv8c_core::FetchOptions;
    const ORIGIN: &str = "https://local.invalid";
    let (observed, history) = mpsc::channel();
    let session = Session::with_transport(
        Environment::default(),
        TransportConfig::default(),
        None,
        Some(Arc::new(move |req| {
            let fields = req
                .headers
                .iter()
                .cloned()
                .collect::<std::collections::BTreeMap<_, _>>();
            observed.send((req.method.clone(), fields))?;
            let mut reply = Response {
                status: 200,
                headers: vec![
                    (
                        "access-control-allow-origin".into(),
                        ORIGIN.as_bytes().to_vec(),
                    ),
                    ("access-control-allow-credentials".into(), b"true".to_vec()),
                ],
                ..Default::default()
            };
            if req.method == "OPTIONS" {
                if !req.url.ends_with("deny") {
                    reply
                        .headers
                        .push(("access-control-allow-headers".into(), b"x-flag".to_vec()));
                }
            } else {
                reply.headers.extend([
                    (
                        "access-control-expose-headers".into(),
                        b"X-Visible, Set-Cookie".to_vec(),
                    ),
                    ("x-visible".into(), b"1".to_vec()),
                    ("x-hidden".into(), b"2".to_vec()),
                    ("set-cookie".into(), b"known=1; Path=/".to_vec()),
                ]);
            }
            Ok(Some(reply))
        })),
    )?;
    let run = |path: &str, credentials: &str| -> Result<_> {
        let (send, receive) = mpsc::channel();
        session.submit_fetch(
            Request {
                url: format!("{ORIGIN}:8443/{path}"),
                method: "POST".into(),
                headers: vec![("x-flag".into(), "1".into())],
                ..Default::default()
            },
            FetchOptions::new(ORIGIN, "cors", credentials, "follow")?,
            Instant::now() + Duration::from_secs(5),
            Cancel::new(),
            move |value| {
                let _ = send.send(value);
            },
        )?;
        receive.recv_timeout(Duration::from_secs(3))?
    };
    assert!(run("deny", "include").is_err());
    let (method, fields) = history.try_recv()?;
    assert_eq!(method, "OPTIONS");
    assert_eq!(fields["origin"], ORIGIN);
    assert_eq!(fields["access-control-request-headers"], "x-flag");
    assert!(history.try_recv().is_err());
    for (mode, cookie) in [
        ("include", None),
        ("same-origin", None),
        ("include", Some("known=1")),
    ] {
        let result = run("ok", mode)?;
        assert_eq!(result.kind, "cors");
        assert_eq!(
            result.response.headers,
            [("x-visible".into(), b"1".to_vec())]
        );
        let (method, fields) = history.try_recv()?;
        assert_eq!(method, "OPTIONS");
        assert!(!fields.contains_key("cookie"));
        let (method, fields) = history.try_recv()?;
        assert_eq!(method, "POST");
        assert_eq!(fields.get("cookie").map(String::as_str), cookie);
    }
    Ok(())
}
