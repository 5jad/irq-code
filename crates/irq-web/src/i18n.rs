//! Translations: `[i18n] languages = ["ar", "en"]` in irq.toml and one
//! `locales/<code>.toml` per language, each a list of `Key = "text"`. The
//! framework turns them into a feature module `i18n` of plain IRQ:
//!
//! ```text
//! pub enum Lang          Ar, En (the first language is the default)
//! pub enum Text          one variant per key
//! pub fn t(lang: Lang, key: Text) -> str
//! pub fn dir(lang: Lang) -> str        "rtl" or "ltr"
//! pub fn code(lang: Lang) -> str       "ar"
//! pub fn pick(code: str) -> Lang       the default for an unknown code
//! pub fn languages() -> list<Lang>
//! ```
//!
//! So a key that does not exist is a type error where it is used, like any
//! other unknown name. Every key comes from the default language's file; a key
//! another language lacks falls back to the default's text, and `irq web
//! check` warns about it. A key only another language has is an error.

use crate::WebDiagnostic;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The generated feature's name.
pub(crate) const FEATURE: &str = "i18n";

/// Languages written right to left (by their ISO 639 code).
const RTL: &[&str] = &["ar", "ckb", "dv", "fa", "he", "ps", "sd", "ug", "ur", "yi"];

/// `ar` -> `Ar`: the variant of `Lang`.
pub(crate) fn variant(code: &str) -> String {
    let mut chars = code.chars();
    chars
        .next()
        .map(|c| c.to_ascii_uppercase().to_string() + chars.as_str())
        .unwrap_or_default()
}

/// A language code: two or three lowercase letters.
pub(crate) fn code_ok(code: &str) -> bool {
    (2..=3).contains(&code.len()) && code.chars().all(|c| c.is_ascii_lowercase())
}

/// A key: CamelCase, as an enum variant is written.
fn key_ok(key: &str) -> bool {
    key.starts_with(|c: char| c.is_ascii_uppercase())
        && key.chars().all(|c| c.is_ascii_alphanumeric())
}

/// One locale file: keys in the order written, with their texts and lines.
type Locale = Vec<(String, String, usize)>;

/// `"..."` with `\"`, `\\`, `\n` and `\t`.
fn unquote(value: &str) -> Option<String> {
    let inner = value.strip_prefix('"')?.strip_suffix('"')?;
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next()? {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                'n' => out.push('\n'),
                't' => out.push('\t'),
                _ => return None,
            },
            '"' => return None,
            c if (c as u32) < 0x20 => return None,
            c => out.push(c),
        }
    }
    Some(out)
}

