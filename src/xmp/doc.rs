//! An XMP packet as a tree that writes back exactly what it read.
//!
//! quick-xml tokenises (and so checks well-formedness); every node keeps the exact source text it
//! came from, and only the nodes we change are re-serialised. Attributes keep their own leading
//! whitespace and quotes, so changing one property of Lightroom's big `rdf:Description` start tag
//! leaves every other byte of it alone. Properties are found by namespace URI, not prefix.

use anyhow::{Result, bail};
use std::collections::HashMap;

pub const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const XMLNS: &str = "http://www.w3.org/2000/xmlns/";

#[derive(Debug, Clone)]
pub enum Node {
    Elem(Elem),
    /// Character data exactly as written (entity references included).
    Text(String),
    /// Comments, processing instructions (`<?xpacket …?>`), declarations, CDATA: kept verbatim.
    Other(String),
}

#[derive(Debug, Clone)]
pub struct Attr {
    /// Whitespace before the name (Lightroom puts each attribute on its own line).
    pub lead: String,
    pub name: String,
    /// `=` with any whitespace around it.
    pub eq: String,
    pub quote: char,
    /// The value as written (escaped).
    pub raw: String,
}

impl Attr {
    pub fn value(&self) -> String {
        unescape(&self.raw)
    }
}

#[derive(Debug, Clone)]
pub struct Elem {
    pub name: String,
    pub attrs: Vec<Attr>,
    /// Whitespace between the last attribute and `>` / `/>`.
    pub tail: String,
    /// The start tag exactly as read; `None` once changed (then rebuilt from the parts).
    raw_start: Option<String>,
    pub empty: bool,
    pub children: Vec<Node>,
    /// The end tag exactly as read (`</name>`); empty for `<name/>`.
    raw_end: String,
}

impl Elem {
    fn touch(&mut self) {
        self.raw_start = None;
    }

    pub fn attr(&self, name: &str) -> Option<&Attr> {
        self.attrs.iter().find(|a| a.name == name)
    }

    /// Text content (unescaped), ignoring child elements.
    pub fn text(&self) -> String {
        let raw: String = self.children.iter().filter_map(|n| if let Node::Text(t) = n { Some(t.as_str()) } else { None }).collect();
        unescape(&raw)
    }

    pub fn child_elems(&self) -> impl Iterator<Item = (usize, &Elem)> {
        self.children.iter().enumerate().filter_map(|(i, n)| if let Node::Elem(e) = n { Some((i, e)) } else { None })
    }

    pub fn set_attr_value(&mut self, i: usize, value: &str) {
        if self.attrs[i].value() != value {
            self.attrs[i].raw = escape(value, true);
            self.touch();
        }
    }

    /// Append an attribute, laid out like the existing ones (same leading whitespace as the last
    /// attribute, or the last `xmlns:` one for a namespace declaration).
    pub fn push_attr(&mut self, name: &str, value: &str) {
        let is_ns = name.starts_with("xmlns");
        let like = if is_ns { self.attrs.iter().rposition(|a| a.name.starts_with("xmlns")) } else { None }
            .or_else(|| self.attrs.iter().rposition(|a| !a.name.starts_with("xmlns")))
            .or(if self.attrs.is_empty() { None } else { Some(self.attrs.len() - 1) });
        let lead = like.map(|i| self.attrs[i].lead.clone()).unwrap_or_else(|| " ".into());
        let at = if is_ns { like.map(|i| i + 1).unwrap_or(self.attrs.len()) } else { self.attrs.len() };
        self.attrs.insert(at, Attr { lead, name: name.into(), eq: "=".into(), quote: '"', raw: escape(value, true) });
        self.touch();
    }

    pub fn remove_attr(&mut self, i: usize) {
        self.attrs.remove(i);
        self.touch();
    }

