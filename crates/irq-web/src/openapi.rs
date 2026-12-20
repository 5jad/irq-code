//! `irq web openapi`: an OpenAPI 3.1 description of the app, from its types.
//!
//! Nothing is written twice: paths come from the route files, schemas from the
//! IRQ structs and enums (as IRQ encodes them in JSON), error responses from
//! each feature's `status`, and security from `auth:`. Struct and enum schemas
//! are named with their feature (`tasks.Task`).

use crate::map::{list, s, statuses};
use crate::{Input, Route, WebApp};
use irq_hir::{Module, Type};
use std::collections::{BTreeMap, BTreeSet};

/// The feature module that declares `name` as seen from `module`, and its local name.
fn owner<'m>(
    modules: &'m [Module],
    module: &'m Module,
    name: &str,
) -> Option<(&'m Module, String)> {
    match name.split_once('.') {
        Some((m, local)) => modules
            .iter()
            .find(|x| x.name == m)
            .map(|x| (x, local.to_owned())),
        None => Some((module, name.to_owned())),
    }
}

struct Schemas<'m> {
    modules: &'m [Module],
    /// Component name -> schema JSON, filled as types are reached.
    done: BTreeMap<String, String>,
    pending: BTreeSet<String>,
}

impl<'m> Schemas<'m> {
    /// The schema of `ty` as seen from `module`.
    fn of(&mut self, module: &'m Module, ty: &Type) -> String {
        match ty {
            Type::Unit => "{\"type\":\"null\"}".into(),
            Type::I32 => "{\"type\":\"integer\",\"format\":\"int32\"}".into(),
            Type::I64 => "{\"type\":\"integer\",\"format\":\"int64\"}".into(),
            Type::U32 => "{\"type\":\"integer\",\"minimum\":0,\"maximum\":4294967295}".into(),
            Type::U64 => "{\"type\":\"integer\",\"minimum\":0}".into(),
            Type::Bool => "{\"type\":\"boolean\"}".into(),
            Type::Str => "{\"type\":\"string\"}".into(),
            Type::Dec => "{\"type\":\"number\"}".into(),
            Type::F64 => "{\"type\":\"number\",\"format\":\"double\"}".into(),
            Type::Upload => "{\"type\":\"string\",\"format\":\"binary\"}".into(),
            Type::List(inner) => format!(
                "{{\"type\":\"array\",\"items\":{}}}",
                self.of(module, inner)
            ),
            Type::Opt(inner) => format!(
                "{{\"anyOf\":[{},{{\"type\":\"null\"}}]}}",
                self.of(module, inner)
            ),
            Type::Map(_, value) => format!(
                "{{\"type\":\"object\",\"additionalProperties\":{}}}",
                self.of(module, value)
            ),
            Type::Newtype(_, base) => self.of(module, base),
            Type::Struct(name, args) | Type::Enum(name, args) if !args.is_empty() => {
                match self.generic_component(module, name, args) {
                    Some(component) => {
                        format!("{{\"$ref\":\"#/components/schemas/{component}\"}}")
                    }
                    None => "{}".into(),
                }
            }
            Type::Struct(name, _) | Type::Enum(name, _) => match self.component(module, name) {
                Some(component) => format!("{{\"$ref\":\"#/components/schemas/{component}\"}}"),
                None => "{}".into(),
            },
            _ => "{}".into(),
        }
    }

