use anyhow::Result;
use pyv8c_core::{Cancel, Document, Environment, Request, Response, Session};
use std::{
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};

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
    let session = Session::with_hooks(
        Environment::default(),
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
    assert_eq!(page.scripts[0].source, "ok()");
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
    let session = Session::with_hooks(
        Environment::default(),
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