    /// Give attribute `i` another name (a prefix moved to another namespace); its value, quotes and
    /// layout stay.
    pub fn rename_attr(&mut self, i: usize, name: &str) {
        if self.attrs[i].name != name {
            self.attrs[i].name = name.into();
            self.touch();
        }
    }

    /// Give the element another name, start and end tag alike; everything inside stays as read.
    pub fn rename(&mut self, name: &str) {
        if self.name != name {
            if !self.empty {
                self.raw_end = format!("</{name}>");
            }
            self.name = name.into();
            self.touch();
        }
    }

    /// Whitespace that precedes child elements here ("\n   "), from an existing child, else the
    /// whitespace before the end tag plus one space.
    fn child_indent(&self) -> String {
        for (i, n) in self.children.iter().enumerate() {
            if let Node::Elem(_) = n {
                if let Some(Node::Text(t)) = i.checked_sub(1).and_then(|j| self.children.get(j))
                    && t.trim().is_empty()
                {
                    return t.clone();
                }
                break;
            }
        }
        match self.children.last() {
            Some(Node::Text(t)) if t.trim().is_empty() && t.contains('\n') => format!("{t} "),
            _ => "\n ".into(),
        }
    }

    /// Whitespace before the end tag (the last child, when it's blank).
    fn closing_ws(&self) -> Option<usize> {
        match self.children.last() {
            Some(Node::Text(t)) if t.trim().is_empty() => Some(self.children.len() - 1),
            _ => None,
        }
    }

    /// Insert a child element after the existing children, indented like them.
    pub fn push_child(&mut self, e: Elem, base_indent: &str) {
        if self.empty {
            self.empty = false;
            self.raw_end = format!("</{}>", self.name);
            self.touch();
            self.children.push(Node::Text(base_indent.to_string()));
        }
        let indent = self.child_indent();
        let at = self.closing_ws().unwrap_or(self.children.len());
        self.children.insert(at, Node::Elem(e));
        self.children.insert(at, Node::Text(indent));
    }

    /// Remove child `i` and the blank text in front of it.
    pub fn remove_child(&mut self, i: usize) {
        self.children.remove(i);
        if let Some(Node::Text(t)) = i.checked_sub(1).and_then(|j| self.children.get(j))
            && t.trim().is_empty()
        {
            self.children.remove(i - 1);
        }
    }

    /// The element as it reads in the file (children included).
    pub fn to_xml(&self) -> String {
        let mut s = String::new();
        self.write(&mut s);
        s
    }

    fn write(&self, out: &mut String) {
        match &self.raw_start {
            Some(r) => out.push_str(r),
            None => {
                out.push('<');
                out.push_str(&self.name);
                for a in &self.attrs {
                    out.push_str(&a.lead);
                    out.push_str(&a.name);
                    out.push_str(&a.eq);
                    out.push(a.quote);
                    out.push_str(&a.raw);
                    out.push(a.quote);
                }
                out.push_str(&self.tail);
                out.push_str(if self.empty { "/>" } else { ">" });
            }
        }
        if !self.empty {
            write_nodes(&self.children, out);
            out.push_str(&self.raw_end);
        }
    }
}

fn write_nodes(nodes: &[Node], out: &mut String) {
    for n in nodes {
        match n {
            Node::Elem(e) => e.write(out),
            Node::Text(t) | Node::Other(t) => out.push_str(t),
        }
    }
}

