use super::{HTML, LiveNode, NodeId, Tree, arena::Document};
use crate::{exception::DomException, service::Argument};

pub(super) const SVG: &str = "http://www.w3.org/2000/svg";
const XMLNS: &str = "http://www.w3.org/2000/xmlns/";

fn valid_name(name: &str) -> bool {
    let Some((&first, rest)) = name.as_bytes().split_first() else {
        return false;
    };
    if first.is_ascii_alphabetic() {
        !rest
            .iter()
            .any(|b| b.is_ascii_whitespace() || matches!(b, 0 | b'/' | b'>'))
    } else {
        (!first.is_ascii() || matches!(first, b':' | b'_'))
            && rest.iter().all(|b| {
                !b.is_ascii() || b.is_ascii_alphanumeric() || matches!(b, b':' | b'_' | b'.' | b'-')
            })
    }
}

impl Tree {
    pub(super) fn create(
        &mut self,
        document: NodeId,
        key: &str,
        args: &[Argument],
    ) -> Result<NodeId, DomException> {
        let text = |i: usize| args.get(i).and_then(Argument::text).unwrap_or_default();
        let node = match key {
            "createTextNode" => LiveNode::new(document, 3, "#text", text(0)),
            "createComment" => LiveNode::new(document, 8, "#comment", text(0)),
            "createDocumentFragment" => LiveNode::new(document, 11, "#document-fragment", ""),
            _ => {
                let namespaced = key == "createElementNS";
                let name = text(usize::from(namespaced));
                let (prefix, local) = if namespaced {
                    name.split_once(':')
                        .map_or((None, name), |(p, l)| (Some(p), l))
                } else {
                    (None, name)
                };
                if !valid_name(local)
                    || prefix.is_some_and(|p| {
                        p.is_empty()
                            || p.bytes()
                                .any(|b| b.is_ascii_whitespace() || matches!(b, 0 | b'/' | b'>'))
                    })
                {
                    return Err(DomException::new(
                        format!(
                            "Failed to execute '{key}' on 'Document': The tag name provided ('{name}') is not a valid name."
                        ),
                        "InvalidCharacterError".into(),
                    ));
                }
                let ns = if namespaced { text(0) } else { HTML };
                if (prefix.is_some() && ns.is_empty())
                    || (prefix == Some("xml") && ns != "http://www.w3.org/XML/1998/namespace")
                    || ((prefix == Some("xmlns") || name == "xmlns") != (ns == XMLNS) && namespaced)
                {
                    return Err(DomException::new(
                        format!("Invalid namespace for '{name}'."),
                        "NamespaceError".into(),
                    ));
                }
                let mut n = LiveNode::new(document, 1, local, "");
                if !namespaced {
                    n.name.make_ascii_lowercase();
                }
                n.namespace = ns.into();
                n.prefix = prefix.map(str::to_owned);
                if let Some(Argument::Text(_)) = args.get(usize::from(namespaced) + 1) {
                    return Err(DomException::new(
                        "Customized built-in elements are not supported.".into(),
                        "NotSupportedError".into(),
                    ));
                }
                n
            }
        };
        Ok(self.allocate(node))
    }
    pub fn create_html_document(&mut self, title: Option<&str>) -> NodeId {
        let doc = self.new_document(Document {
            url: "about:blank".into(),
            cookie: String::new(),
            ready: if self.rules.offline_document_loading {
                0
            } else {
                2
            },
            ..Default::default()
        });
        let mut add = |parent: NodeId, kind: u16, name: &str, text: &str| {
            let mut node = LiveNode::new(doc, kind, name, text);
            node.parent = Some(parent);
            node.position = self[parent].children.len();
            let id = self.allocate(node);
            self[parent].children.push(id);
            id
        };
        add(doc, 10, "html", "");
        let html = add(doc, 1, "html", "");
        let head = add(html, 1, "head", "");
        if let Some(text) = title {
            let t = add(head, 1, "title", "");
            add(t, 3, "#text", text);
        }
        add(html, 1, "body", "");
        doc
    }
    pub fn brand(&self, id: NodeId) -> &'static str {
        let node = &self[id];
        match node.kind {
            9 => "HTMLDocument",
            3 => "Text",
            8 => "Comment",
            10 => "DocumentType",
            11 => "DocumentFragment",
            _ if node.namespace == HTML => html_brand(&node.name),
            _ if node.namespace == SVG => match node.name.as_str() {
                "svg" => "SVGSVGElement",
                "rect" => "SVGRectElement",
                "path" => "SVGPathElement",
                "g" => "SVGGElement",
                "circle" => "SVGCircleElement",
                "line" => "SVGLineElement",
                "use" => "SVGUseElement",
                "title" => "SVGTitleElement",
                "text" => "SVGTextElement",
                "a" => "SVGAElement",
                _ => "SVGElement",
            },
            _ if node.namespace == "http://www.w3.org/1998/Math/MathML" => "MathMLElement",
            _ => "Element",
        }
    }
}

