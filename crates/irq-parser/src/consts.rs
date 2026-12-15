//! Constants: `const MAX: i64 = 100` at the top level of a module.
//!
//! A constant becomes a function `__const_MAX() -> i64` that returns its value,
//! and every use of `MAX` (or `geo.MAX` from a module this one `use`s) becomes a
//! call to it. The checker, both backends and module interfaces then treat
//! constants exactly like functions, with no new machinery.

use irq_ast::{Expression, Function, Module, Statement, Stmt, UnaryOp};

/// The function that holds constant `name`.
pub(crate) fn function_name(name: &str) -> String {
    format!("__const_{name}")
}

/// `MAX`, `RATE_2`: an uppercase letter, then uppercase letters, digits or `_`.
pub(crate) fn valid_name(name: &str) -> bool {
    let mut c = name.chars();
    matches!(c.next(), Some(x) if x.is_ascii_uppercase())
        && c.all(|x| x.is_ascii_uppercase() || x.is_ascii_digit() || x == '_')
}

/// Whether `value` is a literal (a number, possibly negative, text, `true`,
/// `false`, or a list of literals).
pub(crate) fn literal(value: &Expression) -> bool {
    match value {
        Expression::Integer(_)
        | Expression::Decimal(_)
        | Expression::Float(_)
        | Expression::Boolean(_)
        | Expression::String(_) => true,
        Expression::Unary {
            op: UnaryOp::Negate,
            value,
        } => matches!(
            **value,
            Expression::Integer(_) | Expression::Decimal(_) | Expression::Float(_)
        ),
        Expression::List(items) => items.iter().all(literal),
        _ => false,
    }
}

/// The function a constant declaration stands for.
pub(crate) fn function(
    public: bool,
    name: &str,
    ty: &str,
    value: Expression,
    line: usize,
    span: (usize, usize),
) -> Function {
    Function {
        name: function_name(name),
        public,
        signature: format!("{}const {name}: {ty}", if public { "pub " } else { "" }),
        line,
        type_params: Vec::new(),
        bounds: Vec::new(),
        parameters: Vec::new(),
        return_type: ty.to_owned(),
        errors: Vec::new(),
        requires: Expression::Boolean(true),
        ensures: Expression::Boolean(true),
        reads: Vec::new(),
        writes: Vec::new(),
        auth: None,
        cache: None,
        body: vec![Stmt {
            line,
            span,
            expressions: Vec::new(),
            kind: Statement::Return(value),
        }],
    }
}

/// Replaces uses of the constants `names` (and `m.NAME` for a used module `m`)
/// with calls. Returns `(line, message)` for a variable or parameter named like
/// one of the constants, which would otherwise hide it.
pub(crate) fn resolve(module: &mut Module, names: &[String]) -> Vec<(usize, String)> {
    let uses: Vec<String> = module.uses.iter().map(|u| u.module.clone()).collect();
    let r = Resolver { names, uses: &uses };
    let mut problems = Vec::new();
    for f in &mut module.functions {
        if f.name.starts_with("__const_") {
            continue;
        }
        for p in &f.parameters {
            if names.contains(&p.name) {
                problems.push((f.line, r.shadow(&p.name)));
            }
        }
        r.expression(&mut f.requires);
        r.expression(&mut f.ensures);
        r.block(&mut f.body, &mut problems);
    }
    for t in &mut module.tests {
        r.block(&mut t.body, &mut problems);
    }
    for n in &mut module.newtypes {
        if let Some(check) = &mut n.check {
            r.expression(check);
        }
    }
    problems
}

struct Resolver<'a> {
    names: &'a [String],
    uses: &'a [String],
}

