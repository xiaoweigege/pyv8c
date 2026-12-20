use serde_json::{Value, json};
use std::{error::Error, time::Duration};
use tokio::{task::JoinSet, time::timeout};
use wreq::{Client, Proxy, redirect::Policy, tls::trust::CertStore, ws::message::Message};
use wreq_util::Emulation;

type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;

fn client(ca: &[u8], proxy: Option<&str>) -> Result<Client> {
    let mut builder = Client::builder()
        .emulation(Emulation::Chrome149)
        .tls_cert_store(CertStore::from_pem_stack(ca)?)
        .redirect(Policy::none())
        .no_proxy()
        .timeout(Duration::from_secs(5));
    if let Some(proxy) = proxy {
        builder = builder.proxy(Proxy::all(proxy)?.basic_auth("probe", "secret"));
    }
    Ok(builder.build()?)
}

async fn echo(client: &Client, url: &str) -> Result<Value> {
    Ok(client
        .get(url)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?)
}

async fn websocket(client: &Client, url: &str) -> Result<()> {
    let response = client
        .websocket(url)
        .protocols(["probe"])
        .header("Origin", "https://fixture.invalid")
        .header("Cookie", "probe=explicit")
        .send()
        .await?;
    let mut socket = response.into_websocket().await?;
    assert_eq!(socket.protocol().unwrap(), "probe");
    socket.send(Message::text("hello")).await?;
    assert_eq!(socket.recv().await.unwrap()?.to_text()?, "hello");
    socket.send(Message::binary(vec![0, 255, 1])).await?;
    assert_eq!(
        socket.recv().await.unwrap()?,
        Message::binary(vec![0, 255, 1])
    );
    socket.send(Message::text("fragment")).await?;
    assert_eq!(socket.recv().await.unwrap()?.to_text()?, "fragmented");
    socket.send(Message::ping(vec![7])).await?;
    assert_eq!(socket.recv().await.unwrap()?, Message::pong(vec![7]));
    // Keep receiving until the peer's close reply, rather than merely sending close.
    socket.send(Message::Close(None)).await?;
    assert!(matches!(socket.recv().await.unwrap()?, Message::Close(_)));
    drop(socket);
    Ok(())
}

