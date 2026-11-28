//! HTML body to Markdown. A panic cannot be caught in a WebAssembly component (it aborts the whole
//! order), so the converter only runs on input that passed a size and nesting check. Dangerous and
//! useless elements are dropped; links and images keep only safe schemes; `cid:` images point to
//! the attachment's file in the view.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use htmd::HtmlToMarkdown;
use htmd::element_handler::{Element, HandlerResult, Handlers};

use crate::clean;

/// Largest HTML body converted, in bytes.
pub const MAX_HTML: usize = 2 * 1024 * 1024;
/// Deepest element nesting converted.
pub const MAX_DEPTH: usize = 256;

/// Elements dropped with their content.
const SKIPPED: [&str; 15] =
    ["script", "style", "head", "title", "meta", "link", "noscript", "iframe", "frame", "object", "embed", "applet", "form", "svg", "template"];

/// Elements without an end tag.
const VOID: [&str; 14] = ["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr"];

/// Elements whose end tag may be left out; the HTML parser closes them itself, so they do not
/// deepen the tree the way an unclosed tag in the source would suggest.
const OPTIONAL_END: [&str; 15] =
    ["p", "li", "dt", "dd", "option", "optgroup", "tr", "td", "th", "tbody", "thead", "tfoot", "colgroup", "rt", "rp"];

/// The nesting depth of the elements in `html`, estimated from the tags without parsing.
pub fn depth(html: &str) -> usize {
    let b = html.as_bytes();
    let (mut i, mut d, mut max) = (0usize, 0usize, 0usize);
    while i < b.len() {
        if b.get(i) != Some(&b'<') {
            i += 1;
            continue;
        }
        if html.get(i..).is_some_and(|r| r.starts_with("<!--")) {
            i = html.get(i + 4..).and_then(|r| r.find("-->")).map_or(b.len(), |j| i + 4 + j + 3);
            continue;
        }
        let close = b.get(i + 1) == Some(&b'/');
        let start = if close { i + 2 } else { i + 1 };
        let mut j = start;
        while b.get(j).is_some_and(|c| c.is_ascii_alphanumeric()) {
            j += 1;
        }
        if j == start {
            i += 1;
            continue;
        }
        let name = html.get(start..j).unwrap_or("").to_ascii_lowercase();
        let end = html.get(j..).and_then(|r| r.find('>')).map_or(b.len(), |k| j + k);
        let self_closing = end > 0 && b.get(end - 1) == Some(&b'/');
        let counts = !VOID.contains(&name.as_str()) && !OPTIONAL_END.contains(&name.as_str());
        if counts {
            if close {
                d = d.saturating_sub(1);
            } else if !self_closing {
                d += 1;
                max = max.max(d);
            }
        }
        i = end + 1;
    }
    max
}

/// Why the HTML was not converted.
#[derive(Debug, PartialEq, Eq)]
pub enum Skip {
    TooLarge,
    TooDeep,
    Failed,
}

/// Markdown made from HTML, with the `cid:` references that matched no attachment.
pub struct Converted {
    pub markdown: String,
    pub unresolved: Vec<String>,
}

fn scheme(url: &str) -> String {
    url.trim().split(':').next().unwrap_or("").to_ascii_lowercase()
}

fn has_scheme(url: &str) -> bool {
    let t = url.trim();
    t.find(':').is_some_and(|i| t.get(..i).is_some_and(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))))
}

/// Converts an HTML body. `files` maps normalised Content-IDs (see `clean::content_id`) to the
/// relative path of the attachment's file, already percent-encoded.
pub fn to_markdown(html: &str, files: &HashMap<String, String>) -> Result<Converted, Skip> {
    if html.len() > MAX_HTML {
        return Err(Skip::TooLarge);
    }
    if depth(html) > MAX_DEPTH {
        return Err(Skip::TooDeep);
    }
    let files = Arc::new(files.clone());
    let unresolved = Arc::new(Mutex::new(Vec::<String>::new()));

    let img_files = Arc::clone(&files);
    let img_unresolved = Arc::clone(&unresolved);
    let img = move |_: &dyn Handlers, el: &Element| -> Option<HandlerResult> {
        let src = el.node.attr("src").map(|s| s.to_string()).unwrap_or_default();
        let alt = clean::label(&el.node.attr("alt").map(|s| s.to_string()).unwrap_or_default());
        let out = match scheme(&src).as_str() {
            "cid" => match img_files.get(&clean::content_id(&src)) {
                Some(path) => format!("![{alt}](<{path}>)"),
                None => {
                    if let Ok(mut u) = img_unresolved.lock() {
                        u.push(clean::line(&src));
                    }
                    alt
                }
            },
            "http" | "https" if has_scheme(&src) => format!("![{alt}](<{}>)", clean::link_target(src.trim())),
            _ => alt,
        };
        Some(out.into())
    };

    let a_files = Arc::clone(&files);
    let anchor = move |h: &dyn Handlers, el: &Element| -> Option<HandlerResult> {
        let text = h.walk_children_content(el.node, el.context);
        let text = text.trim().replace(['\r', '\n'], " ");
        let href = el.node.attr("href").map(|s| s.to_string()).unwrap_or_default();
        let target = match scheme(&href).as_str() {
            "http" | "https" | "mailto" if has_scheme(&href) => Some(clean::link_target(href.trim())),
            "cid" => a_files.get(&clean::content_id(&href)).cloned(),
            _ => None,
        };
        let out = match target {
            Some(t) if !text.is_empty() => format!("[{text}](<{t}>)"),
            Some(t) => format!("[{t}](<{t}>)"),
            None => text,
        };
        Some(out.into())
    };

    let converter = HtmlToMarkdown::builder().skip_tags(SKIPPED.to_vec()).add_handler(vec!["img"], img).add_handler(vec!["a"], anchor).build();
    let markdown = converter.convert(html).map_err(|_| Skip::Failed)?;
    let unresolved = unresolved.lock().map(|u| u.clone()).unwrap_or_default();
    Ok(Converted { markdown: clean::text(&markdown), unresolved })
}