fn html_brand(name: &str) -> &'static str {
    match name {
        "a" => "HTMLAnchorElement",
        "area" => "HTMLAreaElement",
        "audio" => "HTMLAudioElement",
        "base" => "HTMLBaseElement",
        "blockquote" | "q" => "HTMLQuoteElement",
        "body" => "HTMLBodyElement",
        "br" => "HTMLBRElement",
        "button" => "HTMLButtonElement",
        "canvas" => "HTMLCanvasElement",
        "caption" => "HTMLTableCaptionElement",
        "col" | "colgroup" => "HTMLTableColElement",
        "data" => "HTMLDataElement",
        "datalist" => "HTMLDataListElement",
        "del" | "ins" => "HTMLModElement",
        "details" => "HTMLDetailsElement",
        "dialog" => "HTMLDialogElement",
        "dir" => "HTMLDirectoryElement",
        "div" => "HTMLDivElement",
        "dl" => "HTMLDListElement",
        "embed" => "HTMLEmbedElement",
        "fieldset" => "HTMLFieldSetElement",
        "font" => "HTMLFontElement",
        "form" => "HTMLFormElement",
        "frame" => "HTMLFrameElement",
        "frameset" => "HTMLFrameSetElement",
        "hr" => "HTMLHRElement",
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => "HTMLHeadingElement",
        "head" => "HTMLHeadElement",
        "html" => "HTMLHtmlElement",
        "iframe" => "HTMLIFrameElement",
        "img" => "HTMLImageElement",
        "input" => "HTMLInputElement",
        "label" => "HTMLLabelElement",
        "legend" => "HTMLLegendElement",
        "li" => "HTMLLIElement",
        "link" => "HTMLLinkElement",
        "map" => "HTMLMapElement",
        "marquee" => "HTMLMarqueeElement",
        "menu" => "HTMLMenuElement",
        "meta" => "HTMLMetaElement",
        "meter" => "HTMLMeterElement",
        "object" => "HTMLObjectElement",
        "ol" => "HTMLOListElement",
        "optgroup" => "HTMLOptGroupElement",
        "option" => "HTMLOptionElement",
        "output" => "HTMLOutputElement",
        "p" => "HTMLParagraphElement",
        "param" => "HTMLParamElement",
        "picture" => "HTMLPictureElement",
        "pre" | "listing" | "xmp" => "HTMLPreElement",
        "progress" => "HTMLProgressElement",
        "script" => "HTMLScriptElement",
        "select" => "HTMLSelectElement",
        "selectedcontent" => "HTMLSelectedContentElement",
        "slot" => "HTMLSlotElement",
        "source" => "HTMLSourceElement",
        "span" => "HTMLSpanElement",
        "style" => "HTMLStyleElement",
        "table" => "HTMLTableElement",
        "tbody" | "tfoot" | "thead" => "HTMLTableSectionElement",
        "td" | "th" => "HTMLTableCellElement",
        "template" => "HTMLTemplateElement",
        "textarea" => "HTMLTextAreaElement",
        "time" => "HTMLTimeElement",
        "title" => "HTMLTitleElement",
        "tr" => "HTMLTableRowElement",
        "track" => "HTMLTrackElement",
        "ul" => "HTMLUListElement",
        "video" => "HTMLVideoElement",
        "abbr" | "acronym" | "address" | "article" | "aside" | "b" | "basefont" | "bdi" | "bdo"
        | "big" | "center" | "cite" | "code" | "dd" | "dfn" | "dt" | "em" | "figcaption"
        | "figure" | "footer" | "header" | "hgroup" | "i" | "kbd" | "main" | "mark" | "nav"
        | "nobr" | "noembed" | "noframes" | "noscript" | "plaintext" | "rb" | "rp" | "rt"
        | "rtc" | "ruby" | "s" | "samp" | "search" | "section" | "small" | "strike" | "strong"
        | "sub" | "summary" | "sup" | "tt" | "u" | "var" | "wbr" => "HTMLElement",
        _ if name.contains('-') && name.starts_with(|c: char| c.is_ascii_lowercase()) => {
            "HTMLElement"
        }
        _ => "HTMLUnknownElement",
    }
}