/// `<name a="1"\n  b='2' />` → (name, attributes, tail). The tag is well-formed (quick-xml checked it).
fn split_tag(raw: &str) -> Result<(String, Vec<Attr>, String)> {
    let inner = raw.strip_prefix('<').unwrap_or(raw);
    let inner = inner.strip_suffix("/>").or_else(|| inner.strip_suffix('>')).unwrap_or(inner);
    let b = inner.as_bytes();
    let mut i = b.iter().position(|c| c.is_ascii_whitespace()).unwrap_or(b.len());
    let name = inner[..i].to_string();
    let mut attrs = vec![];
    loop {
        let start = i;
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= b.len() {
            return Ok((name, attrs, inner[start..].to_string()));
        }
        let lead = inner[start..i].to_string();
        let n0 = i;
        while i < b.len() && b[i] != b'=' && !b[i].is_ascii_whitespace() {
            i += 1;
        }
        let an = inner[n0..i].to_string();
        let e0 = i;
        while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b'=') {
            i += 1;
        }
        let eq = inner[e0..i].to_string();
        let Some(&q) = b.get(i).filter(|q| **q == b'"' || **q == b'\'') else { bail!("bad attribute in <{name}>") };
        let v0 = i + 1;
        let Some(len) = inner[v0..].find(q as char) else { bail!("unterminated attribute in <{name}>") };
        attrs.push(Attr { lead, name: an, eq, quote: q as char, raw: inner[v0..v0 + len].to_string() });
        i = v0 + len + 1;
    }
}

#[derive(Debug, Clone)]
pub struct Doc {
    bom: bool,
    pub nodes: Vec<Node>,
}

impl Doc {
    pub fn parse(src: &str) -> Result<Doc> {
        use quick_xml::events::Event;
        let (bom, s) = match src.strip_prefix('\u{feff}') {
            Some(rest) => (true, rest),
            None => (false, src),
        };
        let mut r = quick_xml::Reader::from_str(s);
        r.config_mut().check_end_names = true;
        let mut stack: Vec<Elem> = vec![];
        let mut top: Vec<Node> = vec![];
        let mut pos = 0usize;
        fn push(stack: &mut [Elem], top: &mut Vec<Node>, n: Node) {
            match stack.last_mut() {
                Some(p) => p.children.push(n),
                None => top.push(n),
            }
        }
        loop {
            let ev = r.read_event().map_err(|e| anyhow::anyhow!("not valid XML at byte {}: {e}", r.error_position()))?;
            let end = r.buffer_position() as usize;
            let raw = s.get(pos..end).ok_or_else(|| anyhow::anyhow!("XML reader lost its place"))?;
            match ev {
                Event::Eof => break,
                Event::Start(_) => {
                    let (name, attrs, tail) = split_tag(raw)?;
                    stack.push(Elem {
                        name,
                        attrs,
                        tail,
                        raw_start: Some(raw.into()),
                        empty: false,
                        children: vec![],
                        raw_end: String::new(),
                    });
                }
                Event::Empty(_) => {
                    let (name, attrs, tail) = split_tag(raw)?;
                    let e = Elem { name, attrs, tail, raw_start: Some(raw.into()), empty: true, children: vec![], raw_end: String::new() };
                    push(&mut stack, &mut top, Node::Elem(e));
                }
                Event::End(_) => {
                    let mut e = stack.pop().ok_or_else(|| anyhow::anyhow!("unbalanced end tag"))?;
                    e.raw_end = raw.into();
                    push(&mut stack, &mut top, Node::Elem(e));
                }
                Event::Text(_) | Event::GeneralRef(_) => push(&mut stack, &mut top, Node::Text(raw.into())),
                _ => push(&mut stack, &mut top, Node::Other(raw.into())),
            }
            pos = end;
        }
        if !stack.is_empty() {
            bail!("unclosed <{}>", stack.last().map(|e| e.name.as_str()).unwrap_or(""));
        }
        if pos != s.len() {
            bail!("trailing data after the XML");
        }
        let d = Doc { bom, nodes: top };
        // Never edit what we can't reproduce exactly.
        if d.to_string() != src {
            bail!("this XMP doesn't read back identically; leaving it alone");
        }
        Ok(d)
    }

    pub fn write(&self) -> String {
        let mut out = String::new();
        if self.bom {
            out.push('\u{feff}');
        }
        write_nodes(&self.nodes, &mut out);
        out
    }