fn parse_locale(file: &Path, text: &str, problems: &mut Vec<WebDiagnostic>) -> Locale {
    let mut out: Locale = Vec::new();
    for (index, raw) in text.lines().enumerate() {
        let line = raw.trim();
        let at = index + 1;
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let problem =
            |message: String| WebDiagnostic::web(Some(file.to_owned()), Some(at), message);
        let Some((key, value)) = line.split_once('=') else {
            problems.push(problem("expected `Key = \"text\"`".into()));
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        if !key_ok(key) {
            problems.push(problem(format!(
                "`{key}`: a key is CamelCase letters and digits (`WelcomeTitle`), as `i18n.t(lang, WelcomeTitle)` names it"
            )));
            continue;
        }
        let Some(text) = unquote(value) else {
            problems.push(problem(format!(
                "`{key}`: the text is one quoted line (`\\\"`, `\\\\`, `\\n` and `\\t` inside)"
            )));
            continue;
        };
        if out.iter().any(|(k, _, _)| k == key) {
            problems.push(problem(format!("`{key}` is already given above")));
            continue;
        }
        out.push((key.to_owned(), text, at));
    }
    out
}

/// An IRQ string literal.
fn literal(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// What the locales give: the generated module's source, where its items came
/// from, and warnings (keys a language lacks).
pub(crate) struct Generated {
    pub(crate) source: String,
    pub(crate) file: PathBuf,
    pub(crate) warnings: Vec<WebDiagnostic>,
}

/// Reads `locales/<code>.toml` for each language and writes the `i18n` module.
pub(crate) fn generate(
    root: &Path,
    languages: &[String],
    read: &dyn Fn(&Path) -> Result<String, WebDiagnostic>,
) -> Result<Generated, Vec<WebDiagnostic>> {
    let mut problems = Vec::new();
    let mut warnings = Vec::new();
    let dir = Path::new("locales");
    // Files for languages irq.toml does not list.
    if let Ok(entries) = std::fs::read_dir(root.join(dir)) {
        for entry in entries.filter_map(Result::ok) {
            let name = entry.file_name().to_string_lossy().into_owned();
            let listed = name
                .strip_suffix(".toml")
                .is_some_and(|code| languages.iter().any(|l| l == code));
            if !listed {
                problems.push(WebDiagnostic::web(
                    Some(dir.join(&name)),
                    None,
                    "locales/ holds one `<code>.toml` per language of `[i18n] languages` in irq.toml".into(),
                ));
            }
        }
    }
    let mut locales: Vec<(String, PathBuf, Locale)> = Vec::new();
    for code in languages {
        let file = dir.join(format!("{code}.toml"));
        match read(&file) {
            Ok(text) => {
                let locale = parse_locale(&file, &text, &mut problems);
                locales.push((code.clone(), file, locale));
            }
            Err(e) => problems.push(e),
        }
    }
    if !problems.is_empty() {
        return Err(problems);
    }
    let (default_code, default_file, default) = &locales[0];
    if default.is_empty() {
        problems.push(WebDiagnostic::web(
            Some(default_file.clone()),
            None,
            format!("`{default_code}` is the default language: its file gives every key"),
        ));
    }
    let variants: Vec<String> = languages.iter().map(|c| variant(c)).collect();
    for (key, _, line) in default {
        if variants.contains(key) || key == "Lang" || key == "Text" {
            problems.push(WebDiagnostic::web(
                Some(default_file.clone()),
                Some(*line),
                format!("`{key}` is a language or a type of `i18n`; choose another key"),
            ));
        }
    }
    // texts[key][language]
    let mut texts: BTreeMap<&str, Vec<Option<&str>>> = BTreeMap::new();
    for (key, text, _) in default {
        let mut row = vec![None; languages.len()];
        row[0] = Some(text.as_str());
        texts.insert(key.as_str(), row);
    }
    for (i, (code, file, locale)) in locales.iter().enumerate().skip(1) {
        for (key, text, line) in locale {
            match texts.get_mut(key.as_str()) {
                Some(row) => row[i] = Some(text.as_str()),
                None => problems.push(WebDiagnostic::web(
                    Some(file.clone()),
                    Some(*line),
                    format!(
                        "`{key}` is not in {}: the default language gives every key",
                        default_file.display()
                    ),
                )),
            }
        }
        let missing: Vec<&str> = default
            .iter()
            .map(|(k, _, _)| k.as_str())
            .filter(|k| !locale.iter().any(|(x, _, _)| x == k))
            .collect();
        if !missing.is_empty() {
            warnings.push(WebDiagnostic {
                code: "W0601",
                kind: "missing_translation",
                file: Some(file.clone().into_boxed_path()),
                line: None,
                span: None,
                message: format!(
                    "`{code}` has no text for {}; the `{default_code}` text is shown",
                    missing
                        .iter()
                        .map(|k| format!("`{k}`"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            });
        }
    }
    if !problems.is_empty() {
        return Err(problems);
    }
    let mut s = String::from("# Generated from locales/*.toml by irq-web.\n\n");
    s.push_str("pub enum Lang\n");
    for v in &variants {
        s.push_str(&format!("  {v}\n"));
    }
    s.push_str("\npub enum Text\n");
    for (key, _, _) in default {
        s.push_str(&format!("  {key}\n"));
    }
    s.push_str("\n# The text of `key` in `lang`.\npub fn t(lang: Lang, key: Text) -> str\n  body:\n    match key:\n");
    for (key, _, _) in default {
        s.push_str(&format!("      {key}:\n        match lang:\n"));
        let row = &texts[key.as_str()];
        for (i, v) in variants.iter().enumerate() {
            let text = row[i].or(row[0]).unwrap_or_default();
            s.push_str(&format!(
                "          {v}:\n            return {}\n",
                literal(text)
            ));
        }
    }
    s.push_str("\n# `rtl` or `ltr`, for `dir=\"...\"`.\npub fn dir(lang: Lang) -> str\n  body:\n    match lang:\n");
    for (code, v) in languages.iter().zip(&variants) {
        let dir = if RTL.contains(&code.as_str()) {
            "rtl"
        } else {
            "ltr"
        };
        s.push_str(&format!("      {v}:\n        return \"{dir}\"\n"));
    }
    s.push_str("\n# The language's code, for `lang=\"...\"`.\npub fn code(lang: Lang) -> str\n  body:\n    match lang:\n");
    for (code, v) in languages.iter().zip(&variants) {
        s.push_str(&format!("      {v}:\n        return \"{code}\"\n"));
    }
    s.push_str("\n# The language of a code; the default for any other.\npub fn pick(code: str) -> Lang\n  body:\n");
    for (code, v) in languages.iter().zip(&variants).skip(1) {
        s.push_str(&format!("    if code == \"{code}\":\n      return {v}\n"));
    }
    s.push_str(&format!("    return {}\n", variants[0]));
    s.push_str(
        "\n# Every language, the default first.\npub fn languages() -> list<Lang>\n  body:\n",
    );
    s.push_str(&format!("    return [{}]\n", variants.join(", ")));
    Ok(Generated {
        source: s,
        file: default_file.clone(),
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_are_unquoted_strictly() {
        assert_eq!(
            unquote(r#""a \"b\" \\ c""#).as_deref(),
            Some(r#"a "b" \ c"#)
        );
        assert_eq!(unquote(r#""tab\there""#).as_deref(), Some("tab\there"));
        assert_eq!(unquote(r#""a"b""#), None);
        assert_eq!(unquote(r#""\q""#), None);
        assert_eq!(unquote("no quotes"), None);
    }

    #[test]
    fn codes_and_variants() {
        assert!(code_ok("ar") && code_ok("ckb") && !code_ok("EN") && !code_ok("en-us"));
        assert_eq!(variant("ckb"), "Ckb");
    }
}
