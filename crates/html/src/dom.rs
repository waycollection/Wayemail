//! The document: parsed as browsers do, then only what may be shown of it.

use html5ever::{
    Attribute, QualName,
    interface::{ElemName, ElementFlags, NodeOrText, QuirksMode, TreeSink},
    tendril::{StrTendril, TendrilSink as _},
};
use std::{
    borrow::Cow,
    cell::{Ref, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

/// Deeper than any real message. What's further in is left out, rather than overflow the stack.
const DEEPEST: usize = 220;

/// How many elements and texts a page may have, and how long reading it may take. The longest
/// newsletters have some thousands, read in milliseconds.
const MOST: usize = 100_000;
const LONGEST: Duration = Duration::from_secs(2);
const PIECE: usize = 4096;

#[derive(Clone, Debug)]
pub enum Node {
    Element { tag: String, attributes: Vec<(String, String)>, children: Vec<Node> },
    Text(String),
}

impl Node {
    pub fn attribute(&self, name: &str) -> Option<&str> {
        match self {
            Self::Element { attributes, .. } => {
                attributes.iter().find(|(known, _)| known == name).map(|(_, value)| value.as_str())
            }
            Self::Text(_) => None,
        }
    }

    pub fn tag(&self) -> &str {
        match self {
            Self::Element { tag, .. } => tag,
            Self::Text(_) => "",
        }
    }

    pub fn children(&self) -> &[Node] {
        match self {
            Self::Element { children, .. } => children,
            Self::Text(_) => &[],
        }
    }
}

pub struct Document {
    pub body: Node,
    /// The text of every `<style>`.
    pub styles: Vec<String>,
}

/// What never shows, with everything in it: what runs, what asks for something, what brings
/// something else in.
const NEVER: [&str; 27] = [
    "script", "style", "head", "title", "meta", "link", "base", "iframe", "frame", "frameset", "object", "embed", "applet",
    "noscript", "template", "svg", "math", "canvas", "video", "audio", "input", "select", "textarea", "param", "source",
    "track", "map",
];

pub fn parse(html: &str) -> Document {
    let mut parser = html5ever::parse_document(Sink::default(), Default::default());
    let (mut rest, began) = (html, Instant::now());
    // A piece at a time: a page made to grow, or to take ever longer, ends where that's seen.
    while !rest.is_empty() && parser.tokenizer.sink.sink.nodes.borrow().len() < MOST && began.elapsed() < LONGEST {
        let (piece, after) = rest.split_at(rest.floor_char_boundary(PIECE));
        parser.process(piece.into());
        rest = after;
    }
    let sink = parser.finish();
    let nodes = sink.nodes.into_inner();
    let mut styles = Vec::new();
    for node in &nodes {
        if let Raw::Element { name, .. } = &node.raw
            && &*name.local == "style"
            // One that was taken out, or for something else than the screen.
            && node.parent.is_some()
        {
            let text: String = node.children.iter().filter_map(|child| nodes[*child].text()).collect();
            styles.push(text);
        }
    }
    let body = find(&nodes, 0, "body").map_or_else(
        || Node::Element { tag: "body".into(), attributes: vec![], children: vec![] },
        |at| clean(&nodes, at, 0).unwrap_or(Node::Text(String::new())),
    );
    Document { body, styles }
}

fn find(nodes: &[Built], from: usize, tag: &str) -> Option<usize> {
    let mut left = vec![from];
    while let Some(at) = left.pop() {
        if matches!(&nodes[at].raw, Raw::Element { name, .. } if &*name.local == tag) {
            return Some(at);
        }
        left.extend(nodes[at].children.iter().rev());
    }
    None
}

fn clean(nodes: &[Built], at: usize, depth: usize) -> Option<Node> {
    match &nodes[at].raw {
        Raw::Text(text) => Some(Node::Text(text.borrow().clone())),
        Raw::Element { name, attributes } => {
            let tag = name.local.to_ascii_lowercase().to_string();
            if NEVER.contains(&tag.as_str()) || depth > DEEPEST {
                return None;
            }
            let attributes = attributes.borrow();
            let attributes = attributes
                .iter()
                .map(|attribute| (attribute.name.local.to_ascii_lowercase().to_string(), attribute.value.to_string()))
                // Nothing here runs them; they aren't even kept.
                .filter(|(name, _)| !name.starts_with("on"))
                .collect();
            let children = nodes[at].children.iter().filter_map(|child| clean(nodes, *child, depth + 1)).collect();
            Some(Node::Element { tag, attributes, children })
        }
        Raw::Other => None,
    }
}

/// Writes a node out as HTML.
pub fn write(node: &Node, out: &mut String) {
    let escape = |text: &str| text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
    match node {
        Node::Text(text) => out.push_str(&escape(text)),
        Node::Element { tag, attributes, children } => {
            // A page's own frame isn't part of what's in it.
            let safe = |name: &str| !name.is_empty() && name.chars().all(|letter| letter.is_ascii_alphanumeric() || matches!(letter, '-' | '_' | ':'));
            let framed = !matches!(tag.as_str(), "html" | "body") && safe(tag);
            if framed {
                out.push('<');
                out.push_str(tag);
                for (name, value) in attributes {
                    let script = value.trim_start().get(..11).is_some_and(|start| start.eq_ignore_ascii_case("javascript:"));
                    if safe(name) && !script {
                        out.push_str(&format!(" {name}=\"{}\"", escape(value)));
                    }
                }
                out.push('>');
            }
            for child in children {
                write(child, out);
            }
            if framed && !matches!(tag.as_str(), "br" | "img" | "hr" | "wbr" | "col" | "area") {
                out.push_str(&format!("</{tag}>"));
            }
        }
    }
}

enum Raw {
    Element { name: Rc<QualName>, attributes: RefCell<Vec<Attribute>> },
    Text(RefCell<String>),
    /// The document, comments.
    Other,
}

struct Built {
    raw: Raw,
    parent: Option<usize>,
    children: Vec<usize>,
}

impl Built {
    fn text(&self) -> Option<String> {
        match &self.raw {
            Raw::Text(text) => Some(text.borrow().clone()),
            _ => None,
        }
    }
}

/// Takes what the parser finds.
struct Sink {
    nodes: RefCell<Vec<Built>>,
}

impl Default for Sink {
    fn default() -> Self {
        Self { nodes: RefCell::new(vec![Built { raw: Raw::Other, parent: None, children: vec![] }]) }
    }
}

#[derive(Debug)]
struct Name(Rc<QualName>);

impl ElemName for Name {
    fn ns(&self) -> &html5ever::Namespace {
        &self.0.ns
    }
    fn local_name(&self) -> &html5ever::LocalName {
        &self.0.local
    }
}

impl Sink {
    fn add(&self, raw: Raw) -> usize {
        let mut nodes = self.nodes.borrow_mut();
        nodes.push(Built { raw, parent: None, children: vec![] });
        nodes.len() - 1
    }

    fn detach(&self, at: usize) {
        let mut nodes = self.nodes.borrow_mut();
        if let Some(parent) = nodes[at].parent.take() {
            nodes[parent].children.retain(|child| *child != at);
        }
    }

    /// Puts something among a node's children, before the one at `place`.
    fn insert(&self, parent: usize, place: usize, child: NodeOrText<usize>) {
        let at = match child {
            NodeOrText::AppendNode(at) => at,
            NodeOrText::AppendText(text) => {
                let nodes: Ref<'_, Vec<Built>> = self.nodes.borrow();
                // Text after text is one.
                if let Some(before) = place.checked_sub(1)
                    && let Raw::Text(known) = &nodes[nodes[parent].children[before]].raw
                {
                    known.borrow_mut().push_str(&text);
                    return;
                }
                drop(nodes);
                self.add(Raw::Text(RefCell::new(text.to_string())))
            }
        };
        self.detach(at);
        let mut nodes = self.nodes.borrow_mut();
        nodes[at].parent = Some(parent);
        let place = place.min(nodes[parent].children.len());
        nodes[parent].children.insert(place, at);
    }
}

impl TreeSink for Sink {
    type Handle = usize;
    type Output = Self;
    type ElemName<'a> = Name;

    fn finish(self) -> Self {
        self
    }
    fn parse_error(&self, _: Cow<'static, str>) {}
    fn get_document(&self) -> usize {
        0
    }
    fn elem_name<'a>(&'a self, target: &'a usize) -> Name {
        match &self.nodes.borrow()[*target].raw {
            Raw::Element { name, .. } => Name(name.clone()),
            _ => unreachable!("only elements are asked for their names"),
        }
    }
    fn create_element(&self, name: QualName, attributes: Vec<Attribute>, _: ElementFlags) -> usize {
        self.add(Raw::Element { name: Rc::new(name), attributes: RefCell::new(attributes) })
    }
    fn create_comment(&self, _: StrTendril) -> usize {
        self.add(Raw::Other)
    }
    fn create_pi(&self, _: StrTendril, _: StrTendril) -> usize {
        self.add(Raw::Other)
    }
    fn append(&self, parent: &usize, child: NodeOrText<usize>) {
        let place = self.nodes.borrow()[*parent].children.len();
        self.insert(*parent, place, child);
    }
    fn append_based_on_parent_node(&self, element: &usize, before: &usize, child: NodeOrText<usize>) {
        if self.nodes.borrow()[*element].parent.is_some() {
            self.append_before_sibling(element, child);
        } else {
            self.append(before, child);
        }
    }
    fn append_doctype_to_document(&self, _: StrTendril, _: StrTendril, _: StrTendril) {}
    fn get_template_contents(&self, target: &usize) -> usize {
        *target
    }
    fn same_node(&self, one: &usize, other: &usize) -> bool {
        one == other
    }
    fn set_quirks_mode(&self, _: QuirksMode) {}
    fn append_before_sibling(&self, sibling: &usize, new: NodeOrText<usize>) {
        if let NodeOrText::AppendNode(at) = &new {
            self.detach(*at);
        }
        let found = {
            let nodes = self.nodes.borrow();
            nodes[*sibling].parent.and_then(|parent| {
                Some((parent, nodes[parent].children.iter().position(|child| child == sibling)?))
            })
        };
        if let Some((parent, place)) = found {
            self.insert(parent, place, new);
        }
    }
    fn add_attrs_if_missing(&self, target: &usize, new: Vec<Attribute>) {
        if let Raw::Element { attributes, .. } = &self.nodes.borrow()[*target].raw {
            let mut attributes = attributes.borrow_mut();
            for attribute in new {
                if !attributes.iter().any(|known| known.name == attribute.name) {
                    attributes.push(attribute);
                }
            }
        }
    }
    fn remove_from_parent(&self, target: &usize) {
        self.detach(*target);
    }
    fn reparent_children(&self, node: &usize, new: &usize) {
        let mut nodes = self.nodes.borrow_mut();
        let children = std::mem::take(&mut nodes[*node].children);
        for child in &children {
            nodes[*child].parent = Some(*new);
        }
        nodes[*new].children.extend(children);
    }
}
