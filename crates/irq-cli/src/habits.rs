//! Machine fixes for habits of other languages: `&&`, `||`, `!x`, `x += 1`,
//! `elif`, `True`/`False`/`None`/`null`, `String`/`int`/`usize`, and
//! `for i in a..b:`, and `fn f() -> T:`. Each one is a single edit on one line, chosen only from the
//! diagnostic's message and that line, and offered only when the edit is
//! unambiguous (`irq fix` applies it, then checks again).

use irq_check::CheckFix;

/// The fix for a parse or type error on `line` with `message`, when it is one
/// of the habits above.
pub(crate) fn fix(source: &str, line: usize, message: &str) -> Option<CheckFix> {
    let text = source.lines().nth(line.checked_sub(1)?)?;
    let edit = |find: &str, replace: &str| {
        (text.matches(find).count() == 1).then(|| CheckFix {
            line,
            find: find.to_owned(),
            replace: replace.to_owned(),
        })
    };
    if message.starts_with("`&&` does not exist") {
        return edit(" && ", " and ").or_else(|| edit("&&", " and "));
    }
    if message.starts_with("`||` does not exist") {
        return edit(" || ", " or ").or_else(|| edit("||", " or "));
    }
    if message.starts_with("`!` does not exist") {
        // The first `!name` (not `!=`) that occurs once; `irq fix` repeats for the rest.
        return text
            .match_indices('!')
            .filter(|(i, _)| !text[*i..].starts_with("!="))
            .find_map(|(i, _)| {
                let operand: String = text[i + 1..]
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '.')
                    .collect();
                (!operand.is_empty())
                    .then(|| edit(&format!("!{operand}"), &format!("not {operand}")))
                    .flatten()
            });
    }
    if message.starts_with("`elif` does not exist") {
        return edit("elif ", "else if ");
    }
    if let Some(rest) = message.strip_prefix('`')
        && let Some((op, _)) = rest.split_once("=` does not exist")
    {
        // `name op= value` → `name = name op value`
        let trimmed = text.trim_start();
        let (name, value) = trimmed.split_once(&format!(" {op}= "))?;
        if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return None;
        }
        return edit(
            &format!("{name} {op}= {value}"),
            &format!("{name} = {name} {op} {value}"),
        );
    }
    let named = message
        .strip_prefix("unknown name ")
        .or_else(|| message.strip_prefix("reserved word "))
        .and_then(|rest| quoted(rest.trim()));
    if let Some(name) = named {
        let spelling = match name {
            "True" | "TRUE" => "true",
            "False" | "FALSE" => "false",
            "None" | "null" | "nil" | "NULL" | "Null" => "none",
            _ => return None,
        };
        return word_edit(text, line, name, spelling);
    }
    None
}

/// The fix for a type that does not exist (`String`, `int`), from a message
/// such as "unsupported local type `String`".
pub(crate) fn type_fix(source: &str, line: usize, message: &str) -> Option<CheckFix> {
    if !message.starts_with("unsupported ") || !message.contains(" type `") {
        return None;
    }
    let text = source.lines().nth(line.checked_sub(1)?)?;
    let found = quoted(message.split(" type ").nth(1)?)?;
    let spelling = match found {
        "String" | "string" | "&str" => "str",
        "int" | "Int" | "integer" | "isize" => "i64",
        "usize" | "uint" => "u64",
        "boolean" | "Bool" | "Boolean" => "bool",
        _ => return None,
    };
    word_edit(text, line, found, spelling)
}

/// `for i in a..b:` → `for i in range(a, b):`, from the parse error on that line.
pub(crate) fn range_fix(source: &str, line: usize) -> Option<CheckFix> {
    let text = source.lines().nth(line.checked_sub(1)?)?;
    let trimmed = text.trim();
    let rest = trimmed.strip_prefix("for ")?.strip_suffix(':')?;
    let (_, iterable) = rest.split_once(" in ")?;
    let (start, end) = iterable.split_once("..")?;
    let (start, end) = (start.trim(), end.trim());
    if start.is_empty() || end.is_empty() || end.contains("..") {
        return None;
    }
    let find = format!(" in {iterable}:");
    (text.matches(&find).count() == 1).then(|| CheckFix {
        line,
        find,
        replace: format!(" in range({start}, {end}):"),
    })
}

