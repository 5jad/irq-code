//! `query_page(db, sql, [values], number, size)` fills a page struct.

use irq_check::check;
use irq_parser::parse;

fn messages(source: &str) -> Vec<String> {
    let source = format!("mod m\n\n{source}");
    match parse(&source) {
        Err(e) => vec![e.message],
        Ok(module) => check(&module)
            .err()
            .unwrap_or_default()
            .into_iter()
            .map(|e| e.message)
            .collect(),
    }
}

const TYPES: &str = "pub struct Item\n  id: i64\n  name: str\n\npub struct Page<T>\n  items: list<T>\n  number: u64\n  more: bool\n\n";

fn page_fn(ty: &str, call: &str) -> String {
    format!(
        "{TYPES}pub struct Wrong<T>\n  items: list<T>\n  number: u64\n\nfn f(db: Db, n: u64) -> {ty} | err(DbError)\n  reads: db\n  body:\n    let p: {ty} = try {call}\n    return ok(p)\n"
    )
}

#[test]
fn a_page_of_rows_is_filled() {
    let found = messages(&page_fn(
        "Page<Item>",
        "query_page(db, \"SELECT id, name FROM items ORDER BY id\", [], n, 20)",
    ));
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn the_page_struct_has_exactly_items_number_and_more() {
    let found = messages(&page_fn(
        "Wrong<Item>",
        "query_page(db, \"SELECT id, name FROM items ORDER BY id\", [], n, 20)",
    ));
    assert!(
        found
            .iter()
            .any(|m| m.contains("`items: list<Row>`, `number: u64` and `more: bool`")),
        "{found:?}"
    );
}

#[test]
fn number_and_size_are_u64() {
    let found = messages(&page_fn(
        "Page<Item>",
        "query_page(db, \"SELECT id, name FROM items ORDER BY id\", [], n, \"20\")",
    ));
    assert!(
        found.iter().any(|m| m.contains("page size, a `u64`")),
        "{found:?}"
    );
    let found = messages(&page_fn(
        "Page<Item>",
        "query_page(db, \"SELECT id, name FROM items ORDER BY id\", [])",
    ));
    assert!(
        found.iter().any(|m| m.contains("expects 5 argument(s)")),
        "{found:?}"
    );
}