    /// Every `rdf:Description` under `rdf:RDF`, as child-index paths, with the namespaces in
    /// scope inside each.
    pub fn descriptions(&self) -> Vec<(Vec<usize>, Scope)> {
        let mut out = vec![];
        fn walk(nodes: &[Node], path: &mut Vec<usize>, scope: &Scope, in_rdf: bool, out: &mut Vec<(Vec<usize>, Scope)>) {
            for (i, n) in nodes.iter().enumerate() {
                let Node::Elem(e) = n else { continue };
                let sc = scope.with(e);
                let (uri, local) = sc.resolve(&e.name);
                path.push(i);
                if in_rdf && uri == RDF && local == "Description" {
                    out.push((path.clone(), sc));
                } else if uri == RDF && local == "RDF" {
                    walk(&e.children, path, &sc, true, out);
                } else if !in_rdf {
                    walk(&e.children, path, &sc, false, out);
                }
                path.pop();
            }
        }
        walk(&self.nodes, &mut vec![], &Scope::default(), false, &mut out);
        out
    }

    #[expect(clippy::expect_used, reason = "paths come from this document's own walk: never empty")]
    pub fn elem(&self, path: &[usize]) -> &Elem {
        let mut nodes = &self.nodes;
        let mut cur = None;
        for &i in path {
            let Node::Elem(e) = &nodes[i] else { unreachable!("paths only point at elements") };
            cur = Some(e);
            nodes = &e.children;
        }
        cur.expect("non-empty path")
    }

    #[expect(clippy::expect_used, reason = "paths come from this document's own walk: never empty")]
    pub fn elem_mut(&mut self, path: &[usize]) -> &mut Elem {
        let (first, rest) = path.split_first().expect("non-empty path");
        let Node::Elem(e) = &mut self.nodes[*first] else { unreachable!() };
        let mut e = e;
        for &i in rest {
            let Node::Elem(c) = &mut e.children[i] else { unreachable!() };
            e = c;
        }
        e
    }

    /// The indentation in front of the element at `path` ("\n  ").
    #[expect(clippy::expect_used, reason = "paths come from this document's own walk: never empty")]
    pub fn indent_of(&self, path: &[usize]) -> String {
        let (last, parent) = path.split_last().expect("non-empty path");
        let siblings = if parent.is_empty() { &self.nodes } else { &self.elem(parent).children };
        match last.checked_sub(1).and_then(|j| siblings.get(j)) {
            Some(Node::Text(t)) if t.trim().is_empty() => t.clone(),
            _ => "\n".into(),
        }
    }
}

impl std::fmt::Display for Doc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.write())
    }
}

/// Namespace prefixes in scope (prefix → URI; "" is the default namespace).
#[derive(Debug, Clone, Default)]
pub struct Scope(HashMap<String, String>);

impl Scope {
    pub fn with(&self, e: &Elem) -> Scope {
        let mut s = self.clone();
        for a in &e.attrs {
            if a.name == "xmlns" {
                s.0.insert(String::new(), a.value());
            } else if let Some(p) = a.name.strip_prefix("xmlns:") {
                s.0.insert(p.into(), a.value());
            }
        }
        s
    }

    /// `crs:Exposure2012` → (URI, "Exposure2012"). Attributes without a prefix have no namespace.
    pub fn resolve<'a>(&self, qname: &'a str) -> (String, &'a str) {
        match qname.split_once(':') {
            Some(("xmlns", l)) => (XMLNS.into(), l),
            Some((p, l)) => (self.0.get(p).cloned().unwrap_or_default(), l),
            None => (self.0.get("").cloned().unwrap_or_default(), qname),
        }
    }

    pub fn prefix_for(&self, uri: &str) -> Option<&str> {
        let mut found: Vec<&str> = self.0.iter().filter(|(p, u)| *u == uri && !p.is_empty()).map(|(p, _)| p.as_str()).collect();
        found.sort();
        found.first().copied()
    }

    pub fn has_prefix(&self, p: &str) -> bool {
        self.0.contains_key(p)
    }
}

