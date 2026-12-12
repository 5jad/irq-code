//! `fn name<T, U>(...)`: type parameter lists in function headers.

fn header(line: &str) -> Result<irq_ast::Module, String> {
    irq_parser::parse(&format!("mod p\n\n{line}\n  body:\n    return a\n")).map_err(|e| e.message)
}

#[test]
fn parses_type_parameters_in_order() {
    let module = header("pub fn pick<T, Key>(a: T, k: Key) -> T").unwrap();
    let f = &module.functions[0];
    assert_eq!(f.type_params, ["T", "Key"]);
    assert_eq!(f.parameters[0].ty, "T");
    assert_eq!(f.return_type, "T");
    let plain = header("fn same(a: i64) -> i64").unwrap();
    assert!(plain.functions[0].type_params.is_empty());
}

#[test]
fn rejects_malformed_type_parameter_lists() {
    for (line, needle) in [
        ("fn f< T>(a: T) -> T", "fn name<T, U: Ordered>(...)"),
        ("fn f<T,U>(a: T, b: U) -> T", "fn name<T, U: Ordered>(...)"),
        (
            "fn f<T,  U>(a: T, b: U) -> T",
            "fn name<T, U: Ordered>(...)",
        ),
        ("fn f<>(a: i64) -> i64", "fn name<T, U: Ordered>(...)"),
        ("fn f<T>>(a: T) -> T", "expected `(`"),
        ("fn f<T> (a: T) -> T", "expected `(`"),
        ("fn f <T>(a: T) -> T", "expected `(`"),
        ("fn f<t>(a: t) -> t", "must start with an uppercase letter"),
        ("fn f<T, T>(a: T) -> T", "duplicate type parameter `T`"),
        (
            "fn f<list<T>>(a: T) -> T",
            "must start with an uppercase letter",
        ),
    ] {
        let message = header(line).expect_err(line);
        assert!(message.contains(needle), "{line}: {message}");
    }
}
