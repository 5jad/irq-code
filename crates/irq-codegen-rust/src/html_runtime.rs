// ---------------------------------------------------------------- HTML runtime
//
// Building HTML for `text`, `element`, `fragment`, `page`, `trusted_html`,
// `stylesheet` and `script`.
// One file, used twice: the Rust backend pastes its text into every program,
// and the reference interpreter compiles it (`include!`), so both escape
// exactly alike. It must stay plain Rust that compiles under editions 2015,
// 2021 and 2024, without `use` lines.
//
// An `Html` value is text that is already safe: user text only enters through
// `text` (escaped), element and attribute names come from fixed lists (checked
// by the compiler and again here), attribute values are escaped, and URL
// attributes cannot hold `javascript:` or other schemes.

/// Escapes text for an HTML body or a quoted attribute value.
#[allow(dead_code)]
pub fn __rt_html_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

#[allow(dead_code)]
const __RT_HTML_ELEMENTS: &[&str] = &[
    "a", "abbr", "article", "aside", "b", "blockquote", "br", "button", "caption", "code",
    "dd", "details", "div", "dl", "dt", "em", "fieldset", "figcaption", "figure", "footer",
    "form", "h1", "h2", "h3", "h4", "h5", "h6", "header", "hr", "i", "img", "input", "label",
    "legend", "li", "main", "mark", "nav", "ol", "optgroup", "option", "p", "pre", "q", "s",
    "section", "select", "small", "span", "strong", "sub", "summary", "sup", "table", "tbody",
    "td", "textarea", "tfoot", "th", "thead", "time", "tr", "u", "ul",
];

#[allow(dead_code)]
const __RT_HTML_ATTRIBUTES: &[&str] = &[
    "action", "alt", "autocomplete", "checked", "class", "cols", "colspan", "datetime", "dir",
    "disabled", "for", "height", "hidden", "href", "id", "lang", "max", "maxlength", "method",
    "min", "minlength", "multiple", "name", "open", "pattern", "placeholder", "readonly",
    "required", "role", "rows", "rowspan", "selected", "src", "step", "title", "type", "value",
    "width",
];

#[allow(dead_code)]
fn __rt_html_attribute_ok(name: &str) -> bool {
    if __RT_HTML_ATTRIBUTES.contains(&name) {
        return true;
    }
    for prefix in ["aria-", "data-"].iter() {
        if name.starts_with(prefix) {
            let rest = &name[prefix.len()..];
            return !rest.is_empty()
                && rest
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        }
    }
    false
}

/// A URL attribute's value, or `#` when it names a scheme other than http,
/// https or mailto (`javascript:`, `data:`, ...). Browsers ignore tabs, new
/// lines and other control characters inside a scheme, so they are ignored here
/// too before the scheme is read.
#[allow(dead_code)]
fn __rt_html_url(value: &str) -> String {
    let plain: String = value
        .chars()
        .filter(|c| !c.is_control() && !c.is_whitespace())
        .collect::<String>()
        .to_ascii_lowercase();
    let end = plain
        .find(|c: char| c == '/' || c == '?' || c == '#')
        .unwrap_or(plain.len());
    let safe = match plain[..end].find(':') {
        None => true,
        Some(at) => {
            let scheme = &plain[..at];
            scheme == "http" || scheme == "https" || scheme == "mailto"
        }
    };
    if safe {
        value.to_string()
    } else {
        "#".to_string()
    }
}

/// `<name attrs>children</name>`; elements and attributes not in the lists are
/// left out, and void elements (`br`, `hr`, `img`, `input`) have no children.
#[allow(dead_code)]
pub fn __rt_html_element(name: &str, attrs: &[(String, String)], children: &[String]) -> String {
    if !__RT_HTML_ELEMENTS.contains(&name) {
        return String::new();
    }
    let mut out = String::new();
    out.push('<');
    out.push_str(name);
    for (key, value) in attrs.iter() {
        if !__rt_html_attribute_ok(key) {
            continue;
        }
        let value = if key == "href" || key == "src" || key == "action" {
            __rt_html_url(value)
        } else {
            value.clone()
        };
        out.push(' ');
        out.push_str(key);
        out.push_str("=\"");
        out.push_str(&__rt_html_escape(&value));
        out.push('"');
    }
    out.push('>');
    if name == "br" || name == "hr" || name == "img" || name == "input" {
        return out;
    }
    for child in children.iter() {
        out.push_str(child);
    }
    out.push_str("</");
    out.push_str(name);
    out.push('>');
    out
}

/// A whole document: doctype, UTF-8, a mobile viewport, the title and the body.
#[allow(dead_code)]
pub fn __rt_html_page(title: &str, body: &[String]) -> String {
    let mut out = String::from(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>",
    );
    out.push_str(&__rt_html_escape(title));
    out.push_str("</title></head><body>");
    for part in body.iter() {
        out.push_str(part);
    }
    out.push_str("</body></html>");
    out
}

/// `<link rel="stylesheet">` for a file of the app's `static/` folder. The
/// compiler only accepts a literal `/static/...css` path; the escape is a
/// second guard.
#[allow(dead_code)]
pub fn __rt_html_stylesheet(path: &str) -> String {
    format!("<link rel=\"stylesheet\" href=\"{}\">", __rt_html_escape(path))
}

/// `<script defer>` for a file of the app's `static/` folder (never inline code:
/// the page's policy runs only scripts this server sends as files).
#[allow(dead_code)]
pub fn __rt_html_script(path: &str) -> String {
    format!("<script src=\"{}\" defer></script>", __rt_html_escape(path))
}

/// A `Redirect` value: the target path on the first line, then what to do with
/// the session cookie (`+token` sets it, `-` clears it, nothing keeps it).
/// Only a path inside the app is a target (`/...`, not `//host` and no `\`):
/// anything else redirects to `/`, so a redirect cannot leave the site.
#[allow(dead_code)]
pub fn __rt_redirect(to: &str, cookie: Option<&str>) -> String {
    let local = to.starts_with('/')
        && !to.starts_with("//")
        && !to.contains('\\')
        && !to.chars().any(|c| c.is_control());
    let mut out = String::from(if local { to } else { "/" });
    out.push('\n');
    if let Some(cookie) = cookie {
        out.push_str(cookie);
    }
    out
}