    /// Registers `Page<Order>` as the component `shop.Page_Order`, its fields with
    /// the type arguments in place; returns its name.
    fn generic_component(
        &mut self,
        module: &'m Module,
        name: &str,
        args: &[Type],
    ) -> Option<String> {
        let (owner, local) = owner(self.modules, module, name)?;
        // The arguments are written in `module`; name them from there.
        let args: Vec<Type> = args
            .iter()
            .map(|a| qualified(a, &module.name, owner.name != module.name))
            .collect();
        let suffix: Vec<String> = args.iter().map(|a| spelled(a, &owner.name)).collect();
        let component = format!("{}.{}_{}", owner.name, local, suffix.join("_"));
        if self.done.contains_key(&component) || !self.pending.insert(component.clone()) {
            return Some(component);
        }
        let substituted = |params: &[String], fields: &[(String, Type)]| -> Vec<(String, Type)> {
            let bindings: Vec<(String, Type)> =
                params.iter().cloned().zip(args.iter().cloned()).collect();
            fields
                .iter()
                .map(|(f, t)| (f.clone(), t.substitute(&bindings)))
                .collect()
        };
        let schema = if let Some(def) = owner.structs.iter().find(|s| s.name == local) {
            let fields = substituted(&def.type_params, &def.fields);
            self.object(owner, &fields)
        } else {
            let def = owner.enums.iter().find(|e| e.name == local)?;
            let variants: Vec<(String, Option<irq_hir::Fields>)> = def
                .variants
                .iter()
                .map(|(v, fields)| {
                    (
                        v.clone(),
                        fields.as_ref().map(|f| substituted(&def.type_params, f)),
                    )
                })
                .collect();
            self.variants(owner, &variants)
        };
        self.pending.remove(&component);
        self.done.insert(component.clone(), schema);
        Some(component)
    }

    /// Registers the struct or enum `name` as a component; returns its name.
    fn component(&mut self, module: &'m Module, name: &str) -> Option<String> {
        let (owner, local) = owner(self.modules, module, name)?;
        let component = format!("{}.{}", owner.name, local);
        if self.done.contains_key(&component) || !self.pending.insert(component.clone()) {
            return Some(component);
        }
        let schema = if let Some(def) = owner.structs.iter().find(|s| s.name == local) {
            self.object(owner, &def.fields)
        } else if let Some(def) = owner.enums.iter().find(|e| e.name == local) {
            self.variants(owner, &def.variants)
        } else {
            return None;
        };
        self.pending.remove(&component);
        self.done.insert(component.clone(), schema);
        Some(component)
    }

    /// An enum as IRQ encodes it: `"V"` for a variant without fields, `{"V": {...}}`
    /// for one with fields.
    fn variants(
        &mut self,
        owner: &'m Module,
        variants: &[(String, Option<irq_hir::Fields>)],
    ) -> String {
        let units: Vec<String> = variants
            .iter()
            .filter(|(_, f)| f.is_none())
            .map(|(v, _)| s(v))
            .collect();
        let mut options = Vec::new();
        if !units.is_empty() {
            options.push(format!("{{\"type\":\"string\",\"enum\":{}}}", list(units)));
        }
        for (variant, fields) in variants {
            if let Some(fields) = fields {
                options.push(format!(
                    "{{\"type\":\"object\",\"properties\":{{{}:{}}},\"required\":[{}],\"additionalProperties\":false}}",
                    s(variant),
                    self.object(owner, fields),
                    s(variant)
                ));
            }
        }
        if options.len() == 1 {
            options.remove(0)
        } else {
            format!("{{\"oneOf\":{}}}", list(options))
        }
    }

    /// A struct as IRQ encodes it: every field, `opt` ones optional, no others.
    fn object(&mut self, module: &'m Module, fields: &[(String, Type)]) -> String {
        let properties: Vec<String> = fields
            .iter()
            .map(|(name, ty)| format!("{}:{}", s(name), self.of(module, ty)))
            .collect();
        let required: Vec<String> = fields
            .iter()
            .filter(|(_, ty)| !matches!(ty, Type::Opt(_)))
            .map(|(name, _)| s(name))
            .collect();
        format!(
            "{{\"type\":\"object\",\"properties\":{{{}}},\"required\":{},\"additionalProperties\":false}}",
            properties.join(","),
            list(required)
        )
    }
}