pub fn escape(s: &str, attr: bool) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' if attr => o.push_str("&quot;"),
            _ => o.push(c),
        }
    }
    o
}

pub fn unescape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        o.push_str(&rest[..i]);
        let tail = &rest[i..];
        let Some(j) = tail.find(';') else {
            o.push_str(tail);
            return o;
        };
        let ent = &tail[1..j];
        let c = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => ent
                .strip_prefix("#x")
                .or_else(|| ent.strip_prefix("#X"))
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| ent.strip_prefix('#').and_then(|d| d.parse().ok()))
                .and_then(char::from_u32),
        };
        match c {
            Some(c) => o.push(c),
            None => o.push_str(&tail[..=j]),
        }
        rest = &tail[j + 1..];
    }
    o.push_str(rest);
    o
}

/// Parse a fragment (one element) for insertion, e.g. a new `<dc:subject>` bag.
pub fn fragment(xml: &str) -> Result<Elem> {
    let d = Doc::parse(xml)?;
    d.nodes.into_iter().find_map(|n| if let Node::Elem(e) = n { Some(e) } else { None }).ok_or_else(|| anyhow::anyhow!("no element"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_every_kind_of_node_exactly() {
        let src = "\u{feff}<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\r\n <!-- a comment -->\n <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n  <rdf:Description rdf:about=\"\"\n    xmlns:dc='http://purl.org/dc/elements/1.1/'\n   dc:format = \"image/x-sony-arw\" >\n   <dc:title><rdf:Alt><rdf:li xml:lang=\"x-default\">Fish &amp; chips &#233; <![CDATA[<raw>]]></rdf:li></rdf:Alt></dc:title>\n   <dc:empty/>\n  </rdf:Description>\n </rdf:RDF>\n</x:xmpmeta>\n<?xpacket end=\"w\"?>";
        let d = Doc::parse(src).unwrap();
        assert_eq!(d.write(), src);
        let (p, sc) = &d.descriptions()[0];
        let desc = d.elem(p);
        assert_eq!(sc.resolve("dc:format").0, "http://purl.org/dc/elements/1.1/");
        assert_eq!(desc.attr("dc:format").unwrap().value(), "image/x-sony-arw");
        let title = desc.child_elems().next().unwrap().1;
        assert_eq!(title.name, "dc:title");
    }

    #[test]
    fn refuses_broken_xml() {
        assert!(Doc::parse("<a><b></a>").is_err());
        assert!(Doc::parse("<a x=\"1></a>").is_err());
        assert!(Doc::parse("<a>").is_err());
    }

    #[test]
    fn changing_one_attribute_leaves_the_rest_of_the_tag_alone() {
        let src = "<r:RDF xmlns:r=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><r:Description\n   a:x=\"1\"\n   a:y='2' xmlns:a=\"u\">\n </r:Description></r:RDF>";
        let mut d = Doc::parse(src).unwrap();
        let p = d.descriptions()[0].0.clone();
        let e = d.elem_mut(&p);
        e.set_attr_value(0, "3 & 4");
        e.push_attr("a:z", "5");
        e.push_attr("xmlns:b", "v");
        assert_eq!(
            d.write(),
            "<r:RDF xmlns:r=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><r:Description\n   a:x=\"3 &amp; 4\"\n   a:y='2' xmlns:a=\"u\" xmlns:b=\"v\"\n   a:z=\"5\">\n </r:Description></r:RDF>"
        );
    }

    #[test]
    fn unescape_handles_entities() {
        assert_eq!(unescape("a &amp; b &lt;c&gt; &#233;&#xE9; &bogus; &"), "a & b <c> éé &bogus; &");
        assert_eq!(escape("a&\"<", true), "a&amp;&quot;&lt;");
    }
}
