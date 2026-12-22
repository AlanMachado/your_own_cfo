//! Generic streaming XML reader: stores each element's text by path
//! (`nfeProc/NFe/infNFe/ide/mod`) plus the `Id` attribute. Namespace prefixes are ignored.
//! The invoice items (`det`) are the exception: each one keeps its own fields together,
//! because optional fields would otherwise lose track of the item they belong to.
//! `quick-xml` resolves neither external entities nor DTDs.

use std::collections::HashMap;

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

use crate::error::ParseError;

/// Maximum accepted nesting depth, to reject malicious XML.
const MAX_DEPTH: usize = 64;

/// Invoice item element, repeated once per item.
const ITEM: &str = "det";

#[derive(Debug, Default)]
pub struct XmlIndex {
    pub root: Option<String>,
    texts: HashMap<String, Vec<String>>,
    ids: HashMap<String, String>,
    items: Vec<HashMap<String, String>>,
}

impl XmlIndex {
    /// First text found at the path.
    pub fn text(&self, path: &str) -> Option<&str> {
        self.texts
            .get(path)
            .and_then(|v| v.first())
            .map(String::as_str)
    }

    /// Every text at the path, in document order (e.g. installments).
    pub fn texts(&self, path: &str) -> &[String] {
        self.texts.get(path).map(Vec::as_slice).unwrap_or(&[])
    }

    /// Texts of each invoice item by path inside it (`prod/CFOP`), in document order.
    pub fn items(&self) -> &[HashMap<String, String>] {
        &self.items
    }

    /// `Id` attribute of the element at the path.
    pub fn id(&self, path: &str) -> Option<&str> {
        self.ids.get(path).map(String::as_str)
    }
}

fn local_name(e: &BytesStart<'_>) -> String {
    e.local_name().as_ref().to_owned()
}

fn xml_error(e: impl std::fmt::Display) -> ParseError {
    ParseError::InvalidXml(e.to_string())
}

pub fn index_xml(xml: &[u8]) -> Result<XmlIndex, ParseError> {
    let mut reader = Reader::from_reader(xml);
    reader.config_mut().trim_text(true);

    let mut index = XmlIndex::default();
    // Stack of (element name, accumulated text).
    let mut stack: Vec<(String, String)> = Vec::new();
    let mut buf = Vec::new();

    let path_of = |stack: &[(String, String)], name: &str| {
        let mut parts: Vec<&str> = stack.iter().map(|(n, _)| n.as_str()).collect();
        parts.push(name);
        parts.join("/")
    };

    loop {
        match reader.read_event_into(&mut buf).map_err(xml_error)? {
            Event::Start(e) => {
                let name = local_name(&e);
                if stack.len() >= MAX_DEPTH {
                    return Err(ParseError::InvalidXml("nesting too deep".into()));
                }
                if index.root.is_none() {
                    index.root = Some(name.clone());
                }
                store_id(&mut index, &e, path_of(&stack, &name))?;
                if name == ITEM {
                    index.items.push(HashMap::new());
                }
                stack.push((name, String::new()));
            }
            Event::Empty(e) => {
                let name = local_name(&e);
                if index.root.is_none() {
                    index.root = Some(name.clone());
                }
                store_id(&mut index, &e, path_of(&stack, &name))?;
            }
            Event::Text(t) => {
                if let Some((_, text)) = stack.last_mut() {
                    text.push_str(&t.xml10_content());
                }
            }
            Event::CData(c) => {
                if let Some((_, text)) = stack.last_mut() {
                    text.push_str(&c.xml10_content());
                }
            }
            Event::GeneralRef(r) => {
                if let Some((_, text)) = stack.last_mut() {
                    let name = r.xml10_content();
                    let ch = match name.as_ref() {
                        "amp" => Some('&'),
                        "lt" => Some('<'),
                        "gt" => Some('>'),
                        "quot" => Some('"'),
                        "apos" => Some('\''),
                        _ => r.resolve_char_ref().map_err(xml_error)?,
                    };
                    let ch =
                        ch.ok_or_else(|| ParseError::InvalidXml(format!("entity &{name};")))?;
                    text.push(ch);
                }
            }
            Event::End(_) => {
                let Some((name, text)) = stack.pop() else {
                    return Err(ParseError::InvalidXml("closing tag without opening".into()));
                };
                let text = text.trim();
                if text.is_empty() {
                    continue;
                }
                let item_depth = stack.iter().position(|(n, _)| n == ITEM);
                if let (Some(depth), Some(item)) = (item_depth, index.items.last_mut()) {
                    item.entry(path_of(&stack[depth + 1..], &name))
                        .or_insert_with(|| text.to_owned());
                } else {
                    index
                        .texts
                        .entry(path_of(&stack, &name))
                        .or_default()
                        .push(text.to_owned());
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }

    if index.root.is_none() {
        return Err(ParseError::InvalidXml("empty document".into()));
    }
    Ok(index)
}

fn store_id(index: &mut XmlIndex, e: &BytesStart<'_>, path: String) -> Result<(), ParseError> {
    for attribute in e.attributes() {
        let attribute = attribute.map_err(xml_error)?;
        if attribute.key.local_name().as_ref() == "Id" {
            index.ids.insert(path, attribute.value.into_owned());
            break;
        }
    }
    Ok(())
}