async fn wait_event(client: &Client, base: &str, kind: &str, count: usize) -> Result<()> {
    timeout(Duration::from_secs(3), async {
        loop {
            let events: Vec<Value> = client
                .get(format!("{base}/stats"))
                .send()
                .await?
                .json()
                .await?;
            if events.iter().filter(|v| v["kind"] == kind).count() >= count {
                return Ok::<_, Box<dyn Error + Send + Sync>>(());
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await??;
    Ok(())
}

async fn exercise() -> Result<Value> {
    let args: Vec<String> = std::env::args().collect();
    let plain = format!("http://127.0.0.1:{}", args[1]);
    let secure = format!("https://127.0.0.1:{}", args[2]);
    let ws = format!("ws://127.0.0.1:{}/ws", args[1]);
    let wss = format!("wss://127.0.0.1:{}/ws", args[2]);
    let proxy = format!("http://127.0.0.1:{}", args[3]);
    let ca = std::fs::read(&args[4])?;
    let direct = client(&ca, None)?;
    let proxied = client(&ca, Some(&proxy))?;
    let mut checks = Vec::new();

    for (name, client) in [("direct", &direct), ("authenticated_proxy", &proxied)] {
        for base in [&plain, &secure] {
            let url = format!("{base}/echo");
            let first = echo(client, &url).await?;
            let second = echo(client, &url).await?;
            assert_eq!(first["connection"], second["connection"]);
            assert!(
                first["headers"]["user-agent"]
                    .as_str()
                    .unwrap()
                    .contains("Chrome/149")
            );
            let bytes = vec![0, 1, 255, 0];
            assert_eq!(
                client
                    .post(format!("{base}/body"))
                    .body(bytes.clone())
                    .send()
                    .await?
                    .bytes()
                    .await?
                    .as_ref(),
                bytes
            );
            assert_eq!(
                client
                    .get(format!("{base}/gzip"))
                    .send()
                    .await?
                    .text()
                    .await?,
                "compressed"
            );
            let redirect = client.get(format!("{base}/redirect")).send().await?;
            assert_eq!(redirect.status().as_u16(), 302);
            assert_eq!(redirect.headers()["location"], "/echo");
            client
                .get(format!("{base}/cookie"))
                .send()
                .await?
                .bytes()
                .await?;
            assert!(echo(client, &url).await?["headers"].get("cookie").is_none());
        }
        websocket(client, &ws).await?;
        websocket(client, &wss).await?;
        checks.push(format!("{name}: HTTP/HTTPS, binary body, gzip, reuse, manual redirect/cookie, WS/WSS text/binary/fragment/ping/close"));
    }

    let untrusted = Client::builder()
        .no_proxy()
        .redirect(Policy::none())
        .build()?;
    let http_error = untrusted
        .get(format!("{secure}/echo"))
        .send()
        .await
        .unwrap_err();
    let ws_error = untrusted
        .websocket(&wss)
        .protocols(["probe"])
        .send()
        .await
        .unwrap_err();
    let hostname_mismatch = secure.replace("127.0.0.1", "localhost");
    let hostname_error = direct
        .get(format!("{hostname_mismatch}/echo"))
        .send()
        .await
        .unwrap_err();
    let tls_errors = json!({"unknown_ca_http": format!("{http_error:?}"),
        "unknown_ca_ws": format!("{ws_error:?}"), "hostname": format!("{hostname_error:?}")});
    for error in [&http_error, &ws_error, &hostname_error] {
        assert!(
            format!("{error:?}").to_lowercase().contains("certificate"),
            "unexpected TLS failure: {error:?}"
        );
    }
    checks.push("HTTP and WS reject unknown CA; custom CA still checks hostname".into());

    let unauthorized = Client::builder()
        .no_proxy()
        .proxy(Proxy::all(&proxy)?)
        .tls_cert_store(CertStore::from_pem_stack(&ca)?)
        .build()?;
    assert_eq!(
        unauthorized
            .get(format!("{plain}/echo"))
            .send()
            .await?
            .status()
            .as_u16(),
        407
    );
    assert!(
        unauthorized
            .websocket(&ws)
            .protocols(["probe"])
            .send()
            .await?
            .into_websocket()
            .await
            .is_err()
    );
    checks.push("HTTP and WS reject unauthenticated proxy".into());

    // Cancellation is verified by a server-side disconnect, not only a cancelled future.
    let mut cancelled = 0;
    for _ in 0..5 {
        for (websocket, base) in [
            (false, &plain),
            (false, &secure),
            (true, &plain),
            (true, &secure),
        ] {
            let client = direct.clone();
            let url = if websocket {
                base.replace("http:", "ws:").replace("https:", "wss:")
            } else {
                base.clone()
            };
            let task = tokio::spawn(async move {
                if websocket {
                    client
                        .websocket(format!("{url}/stall"))
                        .send()
                        .await
                        .map(|_| ())
                } else {
                    client.get(format!("{url}/stall")).send().await.map(|_| ())
                }
            });
            wait_event(&direct, &plain, "stall_entered", cancelled + 1).await?;
            task.abort();
            assert!(task.await.unwrap_err().is_cancelled());
            cancelled += 1;
            wait_event(&direct, &plain, "stall_disconnected", cancelled).await?;
        }
    }
    checks.push(
        "five rounds of HTTP/HTTPS/WS/WSS pending-handshake cancellation observed by server".into(),
    );

    let timed = Client::builder()
        .no_proxy()
        .timeout(Duration::from_millis(200))
        .build()?;
    assert!(
        timed
            .get(format!("{plain}/stall"))
            .send()
            .await
            .unwrap_err()
            .is_timeout()
    );
    assert!(
        timed
            .websocket(format!("{}/stall", plain.replace("http:", "ws:")))
            .send()
            .await
            .unwrap_err()
            .is_timeout()
    );
    cancelled += 2;
    wait_event(&direct, &plain, "stall_disconnected", cancelled).await?;
    checks.push("HTTP and WS handshake timeouts disconnect the pending transport".into());

    // One runtime drives cloned clients concurrently; a task scope owns shutdown.
    let mut tasks = JoinSet::new();
    for i in 0..32 {
        let client = direct.clone();
        let url = if i % 2 == 0 {
            format!("{secure}/echo")
        } else {
            wss.clone()
        };
        tasks.spawn(async move {
            if i % 2 == 0 {
                echo(&client, &url).await.map(|_| ())
            } else {
                websocket(&client, &url).await
            }
        });
    }
    while let Some(result) = tasks.join_next().await {
        result??;
    }
    assert!(tasks.is_empty());
    checks.push("32 mixed HTTPS/WSS tasks drained on one Tokio runtime".into());

    let mut pending = JoinSet::new();
    for _ in 0..8 {
        let client = direct.clone();
        let url = format!("{plain}/stall");
        pending.spawn(async move { client.get(url).send().await.map(|_| ()) });
    }
    for _ in 0..4 {
        let client = direct.clone();
        let url = wss.clone();
        pending.spawn(async move {
            let mut socket = client
                .websocket(url)
                .protocols(["probe"])
                .header("Origin", "https://fixture.invalid")
                .header("Cookie", "probe=explicit")
                .send()
                .await?
                .into_websocket()
                .await?;
            socket.recv().await.transpose().map(|_| ())
        });
    }
    wait_event(&direct, &plain, "stall_entered", cancelled + 8).await?;
    wait_event(&direct, &plain, "ws_open", 24).await?;
    pending.shutdown().await;
    assert!(pending.is_empty());
    wait_event(&direct, &plain, "stall_disconnected", cancelled + 8).await?;
    wait_event(&direct, &plain, "ws_dropped", 4).await?;
    checks.push(
        "service shutdown aborts/drains eight HTTP handshakes and four live WSS readers; server observes disconnects".into(),
    );
    assert_eq!(
        echo(&direct, &format!("{plain}/echo")).await?["headers"]["host"],
        plain.trim_start_matches("http://")
    );

    let events: Vec<Value> = direct
        .get(format!("{plain}/stats"))
        .send()
        .await?
        .json()
        .await?;
    let opens: Vec<_> = events.iter().filter(|v| v["kind"] == "ws_open").collect();
    assert_eq!(opens.len(), 24);
    assert_eq!(
        events.iter().filter(|v| v["kind"] == "ws_close").count(),
        20
    );
    assert!(
        opens
            .iter()
            .all(|v| v["headers"]["origin"] == "https://fixture.invalid"
                && v["headers"]["cookie"] == "probe=explicit"
                && v["headers"].get("proxy-authorization").is_none())
    );
    checks.push("explicit Origin/Cookie, no proxy-credential leak; 20 normal closes and four aborted WSS readers".into());
    drop((direct, proxied, untrusted, unauthorized));
    Ok(
        json!({"passed": true, "emulation": "Chrome149 (transport test only)", "checks": checks, "tls_errors": tls_errors}),
    )
}

fn main() -> Result<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let result =
        runtime.block_on(async { timeout(Duration::from_secs(45), exercise()).await })??;
    runtime.shutdown_timeout(Duration::from_secs(3));
    println!("{result}");
    Ok(())
}
