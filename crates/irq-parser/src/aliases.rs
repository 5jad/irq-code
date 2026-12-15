//! `use geometry as geo`: the module is then written `geo.area(...)`,
//! `geo.Point`, `geo.Circle(...)` and `geo.PI` in this file. After parsing, every
//! `geo.` becomes `geometry.`, so the checker, the backends and the web layer
//! see only real module names and need nothing of their own for aliases.
//!
//! In a file with `use geometry as geo`:
//! - `geometry.area` is an error: the file uses one name for each module;
//! - no local, parameter, loop variable or arm binding may be named `geo`, since
//!   `geo.x` would then mean two things.

use irq_ast::{Expression, Module, Statement, Stmt};

/// `(alias, module)` pairs of one file.
pub(crate) struct Aliases<'a> {
    pairs: &'a [(String, String)],
    problems: Vec<(usize, String)>,
}

/// Rewrites `alias.` to `module.` everywhere in `module`; returns the problems,
/// each with its line.
pub(crate) fn resolve(module: &mut Module, pairs: &[(String, String)]) -> Vec<(usize, String)> {
    if pairs.is_empty() {
        return Vec::new();
    }
    let mut aliases = Aliases {
        pairs,
        problems: Vec::new(),
    };
    for s in &mut module.structs {
        for field in &mut s.fields {
            aliases.ty(&mut field.ty, s.line);
        }
    }
    for e in &mut module.enums {
        for v in &mut e.variants {
            for field in v.fields.iter_mut().flatten() {
                aliases.ty(&mut field.ty, v.line);
            }
        }
    }
    for f in &mut module.functions {
        let line = f.line;
        for p in &mut f.parameters {
            aliases.binding(&p.name, line);
            aliases.ty(&mut p.ty, line);
        }
        aliases.ty(&mut f.return_type, line);
        aliases.expression(&mut f.requires, line);
        aliases.expression(&mut f.ensures, line);
        aliases.block(&mut f.body);
    }
    for t in &mut module.tests {
        aliases.block(&mut t.body);
    }
    for n in &mut module.newtypes {
        if let Some(check) = &mut n.check {
            aliases.expression(check, n.line);
        }
    }
    aliases.problems
}