/// `ty` with the local struct and enum names of `module` written `module.Name`
/// (when `qualify`), so it means the same from another module.
fn qualified(ty: &Type, module: &str, qualify: bool) -> Type {
    let name = |n: &String| {
        if !qualify || n.contains('.') {
            n.clone()
        } else {
            format!("{module}.{n}")
        }
    };
    match ty {
        Type::Struct(n, args) => Type::Struct(
            name(n),
            args.iter().map(|a| qualified(a, module, qualify)).collect(),
        ),
        Type::Enum(n, args) => Type::Enum(
            name(n),
            args.iter().map(|a| qualified(a, module, qualify)).collect(),
        ),
        Type::List(inner) => Type::List(Box::new(qualified(inner, module, qualify))),
        Type::Opt(inner) => Type::Opt(Box::new(qualified(inner, module, qualify))),
        Type::Map(k, v) => Type::Map(
            Box::new(qualified(k, module, qualify)),
            Box::new(qualified(v, module, qualify)),
        ),
        other => other.clone(),
    }
}

/// A type argument in a component name: `Order`, `list_Order`, `shop.Order`
/// (without its module when it is `owner`'s).
fn spelled(ty: &Type, owner: &str) -> String {
    let local = |n: &str| {
        n.strip_prefix(owner)
            .and_then(|rest| rest.strip_prefix('.'))
            .unwrap_or(n)
            .to_owned()
    };
    match ty {
        Type::Struct(n, args) => {
            let mut out = local(n);
            for a in args {
                out.push('_');
                out.push_str(&spelled(a, owner));
            }
            out
        }
        Type::Enum(n, args) => {
            let mut out = local(n);
            for a in args {
                out.push('_');
                out.push_str(&spelled(a, owner));
            }
            out
        }
        Type::List(inner) => format!("list_{}", spelled(inner, owner)),
        Type::Opt(inner) => format!("opt_{}", spelled(inner, owner)),
        Type::Map(k, v) => format!("map_{}_{}", spelled(k, owner), spelled(v, owner)),
        Type::I32 => "i32".into(),
        Type::I64 => "i64".into(),
        Type::U32 => "u32".into(),
        Type::U64 => "u64".into(),
        Type::Bool => "bool".into(),
        Type::Str => "str".into(),
        Type::Dec => "dec".into(),
        Type::F64 => "f64".into(),
        _ => "value".into(),
    }
}

/// The fields of a route's own `Path`, `Query` or `Payload` struct.
fn route_struct<'m>(module: &'m Module, route: &Route, which: &str) -> &'m [(String, Type)] {
    let prefix = route
        .function
        .rsplit_once('_')
        .map(|(p, _)| p.to_owned())
        .unwrap_or_default();
    let name = format!("{prefix}_{which}");
    module
        .structs
        .iter()
        .find(|s| s.name == name)
        .map_or(&[], |s| s.fields.as_slice())
}

fn output_type(module: &Module, route: &Route) -> Type {
    module
        .functions
        .iter()
        .find(|f| f.name == route.function)
        .map_or(Type::Unit, |f| f.return_type.clone())
}

fn response(description: &str, schema: Option<&str>) -> String {
    match schema {
        Some(schema) => format!(
            "{{\"description\":{},\"content\":{{\"application/json\":{{\"schema\":{schema}}}}}}}",
            s(description)
        ),
        None => format!("{{\"description\":{}}}", s(description)),
    }
}

const ERROR: &str = "{\"$ref\":\"#/components/schemas/Error\"}";

