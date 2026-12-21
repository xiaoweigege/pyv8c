//! A bounded navigation. The engine receives a detached snapshot, never a
//! parser handle, a network response or an executable task from the I/O pool.
use crate::{Cancel, Session};
use anyhow::{Context, Result, ensure};
pub use pyv8c_web::document::{Node, Snapshot};
use scraper::Html;
use std::{ops::Deref, time::Instant};
use url::Url;

#[derive(Debug)]
pub struct Script {
    pub url: String,
    pub source: String,
    pub external: bool,
    pub defer: bool,
    pub node: u32,
}

#[derive(Debug)]
pub struct Document {
    tree: Snapshot,
    pub status: u16,
    pub scripts: Vec<Script>,
}

impl Deref for Document {
    type Target = Snapshot;
    fn deref(&self) -> &Self::Target {
        &self.tree
    }
}

impl Document {
    pub fn blank() -> Self {
        let mut tree = parse("").expect("empty HTML document");
        tree.url = "about:blank".to_owned();
        Self {
            tree,
            status: 200,
            scripts: Vec::new(),
        }
    }

    pub fn snapshot(&self) -> Vec<u8> {
        serde_json::to_vec(&self.tree).expect("plain data snapshot")
    }

    pub fn load(session: &Session, url: &str, deadline: Instant, cancel: &Cancel) -> Result<Self> {
        if url == "about:blank" {
            session.active(cancel, deadline)?;
            return Ok(Self::blank());
        }
        let url = Url::parse(url)?;
        session.run(cancel, deadline, |client| {
            Self::load_http(session, client, url)
        })
    }

    pub fn submit(
        session: &Session,
        url: String,
        deadline: Instant,
        cancel: Cancel,
        reply: impl FnOnce(Result<Self>) + Send + 'static,
    ) -> Result<()> {
        let url = Url::parse(&url)?;
        let profile = session.clone();
        session.spawn(
            cancel,
            deadline,
            move |client| async move {
                if url.as_str() == "about:blank" {
                    Ok(Self::blank())
                } else {
                    Self::load_http(&profile, client, url).await
                }
            },
            reply,
        )
    }

    async fn load_http(session: &Session, client: wreq::Client, url: Url) -> Result<Self> {
        let mut remaining = 32 * 1024 * 1024;
        let response = session.get(&client, url, None, &mut remaining).await?;
        let url = response.url;
        let body = response.body;
        // Avoid scheduling a separate blocking task for a tiny document.
        // Keep larger parses off the single Profile I/O worker.
        let mut tree = if body.len() <= 1024 {
            parse(&body)?
        } else {
            tokio::task::spawn_blocking(move || parse(&body)).await??
        };
        tree.url = url.to_string();
        let mut base = None;
        let mut scripts = Vec::new();
        for (index, node) in tree.nodes.iter().enumerate() {
            if node.kind != 1 {
                continue;
            }
            if node.name == "base"
                && base.is_none()
                && let Some(href) = node.attr("href")
            {
                base = Some(url.join(href).unwrap_or_else(|_| url.clone()));
            }
            if !is_classic_script(node) {
                continue;
            }
            let id = index as u32;
            let script = if let Some(src) = node.attr("src") {
                if src.trim().is_empty() {
                    continue;
                }
                let request = base.as_ref().unwrap_or(&url).join(src)?;
                let asset = session
                    .get(&client, request, Some(&url), &mut remaining)
                    .await?;
                if !(200..300).contains(&asset.status) {
                    continue;
                }
                Script {
                    url: asset.url.into(),
                    source: asset.body,
                    external: true,
                    defer: node.attr("defer").is_some() && node.attr("async").is_none(),
                    node: id,
                }
            } else {
                Script {
                    url: url.to_string(),
                    source: tree.text_content(id),
                    external: false,
                    defer: false,
                    node: id,
                }
            };
            scripts.push(script);
        }
        tree.cookie = session.cookie(&tree.url);
        Ok(Self {
            tree,
            status: response.status,
            scripts,
        })
    }
}

fn is_classic_script(node: &Node) -> bool {
    if node.name != "script" || node.attr("nomodule").is_some() {
        return false;
    }
    matches!(
        node.attr("type")
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
            .as_str(),
        "" | "text/javascript"
            | "application/javascript"
            | "application/ecmascript"
            | "text/ecmascript"
    )
}

fn parse(source: &str) -> Result<Snapshot> {
    let parsed = Html::parse_document(source);
    let mut nodes: Vec<Node> = Vec::new();
    let mut pending = vec![(parsed.tree.root(), None::<u32>)];
    let mut html = None;
    let mut head = None;
    let mut body = None;
    while let Some((element, parent)) = pending.pop() {
        let id = u32::try_from(nodes.len())?;
        ensure!(id < 1_000_000, "document node limit exceeded");
        let mut node = Node {
            parent,
            ..Default::default()
        };
        match element.value() {
            scraper::Node::Document => {
                node.kind = 9;
                node.name = "#document".into();
            }
            scraper::Node::Doctype(d) => {
                node.kind = 10;
                node.name = d.name().into();
            }
            scraper::Node::Element(e) => {
                node.kind = 1;
                if &*e.name.ns != "http://www.w3.org/1999/xhtml" {
                    node.namespace = e.name.ns.to_string();
                }
                node.name = e.name().to_owned();
                node.attrs = e
                    .attrs()
                    .map(|(k, v)| (k.to_owned(), v.to_owned()))
                    .collect();
                match e.name() {
                    "html" if parent == Some(0) => html = Some(id),
                    "head" if parent == html => head = Some(id),
                    "body" | "frameset" if parent == html => body = Some(id),
                    _ => {}
                }
            }
            scraper::Node::Text(s) => {
                node.kind = 3;
                node.name = "#text".into();
                node.text = s.to_string();
            }
            scraper::Node::Comment(s) => {
                node.kind = 8;
                node.name = "#comment".into();
                node.text = s.to_string();
            }
            scraper::Node::ProcessingInstruction(_) | scraper::Node::Fragment => continue,
        }
        if let Some(parent) = parent {
            nodes[parent as usize].children.push(id);
        }
        if node.name != "template" {
            pending.extend(element.children().rev().map(|child| (child, Some(id))));
        }
        nodes.push(node);
    }
    Ok(Snapshot {
        nodes,
        html: html.context("missing html element")?,
        head: head.context("missing head element")?,
        body: body.context("missing body element")?,
        url: String::new(),
        cookie: String::new(),
    })
}