impl Resolver<'_> {
    fn shadow(&self, name: &str) -> String {
        format!("`{name}` is a constant of this module; give the variable another name")
    }

    fn bind(&self, name: &str, line: usize, problems: &mut Vec<(usize, String)>) {
        if self.names.iter().any(|n| n == name) {
            problems.push((line, self.shadow(name)));
        }
    }

    /// `module.NAME`, a constant of a used module: it becomes one call node.
    fn qualified(&self, e: &Expression) -> bool {
        matches!(e, Expression::Field { value, field }
            if valid_name(field)
                && matches!(&**value, Expression::Name(m) if self.uses.contains(m)))
    }

    fn block(&self, body: &mut [Stmt], problems: &mut Vec<(usize, String)>) {
        for stmt in body {
            let line = stmt.line;
            // A rewritten `module.NAME` loses its `module` node: drop that node's span so
            // the spans still line up with `post_order`.
            if let Some(e) = stmt.kind.expression() {
                let mut nodes = Vec::new();
                irq_ast::post_order(e, &mut nodes);
                for node in &nodes {
                    if let Expression::Lambda { param, .. } = node {
                        self.bind(param, line, problems);
                    }
                }
                if nodes.len() == stmt.expressions.len() {
                    for index in (1..nodes.len()).rev() {
                        if self.qualified(nodes[index]) {
                            stmt.expressions.remove(index - 1);
                        }
                    }
                }
            }
            match &mut stmt.kind {
                Statement::Let { name, value, .. } => {
                    self.bind(name, line, problems);
                    self.expression(value);
                }
                Statement::Declare { name, .. } => self.bind(name, line, problems),
                Statement::Assign { value, .. }
                | Statement::Return(value)
                | Statement::SetField { value, .. }
                | Statement::Expr(value) => self.expression(value),
                Statement::If {
                    condition,
                    then_body,
                    else_body,
                } => {
                    self.expression(condition);
                    self.block(then_body, problems);
                    self.block(else_body, problems);
                }
                Statement::While { condition, body } => {
                    self.expression(condition);
                    self.block(body, problems);
                }
                Statement::For {
                    binding,
                    iterable,
                    body,
                } => {
                    self.bind(binding, line, problems);
                    self.expression(iterable);
                    self.block(body, problems);
                }
                Statement::Break | Statement::Continue => {}
                Statement::Match {
                    scrutinee,
                    ok_binding,
                    ok_body,
                    err_binding,
                    err_body,
                } => {
                    self.bind(ok_binding, line, problems);
                    self.bind(err_binding, line, problems);
                    self.expression(scrutinee);
                    self.block(ok_body, problems);
                    self.block(err_body, problems);
                }
                Statement::MatchEnum { scrutinee, arms } => {
                    self.expression(scrutinee);
                    for arm in arms {
                        if let Some(b) = &arm.binding {
                            self.bind(b, arm.line, problems);
                        }
                        self.block(&mut arm.body, problems);
                    }
                }
            }
        }
    }

    fn expression(&self, e: &mut Expression) {
        let call = |callee: String| Expression::Call {
            callee,
            arguments: Vec::new(),
        };
        if self.qualified(e)
            && let Expression::Field { value, field } = &*e
            && let Expression::Name(m) = &**value
        {
            *e = call(format!("{m}.{}", function_name(field)));
            return;
        }
        match e {
            Expression::Name(n) if self.names.contains(n) => *e = call(function_name(n)),
            Expression::Unit
            | Expression::Integer(_)
            | Expression::Decimal(_)
            | Expression::Float(_)
            | Expression::Boolean(_)
            | Expression::String(_)
            | Expression::Name(_)
            | Expression::Err(_, None)
            | Expression::None => {}
            Expression::Call { arguments, .. } => {
                arguments.iter_mut().for_each(|a| self.expression(a));
            }
            Expression::Unary { value, .. }
            | Expression::Ok(value)
            | Expression::Try(value)
            | Expression::Some(value)
            | Expression::Err(_, Some(value))
            | Expression::Field { value, .. } => self.expression(value),
            // A closure's parameter is a local: it may not take a constant's name.
            Expression::Lambda { param, body } => {
                if !self.names.contains(param) {
                    self.expression(body);
                }
            }
            Expression::Binary { left, right, .. } => {
                self.expression(left);
                self.expression(right);
            }
            Expression::List(items) => items.iter_mut().for_each(|i| self.expression(i)),
            Expression::Map(entries) => {
                for (k, v) in entries {
                    self.expression(k);
                    self.expression(v);
                }
            }
            Expression::Construct { fields, .. } => {
                fields.iter_mut().for_each(|(_, v)| self.expression(v));
            }
        }
    }
}