/// Replaces the one whole-word `word` on the line with `spelling`.
fn word_edit(text: &str, line: usize, word: &str, spelling: &str) -> Option<CheckFix> {
    let boundary = |c: Option<char>| !c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
    let hits: Vec<usize> = text
        .match_indices(word)
        .map(|(i, _)| i)
        .filter(|&i| {
            boundary(text[..i].chars().last()) && boundary(text[i + word.len()..].chars().next())
        })
        .collect();
    let [at] = hits.as_slice() else {
        return None;
    };
    // The smallest unique piece around it: the word with its neighbours.
    let before = text[..*at]
        .chars()
        .last()
        .map(String::from)
        .unwrap_or_default();
    let after = text[at + word.len()..]
        .chars()
        .next()
        .map(String::from)
        .unwrap_or_default();
    let find = format!("{before}{word}{after}");
    (text.matches(&find).count() == 1).then(|| CheckFix {
        line,
        find,
        replace: format!("{before}{spelling}{after}"),
    })
}

fn quoted(s: &str) -> Option<&str> {
    let rest = s.strip_prefix('`')?;
    let end = rest.find('`')?;
    Some(&rest[..end])
}

/// `fn f(x: i64) -> i64:` → `fn f(x: i64) -> i64`: a signature ends without a colon.
pub(crate) fn signature_fix(source: &str, line: usize) -> Option<CheckFix> {
    let text = source.lines().nth(line.checked_sub(1)?)?;
    let trimmed = text.trim();
    let head = trimmed.strip_prefix("pub ").unwrap_or(trimmed);
    if !head.starts_with("fn ") || !trimmed.ends_with(':') {
        return None;
    }
    let find = text.trim_end().to_owned();
    let replace = find[..find.len() - 1].trim_end().to_owned();
    Some(CheckFix {
        line,
        find,
        replace,
    })
}

/// Any habit fix for a diagnostic: the kinds above.
pub(crate) fn any(source: &str, line: usize, message: &str) -> Option<CheckFix> {
    fix(source, line, message)
        .or_else(|| signature_fix(source, line))
        .or_else(|| type_fix(source, line, message))
        .or_else(|| {
            (message == "expected a field name after `.`" || message.contains("`..`"))
                .then(|| range_fix(source, line))
                .flatten()
        })
}

#[cfg(test)]
mod tests {
    use super::any;

    fn fixed(line: &str, message: &str) -> Option<String> {
        let source = format!("mod t\n{line}\n");
        any(&source, 2, message).map(|f| line.replacen(&f.find, &f.replace, 1))
    }

    #[test]
    fn habits_of_other_languages_get_the_irq_spelling() {
        let cases = [
            (
                "    if a > 0 && b:",
                "`&&` does not exist; write `and`",
                "    if a > 0 and b:",
            ),
            (
                "    if a||b:",
                "`||` does not exist; write `or`",
                "    if a or b:",
            ),
            (
                "    if !done:",
                "`!` does not exist; write `not`",
                "    if not done:",
            ),
            (
                "    if !p.ok and a != b:",
                "`!` does not exist; write `not`",
                "    if not p.ok and a != b:",
            ),
            (
                "    total += x * 2",
                "`+=` does not exist; write `total = total + ...`",
                "    total = total + x * 2",
            ),
            (
                "    elif b:",
                "`elif` does not exist; write `else if`",
                "    else if b:",
            ),
            (
                "    if b == True:",
                "unknown name `True`",
                "    if b == true:",
            ),
            (
                "    let o: opt<i64> = None",
                "unknown name `None`",
                "    let o: opt<i64> = none",
            ),
            (
                "    let o: opt<i64> = null",
                "reserved word `null` cannot be used as a name",
                "    let o: opt<i64> = none",
            ),
            (
                "    let s: String = \"x\"",
                "unsupported local type `String`",
                "    let s: str = \"x\"",
            ),
            (
                "    let n: int = 1",
                "unsupported local type `int`",
                "    let n: i64 = 1",
            ),
            (
                "    for i in 0..len(xs):",
                "expected a field name after `.`",
                "    for i in range(0, len(xs)):",
            ),
            (
                "pub fn f(n: i64) -> i64:",
                "unexpected text after return type",
                "pub fn f(n: i64) -> i64",
            ),
        ];
        for (line, message, want) in cases {
            assert_eq!(fixed(line, message).as_deref(), Some(want), "{line}");
        }
        // One at a time: `irq fix` checks again and fixes the next.
        assert_eq!(
            fixed("    if !a and !b:", "`!` does not exist; write `not`").as_deref(),
            Some("    if not a and !b:")
        );
        assert_eq!(fixed("    x = None or None", "unknown name `None`"), None);
    }
}
