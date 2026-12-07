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
const SKIPPED: [&str; 20] = [
    "script", "style", "head", "title", "meta", "link", "base", "noscript", "iframe", "frame",
    "frameset", "object", "embed", "applet", "form", "textarea", "svg", "math", "template", "xmp",
];

/// Elements without an end tag.
const VOID: [&str; 14] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

/// Elements whose end tag may be left out; the HTML parser closes them when the next one starts, so
/// a sequence of them does not nest.
const OPTIONAL_END: [&str; 15] = [
    "p", "li", "dt", "dd", "option", "optgroup", "tr", "td", "th", "tbody", "thead", "tfoot",
    "colgroup", "rt", "rp",
];

/// Elements whose content is raw text up to their end tag.
const RAW_TEXT: [&str; 9] = [
    "script", "style", "textarea", "title", "xmp", "iframe", "noembed", "noframes", "noscript",
];

/// Private-use characters around the images the converter writes, so that the link handler can tell
/// them from text; removed from the input before and from the output after conversion.
const IMG_START: char = '\u{E000}';
const IMG_END: char = '\u{E001}';

/// The nesting depth of the elements in `html`, estimated with a small tokenizer that follows the
/// HTML rules that matter for depth: `<div/>` opens an element (only void elements have no end
/// tag), quotes count only around attribute values, an end tag closes the innermost open element of
/// its name and is ignored when none is open, raw-text elements are skipped. Stops counting above
/// `MAX_DEPTH`.
pub fn depth(html: &str) -> usize {
    let b = html.as_bytes();
    let lower = html.to_ascii_lowercase();
    let mut stack: Vec<String> = Vec::new();
    let mut max = 0usize;
    let mut i = 0usize;
    while i < b.len() {
        if b.get(i) != Some(&b'<') {
            i += 1;
            continue;
        }
        if lower.get(i..).is_some_and(|r| r.starts_with("<!--")) {
            i = lower
                .get(i + 4..)
                .and_then(|r| r.find("-->"))
                .map_or(b.len(), |j| i + 4 + j + 3);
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
        let name = lower.get(start..j).unwrap_or("").to_string();
        // to the end of the tag: quotes only right after `=`
        let mut k = j;
        while let Some(&c) = b.get(k) {
            if c == b'>' {
                break;
            }
            if c == b'=' {
                k += 1;
                while b.get(k).is_some_and(|c| c.is_ascii_whitespace()) {
                    k += 1;
                }
                if let Some(&q) = b.get(k)
                    && (q == b'"' || q == b'\'')
                {
                    k = html
                        .get(k + 1..)
                        .and_then(|r| r.find(char::from(q)))
                        .map_or(b.len(), |e| k + 1 + e + 1);
                    continue;
                }
                continue;
            }
            k += 1;
        }
        i = k + 1;
        if close {
            if let Some(pos) = stack.iter().rposition(|n| *n == name) {
                stack.truncate(pos);
            }
            continue;
        }
        if RAW_TEXT.contains(&name.as_str()) {
            let end = format!("</{name}");
            i = lower
                .get(i..)
                .and_then(|r| r.find(&end))
                .map_or(b.len(), |e| i + e);
            continue;
        }
        if !VOID.contains(&name.as_str()) && !OPTIONAL_END.contains(&name.as_str()) {
            stack.push(name);
            max = max.max(stack.len());
            if max > MAX_DEPTH {
                return max;
            }
        }
    }
    max
}

/// Text of a link: images written by the converter stay as they are, everything else becomes a
/// label (one line, without brackets and backslashes), so text cannot close the link and open
/// another one.
fn link_text(raw: &str) -> String {
    let mut out = String::new();
    let mut rest = raw;
    while let Some(s) = rest.find(IMG_START) {
        out.push_str(&clean::label(rest.get(..s).unwrap_or("")));
        let after = rest.get(s..).unwrap_or("");
        match after.find(IMG_END) {
            Some(e) => {
                out.push(' ');
                out.push_str(after.get(..e + IMG_END.len_utf8()).unwrap_or(""));
                out.push(' ');
                rest = after.get(e + IMG_END.len_utf8()..).unwrap_or("");
            }
            None => rest = "",
        }
    }
    out.push_str(&clean::label(rest));
    clean::line(&out)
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
    url.trim()
        .split(':')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn has_scheme(url: &str) -> bool {
    let t = url.trim();
    t.find(':').is_some_and(|i| {
        t.get(..i).is_some_and(|s| {
            !s.is_empty()
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
        })
    })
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
        let src = el
            .node
            .attr("src")
            .map(|s| s.to_string())
            .unwrap_or_default();
        let alt = clean::label(
            &el.node
                .attr("alt")
                .map(|s| s.to_string())
                .unwrap_or_default(),
        );
        let out = match scheme(&src).as_str() {
            "cid" => match img_files.get(&clean::content_id(&src)) {
                Some(path) => format!("{IMG_START}![{alt}](<{path}>){IMG_END}"),
                None => {
                    if let Ok(mut u) = img_unresolved.lock() {
                        u.push(clean::line(&src));
                    }
                    alt
                }
            },
            "http" | "https" if has_scheme(&src) => format!(
                "{IMG_START}![{alt}](<{}>){IMG_END}",
                clean::link_target(src.trim())
            ),
            _ => alt,
        };
        Some(out.into())
    };

    let a_files = Arc::clone(&files);
    let anchor = move |h: &dyn Handlers, el: &Element| -> Option<HandlerResult> {
        let text = link_text(&h.walk_children_content(el.node, el.context));
        let href = el
            .node
            .attr("href")
            .map(|s| s.to_string())
            .unwrap_or_default();
        let target = match scheme(&href).as_str() {
            "http" | "https" | "mailto" if has_scheme(&href) => {
                Some(clean::link_target(href.trim()))
            }
            "cid" => a_files.get(&clean::content_id(&href)).cloned(),
            _ => None,
        };
        let out = match target {
            Some(t) if !text.is_empty() => format!("[{text}](<{t}>)"),
            Some(t) => format!("[{}](<{t}>)", clean::label(&t)),
            None => text,
        };
        Some(out.into())
    };

    let converter = HtmlToMarkdown::builder()
        .skip_tags(SKIPPED.to_vec())
        .add_handler(vec!["img"], img)
        .add_handler(vec!["a"], anchor)
        .build();
    let input: String = html
        .chars()
        .filter(|c| *c != IMG_START && *c != IMG_END)
        .collect();
    let markdown = converter
        .convert(input.as_str())
        .map_err(|_| Skip::Failed)?;
    let markdown: String = markdown
        .chars()
        .filter(|c| *c != IMG_START && *c != IMG_END)
        .collect();
    let unresolved = unresolved.lock().map(|u| u.clone()).unwrap_or_default();
    Ok(Converted {
        markdown: clean::text(&markdown),
        unresolved,
    })
}