impl Aliases<'_> {
    /// The module of `name` when it is an alias.
    fn module_of(&self, name: &str) -> Option<&str> {
        self.pairs
            .iter()
            .find(|(alias, _)| alias == name)
            .map(|(_, module)| module.as_str())
    }

    /// The alias of `module` when it has one.
    fn alias_of(&self, module: &str) -> Option<&str> {
        self.pairs
            .iter()
            .find(|(_, m)| m == module)
            .map(|(alias, _)| alias.as_str())
    }

    /// `alias.rest` → `module.rest`; `module.rest` of an aliased module is a problem.
    fn qualified(&mut self, name: &mut String, line: usize) {
        let Some((head, rest)) = name.split_once('.') else {
            return;
        };
        if let Some(module) = self.module_of(head) {
            *name = format!("{module}.{rest}");
        } else if let Some(alias) = self.alias_of(head) {
            let message =
                format!("`{head}` is imported as `{alias}` in this file; write `{alias}.{rest}`");
            self.problems.push((line, message));
        }
    }

    /// Every qualified name inside a type: `list<geo.Point>`, `map<str, geo.Shape>`.
    fn ty(&mut self, ty: &mut String, line: usize) {
        if !ty.contains('.') {
            return;
        }
        let mut out = String::new();
        let mut word = String::new();
        let flush = |word: &mut String, out: &mut String, this: &mut Self| {
            if !word.is_empty() {
                this.qualified(word, line);
                out.push_str(word);
                word.clear();
            }
        };
        for c in ty.chars() {
            if c.is_ascii_alphanumeric() || c == '_' || c == '.' {
                word.push(c);
            } else {
                flush(&mut word, &mut out, self);
                out.push(c);
            }
        }
        flush(&mut word, &mut out, self);
        *ty = out;
    }

    fn binding(&mut self, name: &str, line: usize) {
        if let Some(module) = self.module_of(name) {
            let message = format!(
                "`{name}` names the module `{module}` in this file (`use {module} as {name}`); choose another name"
            );
            self.problems.push((line, message));
        }
    }

    fn block(&mut self, body: &mut [Stmt]) {
        for stmt in body {
            let line = stmt.line;
            match &mut stmt.kind {
                Statement::Let {
                    name, ty, value, ..
                } => {
                    self.binding(name, line);
                    self.ty(ty, line);
                    self.expression(value, line);
                }
                Statement::Declare { name, ty, .. } => {
                    self.binding(name, line);
                    self.ty(ty, line);
                }
                Statement::Assign { value, .. }
                | Statement::SetField { value, .. }
                | Statement::Return(value)
                | Statement::Expr(value) => self.expression(value, line),
                Statement::If {
                    condition,
                    then_body,
                    else_body,
                } => {
                    self.expression(condition, line);
                    self.block(then_body);
                    self.block(else_body);
                }
                Statement::While { condition, body } => {
                    self.expression(condition, line);
                    self.block(body);
                }
                Statement::For {
                    binding,
                    iterable,
                    body,
                } => {
                    self.binding(binding, line);
                    self.expression(iterable, line);
                    self.block(body);
                }
                Statement::Match {
                    scrutinee,
                    ok_binding,
                    ok_body,
                    err_binding,
                    err_body,
                } => {
                    self.binding(ok_binding, line);
                    self.binding(err_binding, line);
                    self.expression(scrutinee, line);
                    self.block(ok_body);
                    self.block(err_body);
                }
                Statement::MatchEnum { scrutinee, arms } => {
                    self.expression(scrutinee, line);
                    for arm in arms {
                        self.qualified(&mut arm.variant, arm.line);
                        if let Some(b) = &arm.binding {
                            self.binding(b, arm.line);
                        }
                        self.block(&mut arm.body);
                    }
                }
                Statement::Break | Statement::Continue => {}
            }
        }
    }

    fn expression(&mut self, e: &mut Expression, line: usize) {
        match e {
            Expression::Call { callee, arguments } => {
                self.qualified(callee, line);
                for a in arguments {
                    self.expression(a, line);
                }
            }
            Expression::Construct { name, fields } => {
                self.qualified(name, line);
                for (_, v) in fields {
                    self.expression(v, line);
                }
            }
            // `geo.PI`, `geo.Square`: a field of the module's name.
            Expression::Field { value, field } => match &mut **value {
                Expression::Name(base) => {
                    if let Some(module) = self.module_of(base) {
                        *base = module.to_owned();
                    } else if let Some(alias) = self.alias_of(base) {
                        let message = format!(
                            "`{base}` is imported as `{alias}` in this file; write `{alias}.{field}`"
                        );
                        self.problems.push((line, message));
                    }
                }
                other => self.expression(other, line),
            },
            Expression::Unary { value, .. }
            | Expression::Ok(value)
            | Expression::Try(value)
            | Expression::Some(value) => self.expression(value, line),
            Expression::Lambda { param, body } => {
                self.binding(param, line);
                self.expression(body, line);
            }
            Expression::Err(_, Some(value)) => self.expression(value, line),
            Expression::Binary { left, right, .. } => {
                self.expression(left, line);
                self.expression(right, line);
            }
            Expression::List(items) => {
                for i in items {
                    self.expression(i, line);
                }
            }
            Expression::Map(entries) => {
                for (k, v) in entries {
                    self.expression(k, line);
                    self.expression(v, line);
                }
            }
            Expression::Unit
            | Expression::Integer(_)
            | Expression::Decimal(_)
            | Expression::Float(_)
            | Expression::Boolean(_)
            | Expression::String(_)
            | Expression::Name(_)
            | Expression::Err(_, None)
            | Expression::None => {}
        }
    }
}