pub fn openapi_json(app: &WebApp, modules: &[Module]) -> String {
    let mut schemas = Schemas {
        modules,
        done: BTreeMap::new(),
        pending: BTreeSet::new(),
    };
    // path -> method -> operation
    let mut paths: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for route in &app.routes {
        let index = app
            .features
            .iter()
            .position(|f| f.name == route.feature)
            .expect("loaded feature");
        let module = &modules[index];
        let mut parameters = Vec::new();
        let mut body = None;
        let mut responses: BTreeMap<u16, (Vec<String>, Option<String>)> = BTreeMap::new();
        let mut respond = |code: u16, why: String, schema: Option<String>| {
            let entry = responses.entry(code).or_insert((Vec::new(), schema));
            entry.0.push(why);
        };
        for (_, input) in &route.inputs {
            match input {
                Input::Path(_) => {
                    for (name, ty) in route_struct(module, route, "Path") {
                        parameters.push(format!(
                            "{{\"name\":{},\"in\":\"path\",\"required\":true,\"schema\":{}}}",
                            s(name),
                            schemas.of(module, ty)
                        ));
                    }
                    respond(
                        404,
                        "a path value is not of its type".into(),
                        Some(ERROR.into()),
                    );
                }
                Input::Query(_) => {
                    for (name, ty) in route_struct(module, route, "Query") {
                        let (required, ty) = match ty {
                            Type::Opt(inner) => (false, inner.as_ref()),
                            other => (true, other),
                        };
                        parameters.push(format!(
                            "{{\"name\":{},\"in\":\"query\",\"required\":{required},\"schema\":{}}}",
                            s(name),
                            schemas.of(module, ty)
                        ));
                    }
                    respond(
                        400,
                        "a query parameter is unknown, repeated or invalid".into(),
                        Some(ERROR.into()),
                    );
                }
                Input::Payload(_) => {
                    let fields = route_struct(module, route, "Payload").to_vec();
                    let schema = schemas.object(module, &fields);
                    // A Payload of scalars also comes from HTML forms; one with
                    // files comes only as a form with files.
                    let files = matches!(input, Input::Payload(d) if crate::dev::takes_files(d));
                    let form = match input {
                        Input::Payload(declared)
                            if crate::dev::form_fields(declared, &route.newtype_names())
                                && !files =>
                        {
                            format!(
                                ",\"application/x-www-form-urlencoded\":{{\"schema\":{schema}}}"
                            )
                        }
                        _ => String::new(),
                    };
                    body = Some(if files {
                        format!(
                            "{{\"required\":true,\"content\":{{\"multipart/form-data\":{{\"schema\":{schema}}}}}}}"
                        )
                    } else {
                        format!(
                            "{{\"required\":true,\"content\":{{\"application/json\":{{\"schema\":{schema}}}{form}}}}}"
                        )
                    });
                    if files {
                        respond(
                            413,
                            "the form is larger than `[uploads] max_bytes`".into(),
                            Some(ERROR.into()),
                        );
                        respond(
                            415,
                            "not multipart/form-data, or a file of a type `[uploads] types` does not allow (`field` says which)".into(),
                            Some(ERROR.into()),
                        );
                    }
                    respond(
                        400,
                        "the body is not valid JSON of this shape (`field` says where)".into(),
                        Some(ERROR.into()),
                    );
                    respond(
                        415,
                        "the body is not application/json".into(),
                        Some(ERROR.into()),
                    );
                }
                Input::Capability(_) => {}
                Input::Lang => parameters.push(
                    "{\"name\":\"lang\",\"in\":\"query\",\"required\":false,\"description\":\"the language; without it, the best of Accept-Language, else the default\",\"schema\":{\"type\":\"string\"}}".into(),
                ),
            }
        }
        let output = output_type(module, route);
        let mut page = false;
        let mut download = false;
        let mut events = false;
        if output == Type::Unit {
            respond(204, "done".into(), None);
        } else if output == Type::Html {
            page = true;
            respond(200, "an HTML page".into(), None);
        } else if output == Type::Redirect {
            respond(303, "a redirect within the app (Location)".into(), None);
        } else if output == Type::Download {
            download = true;
            respond(200, "a stored file".into(), None);
        } else if output == Type::EventStream {
            events = true;
            respond(
                200,
                "server-sent events, until the client closes".into(),
                None,
            );
        } else {
            respond(200, "success".into(), Some(schemas.of(module, &output)));
        }
        for (name, code) in statuses(modules, index, &route.errors) {
            respond(code, format!("err({name})"), Some(ERROR.into()));
        }
        if route.auth != "none" {
            respond(401, "no valid session".into(), Some(ERROR.into()));
            if route.auth.starts_with("role(") {
                respond(
                    403,
                    format!("the user lacks {}", route.auth),
                    Some(ERROR.into()),
                );
            }
        }
        respond(
            500,
            "a trap; the body has a trace_id".into(),
            Some(ERROR.into()),
        );
        let mut operation = vec![
            format!(
                "\"operationId\":{}",
                s(&format!(
                    "{}_{}",
                    route.method,
                    route
                        .path
                        .trim_matches('/')
                        .replace(['/', '-'], "_")
                        .replace(':', "by_")
                ))
            ),
            format!("\"tags\":[{}]", s(&route.feature)),
            format!(
                "\"x-irq-file\":{}",
                s(&route.file.to_string_lossy().replace('\\', "/"))
            ),
        ];
        if !parameters.is_empty() {
            operation.push(format!("\"parameters\":{}", list(parameters)));
        }
        if let Some(body) = body {
            operation.push(format!("\"requestBody\":{body}"));
        }
        if route.auth != "none" {
            operation.push("\"security\":[{\"bearer\":[]}]".into());
        }
        let responses: Vec<String> = responses
            .into_iter()
            .map(|(code, (why, schema))| {
                let body = if code == 200 && download {
                    format!(
                        "{{\"description\":{},\"content\":{{\"application/octet-stream\":{{\"schema\":{{\"type\":\"string\",\"format\":\"binary\"}}}}}}}}",
                        s(&why.join("; "))
                    )
                } else if code == 200 && events {
                    format!(
                        "{{\"description\":{},\"content\":{{\"text/event-stream\":{{\"schema\":{{\"type\":\"string\"}}}}}}}}",
                        s(&why.join("; "))
                    )
                } else if code == 200 && page {
                    format!(
                        "{{\"description\":{},\"content\":{{\"text/html\":{{\"schema\":{{\"type\":\"string\"}}}}}}}}",
                        s(&why.join("; "))
                    )
                } else {
                    response(&why.join("; "), schema.as_deref())
                };
                format!("{}:{body}", s(&code.to_string()))
            })
            .collect();
        operation.push(format!("\"responses\":{{{}}}", responses.join(",")));
        let path = route
            .segments
            .iter()
            .map(|seg| match seg {
                Ok(lit) => lit.clone(),
                Err(param) => format!("{{{param}}}"),
            })
            .collect::<Vec<_>>()
            .join("/");
        paths.entry(format!("/{path}")).or_default().push(format!(
            "{}:{{{}}}",
            s(&route.method),
            operation.join(",")
        ));
    }
    let paths: Vec<String> = paths
        .into_iter()
        .map(|(path, methods)| format!("{}:{{{}}}", s(&path), methods.join(",")))
        .collect();
    let mut components: Vec<String> = schemas
        .done
        .iter()
        .map(|(name, schema)| format!("{}:{schema}", s(name)))
        .collect();
    components.push(
        "\"Error\":{\"type\":\"object\",\"properties\":{\"error\":{\"type\":\"string\"},\"field\":{\"type\":\"string\"},\"trace_id\":{\"type\":\"integer\"}},\"required\":[\"error\"]}"
            .into(),
    );
    format!(
        "{{\"openapi\":\"3.1.0\",\"info\":{{\"title\":{},\"version\":\"0.0.0\",\"description\":\"Generated by irq web openapi from the app's route files and types.\"}},\"paths\":{{{}}},\"components\":{{\"schemas\":{{{}}},\"securitySchemes\":{{\"bearer\":{{\"type\":\"http\",\"scheme\":\"bearer\"}}}}}}}}",
        s(&app.name),
        paths.join(","),
        components.join(",")
    )
}
