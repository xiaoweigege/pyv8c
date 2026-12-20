use super::*;

fn raw() -> ResourceRequest {
    ResourceRequest {
        url: "HTTPS://A.example.com:443/a/../b#frag".into(),
        method: "post".into(),
        headers: vec![],
        body: vec![0, 255],
        policy: Options {
            initiator: "https://a.example.com".into(),
            redirect: Redirect::Follow,
            ..Default::default()
        },
    }
}
fn location(target: &'static str) -> HeaderMap {
    let mut h = HeaderMap::new();
    h.insert("location", target.parse().unwrap());
    h
}
#[test]
fn resolves_relative_request_against_document_url() {
    let mut request = raw();
    request.url = "../api/data?x=1".into();
    request.policy.initiator = "https://a.example.com/app/page.html".into();
    let request = Request::new(request, Jar::default(), false).unwrap();
    assert_eq!(request.url.as_str(), "https://a.example.com/api/data?x=1");
    assert_eq!(
        request.source.as_str(),
        "https://a.example.com/app/page.html"
    );
}
#[test]
fn rewrite_and_strip_credentials() {
    for status in [301, 302, 303, 307, 308] {
        let mut r = raw();
        r.headers = [
            ("Cookie", "secret=1"),
            ("Authorization", "secret"),
            ("Content-Type", " text/plain "),
            ("X-Test", " ok "),
        ]
        .map(|(k, v)| (k.into(), v.into()))
        .into();
        let mut req = Request::new(r, Jar::default(), false).unwrap();
        assert_eq!(req.url.as_str(), "https://a.example.com/b");
        req.redirect(status, &location("https://b.example.com/"))
            .unwrap();
        let keep = status >= 307;
        assert_eq!(req.method, if keep { "POST" } else { "GET" });
        assert_eq!(req.body.is_empty(), !keep);
        let h = req.headers().unwrap();
        assert!(
            !h.iter()
                .any(|(k, _)| matches!(k.as_str(), "authorization" | "cookie"))
        );
        assert_eq!(
            h.contains(&("content-type".into(), "text/plain".into())),
            keep
        );
        assert!(h.contains(&("x-test".into(), "ok".into())));
    }
}
#[test]
fn cors_each_hop_and_credentials() {
    let mut r = raw();
    r.policy.mode = Mode::Cors;
    r.policy.credentials = Credentials::Include;
    let mut req = Request::new(r, Jar::default(), false).unwrap();
    req.redirect(302, &location("//b.example.com")).unwrap();
    let mut h = location("//c.example.com");
    h.insert("access-control-allow-origin", "*".parse().unwrap());
    assert!(req.accept(&h).is_err());
    h.insert(
        "access-control-allow-origin",
        "https://a.example.com".parse().unwrap(),
    );
    assert!(req.accept(&h).is_err());
    h.insert("access-control-allow-credentials", "true".parse().unwrap());
    req.accept(&h).unwrap();
    req.redirect(308, &h).unwrap();
    assert!(
        req.headers()
            .unwrap()
            .contains(&("origin".into(), "null".into()))
    );
    assert!(req.accept(&h).is_err());
    h.insert("access-control-allow-origin", "null".parse().unwrap());
    req.accept(&h).unwrap();
    h.append("access-control-allow-origin", "null".parse().unwrap());
    assert!(req.accept(&h).is_err());
}
#[test]
fn no_implicit_preflight_or_unsafe_target() {
    let mut r = raw();
    r.policy.mode = Mode::Cors;
    r.headers.push(("X-Test".into(), "1".into()));
    let mut req = Request::new(r, Jar::default(), false).unwrap();
    for bad in ["file:///tmp", "https://me@example.com/"] {
        assert!(req.redirect(307, &location(bad)).is_err());
    }
    req.redirect(307, &location("//other.example.com")).unwrap();
    assert!(matches!(req.headers(), Err(NotSupported)));
}
#[test]
fn cookie_scope_expiry_and_overwrite() {
    let jar = Jar::default();
    let url = Url::parse("https://a.example.com/a/set").unwrap();
    for line in [
        "host=x; HttpOnly; Path=/",
        "shared=1; Domain=example.com; SameSite=None; Secure",
        "shared=2; Domain=example.com; SameSite=None; Secure",
        "bad=1; Domain=com",
        "bad=2; Domain=other.org",
        "bad=3; SameSite=None",
        "bad=4; Partitioned; Secure",
        "__Host-bad=5; Secure",
        "gone=1; Expires=Thu, 01 Jan 1970 00:00:00 GMT",
    ] {
        jar.store(&url, true, line);
    }
    assert_eq!(jar.header(&url, true).as_deref(), Some("shared=2; host=x"));
    assert_eq!(jar.header(&url, false).as_deref(), Some("shared=2"));
    assert_eq!(
        jar.header(&url.join("//b.example.com/a/x").unwrap(), true)
            .as_deref(),
        Some("shared=2")
    );
    for path in ["/abc", "http://a.example.com/a/set"] {
        assert_eq!(
            jar.header(&url.join(path).unwrap(), true).as_deref(),
            Some("host=x")
        );
    }
    jar.store(&url, true, "host=; Path=/; Max-Age=0");
    assert_eq!(jar.header(&url, true).as_deref(), Some("shared=2"));
}
#[test]
fn credential_modes_gate_read_and_write() {
    let jar = Jar::default();
    let mut h = HeaderMap::new();
    h.insert("set-cookie", "id=one; Secure; Path=/".parse().unwrap());
    let mut r = raw();
    r.policy.credentials = Credentials::SameOrigin;
    let mut req = Request::new(r, jar.clone(), false).unwrap();
    req.accept(&h).unwrap();
    assert!(req.headers().unwrap().iter().any(|(k, _)| k == "cookie"));
    req.redirect(302, &location("https://a.example.com:9999/"))
        .unwrap();
    assert!(req.headers().unwrap().is_empty());
    let mut r = raw();
    r.policy.credentials = Credentials::Omit;
    let omit = Request::new(r, jar.clone(), false).unwrap();
    h.insert("set-cookie", "id=two; Secure; Path=/".parse().unwrap());
    omit.accept(&h).unwrap();
    assert_eq!(jar.header(&omit.url, true).as_deref(), Some("id=one"));
    assert!(!omit.headers().unwrap().iter().any(|(k, _)| k == "cookie"));
}
