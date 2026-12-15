//! `irq web map` and `irq web explain`: what the app is and what a request
//! does, as JSON, without reading every file or running the server.
//!
//! Error statuses are not guessed: each is computed by running the feature's
//! `status` function in the interpreter.

use crate::{Input, Route, WebApp};
use irq_hir::Module;
use irq_interp::{Outcome, Value};
use std::collections::{BTreeMap, BTreeSet};

/// A JSON string literal.
pub(crate) fn s(text: &str) -> String {
    let mut out = String::new();
    crate::http_runtime::__rt_http_str(text, &mut out);
    out
}

pub(crate) fn list(items: impl IntoIterator<Item = String>) -> String {
    format!("[{}]", items.into_iter().collect::<Vec<_>>().join(","))
}

fn feature_index(app: &WebApp, name: &str) -> Option<usize> {
    app.features.iter().position(|f| f.name == name)
}

/// The URL prefix of a feature: `/order-items`, or `/` for `root`.
fn url_of(feature: &str) -> String {
    if feature == "root" {
        "/".into()
    } else {
        format!("/{}", feature.replace('_', "-"))
    }
}

/// The HTTP status each declared error gets, by running `status`.
pub(crate) fn statuses(modules: &[Module], index: usize, errors: &[String]) -> Vec<(String, u16)> {
    errors
        .iter()
        .map(|name| {
            let error = Value::Enum {
                variant: name.clone(),
                payload: None,
            };
            let code = match irq_interp::call_in(modules, index, "status", vec![error], 1_000_000) {
                Outcome::Ok(Value::Int(code)) if (400..=599).contains(&code) => code as u16,
                _ => 500,
            };
            (name.clone(), code)
        })
        .collect()
}

/// Every user function a route reaches, qualified (`products.find_product`),
/// in first-call order.
pub(crate) fn calls(modules: &[Module], index: usize, function: &str) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    let mut queue: Vec<(usize, String)> = vec![(index, function.to_owned())];
    while let Some((m, name)) = queue.pop() {
        let Some(f) = modules[m].functions.iter().find(|f| f.name == name) else {
            continue;
        };
        let mut next = Vec::new();
        for callee in irq_hir::callees(f) {
            let (target, local) = match callee.split_once('.') {
                Some((module, local)) => match modules.iter().position(|x| x.name == module) {
                    Some(t) => (t, local.to_owned()),
                    None => continue,
                },
                None => (m, callee.clone()),
            };
            let qualified = format!("{}.{local}", modules[target].name);
            if !seen.contains(&qualified) {
                seen.push(qualified);
                next.push((target, local));
            }
        }
        // Depth-first in call order.
        next.reverse();
        queue.extend(next);
    }
    seen
}

fn signature(f: &irq_ast::Function) -> String {
    // A constant (`__const_MAX`) is shown as it is written.
    if let Some(name) = f.name.strip_prefix("__const_") {
        return format!("const {name}: {}", f.return_type);
    }
    let params: Vec<String> = f
        .parameters
        .iter()
        .map(|p| format!("{}: {}", p.name, p.ty))
        .collect();
    let mut out = format!("{}({}) -> {}", f.name, params.join(", "), f.return_type);
    if !f.errors.is_empty() {
        out.push_str(&format!(" | err({})", f.errors.join(", ")));
    }
    out
}

fn effects(f: &irq_ast::Function) -> Vec<String> {
    let mut out: Vec<String> = f.reads.iter().map(|r| format!("reads: {r}")).collect();
    out.extend(f.writes.iter().map(|w| format!("writes: {w}")));
    out
}

fn inputs_json(route: &Route) -> String {
    let rows: Vec<String> = route
        .inputs
        .iter()
        .map(|(name, input)| {
            let detail = match input {
                Input::Path(fields) | Input::Query(fields) => format!(
                    "{{{}}}",
                    fields
                        .iter()
                        .map(|(n, t)| format!("{}:{}", s(n), s(t)))
                        .collect::<Vec<_>>()
                        .join(",")
                ),
                Input::Payload(fields) => s(&payload_shape(fields)),
                Input::Capability(c) => s(c),
                Input::Lang => s("i18n.Lang"),
            };
            format!("{}:{detail}", s(name))
        })
        .collect();
    format!("{{{}}}", rows.join(","))
}

/// `Payload{items: list<OrderItem>}`.
fn payload_shape(fields: &[(String, String)]) -> String {
    format!(
        "Payload{{{}}}",
        fields
            .iter()
            .map(|(n, t)| format!("{n}: {t}"))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn route_json(app: &WebApp, modules: &[Module], route: &Route) -> String {
    let index = feature_index(app, &route.feature).expect("loaded feature");
    let feature = &app.features[index];
    let function = feature
        .module
        .functions
        .iter()
        .find(|f| f.name == route.function)
        .expect("route function");
    let errors: Vec<String> = statuses(modules, index, &route.errors)
        .into_iter()
        .map(|(name, code)| format!("{}:{code}", s(&name)))
        .collect();
    format!(
        "{{\"method\":{},\"path\":{},\"auth\":{},\"file\":{},\"line\":{},\"inputs\":{},\"output\":{},\"errors\":{{{}}},\"effects\":{},\"calls\":{}}}",
        s(&route.method.to_uppercase()),
        s(&route.path),
        s(&route.auth),
        s(&route.file.to_string_lossy().replace('\\', "/")),
        route.line,
        inputs_json(route),
        s(&crate::unmangle(&route.output)),
        errors.join(","),
        list(effects(function).iter().map(|e| s(e))),
        list(calls(modules, index, &route.function).iter().map(|c| s(c))),
    )
}

/// `irq web map [feature]`: features, their public interface and routes.
pub fn map_json(app: &WebApp, modules: &[Module], only: Option<&str>) -> Result<String, String> {
    if let Some(name) = only
        && feature_index(app, name).is_none()
    {
        return Err(format!(
            "no feature `{name}`; the app has: {}",
            app.features
                .iter()
                .map(|f| f.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    let features: Vec<String> = app
        .features
        .iter()
        .filter(|f| only.is_none_or(|name| f.name == name))
        .map(|f| {
            let public_fns: Vec<String> = f
                .module
                .functions
                .iter()
                .filter(|x| x.public && !x.name.starts_with("__r") && x.name != "status")
                .map(|x| s(&signature(x)))
                .collect();
            let public_types: Vec<String> = f
                .module
                .structs
                .iter()
                .filter(|x| x.public && !x.name.starts_with("__r"))
                .map(|x| x.name.clone())
                .chain(
                    f.module
                        .enums
                        .iter()
                        .filter(|x| x.public && x.name != "Error")
                        .map(|x| x.name.clone()),
                )
                .map(|n| s(&n))
                .collect();
            let routes: Vec<String> = app
                .routes
                .iter()
                .filter(|r| r.feature == f.name)
                .map(|r| route_json(app, modules, r))
                .collect();
            let used_by: Vec<String> = app
                .features
                .iter()
                .filter(|other| other.module.uses.iter().any(|u| u.module == f.name))
                .map(|other| s(&other.name))
                .collect();
            let url = if f.name == crate::SHARED {
                "null".to_owned()
            } else {
                s(&url_of(&f.name))
            };
            format!(
                "{{\"name\":{},\"url\":{url},\"files\":{},\"uses\":{},\"used_by\":{},\"functions\":{},\"types\":{},\"routes\":{}}}",
                s(&f.name),
                list(
                    f.origins
                        .values()
                        .collect::<BTreeSet<_>>()
                        .into_iter()
                        .map(|p| s(&p.to_string_lossy().replace('\\', "/")))
                ),
                list(f.module.uses.iter().map(|u| s(&u.module))),
                list(used_by),
                list(public_fns),
                list(public_types),
                list(routes),
            )
        })
        .collect();
    Ok(format!(
        "{{\"status\":\"ok\",\"kind\":\"web_map\",\"app\":{},\"features\":{}}}",
        s(&app.name),
        list(features)
    ))
}

/// Whether `raw` is a valid value of the scalar type `ty` (as the server parses it).
fn parses(raw: &str, ty: &str) -> bool {
    match ty {
        "str" => true,
        "bool" => raw == "true" || raw == "false",
        "i32" => raw.parse::<i32>().is_ok(),
        "i64" => raw.parse::<i64>().is_ok(),
        "u32" => raw.parse::<u32>().is_ok(),
        "u64" => raw.parse::<u64>().is_ok(),
        "dec" => irq_interp::dec::__rt_dec_parse(raw).is_some(),
        "f64" => irq_interp::float::__rt_f64_parse(raw).is_some(),
        _ => false,
    }
}

/// `irq web explain <METHOD> <url>`: which file answers, what it receives, what it
/// calls, and every response it can give.
pub fn explain_json(
    app: &WebApp,
    modules: &[Module],
    method: &str,
    target: &str,
) -> Result<String, String> {
    let method = method.to_uppercase();
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    if !path.starts_with('/') {
        return Err(format!("`{target}`: a URL path starts with `/`"));
    }
    // `/static/...` is the app's static/ folder, never a route.
    if path.starts_with("/static/") {
        let Some(file) = app.statics.iter().find(|f| f.url == path) else {
            return Err(format!(
                "{path} is not a file of static/ (404): add {}",
                path.trim_start_matches('/')
            ));
        };
        if method != "GET" && method != "HEAD" {
            return Err(format!("{path} answers only GET, HEAD (405 for {method})"));
        }
        return Ok(format!(
            "{{\"status\":\"ok\",\"kind\":\"web_explain\",\"request\":{},\"static\":{{\"file\":{},\"content_type\":{}}},\"responses\":{{\"200\":[\"the file, with an ETag\"],\"304\":[\"If-None-Match has the file's ETag: the browser has it\"]}}}}",
            s(&format!("{method} {target}")),
            s(&file.file.to_string_lossy().replace('\\', "/")),
            s(file.content_type)
        ));
    }
    let segs: Vec<String> = path
        .split('/')
        .filter(|x| !x.is_empty())
        .map(str::to_owned)
        .collect();
    let mut allowed = Vec::new();
    let mut found = None;
    for route in &app.routes {
        let pattern: Vec<Option<&str>> = route
            .segments
            .iter()
            .map(|x| x.as_ref().ok().map(String::as_str))
            .collect();
        if let Some(params) = crate::http_runtime::__rt_match(&segs, &pattern) {
            if route.method.to_uppercase() == method {
                found = Some((route, params));
                break;
            }
            allowed.push(route.method.to_uppercase());
        }
    }
    let Some((route, params)) = found else {
        return Err(if allowed.is_empty() {
            format!("no route answers {method} {path} (404)")
        } else {
            format!(
                "{path} answers only {} (405 for {method})",
                allowed.join(", ")
            )
        });
    };
    let index = feature_index(app, &route.feature).expect("loaded feature");
    let mut responses: BTreeMap<u16, Vec<String>> = BTreeMap::new();
    let mut add = |code: u16, why: String| responses.entry(code).or_default().push(why);
    match route.auth.as_str() {
        "none" => {}
        auth => {
            add(
                401,
                "no valid session: send `Authorization: Bearer <token>`".into(),
            );
            if let Some(role) = auth.strip_prefix("role(").and_then(|r| r.strip_suffix(')')) {
                add(403, format!("the user does not have the role `{role}`"));
            }
        }
    }
    if route.output == "()" {
        add(204, "success, no body".into());
    } else {
        add(200, crate::unmangle(&route.output));
    }
    let names: Vec<&str> = route
        .segments
        .iter()
        .filter_map(|x| x.as_ref().err().map(String::as_str))
        .collect();
    let mut bound = Vec::new();
    for (_, input) in &route.inputs {
        match input {
            Input::Path(fields) => {
                for (field, ty) in fields {
                    let at = names.iter().position(|p| p == field).unwrap_or(0);
                    let raw = &params[at];
                    bound.push(format!("{}:{}", s(field), s(raw)));
                    if !parses(raw, ty) {
                        add(
                            404,
                            format!("`{raw}` is not a valid {ty} for `{field}`: this URL gets 404"),
                        );
                    } else if ty != "str" {
                        add(404, format!("`{field}` is not a valid {ty}"));
                    }
                }
            }
            Input::Query(fields) => {
                let mut names: Vec<&str> = fields.iter().map(|(n, _)| n.as_str()).collect();
                if route.inputs.iter().any(|(_, i)| *i == Input::Lang) {
                    names.push("lang");
                }
                for part in query.split('&').filter(|p| !p.is_empty()) {
                    let key = part.split_once('=').map_or(part, |(k, _)| k);
                    if !names.contains(&key) {
                        add(400, format!("unknown query parameter `{key}` in this URL"));
                    }
                }
                for (field, ty) in fields {
                    add(
                        400,
                        match irq_ast::opt_element(ty) {
                            Some(inner) => {
                                format!("query `{field}` repeated or not a valid {inner}")
                            }
                            None => {
                                format!("query `{field}` missing, repeated or not a valid {ty}")
                            }
                        },
                    );
                }
            }
            Input::Payload(fields) => {
                add(
                    415,
                    "the body is not `Content-Type: application/json`".into(),
                );
                add(
                    400,
                    format!("the body is not a valid {}", payload_shape(fields)),
                );
            }
            Input::Capability(_) | Input::Lang => {}
        }
    }
    for (name, code) in statuses(modules, index, &route.errors) {
        add(code, format!("err({name})"));
    }
    add(
        500,
        "a trap (overflow, contract, ...): the log has the trace id".into(),
    );
    let feature = &app.features[index];
    let function = feature
        .module
        .functions
        .iter()
        .find(|f| f.name == route.function)
        .expect("route function");
    Ok(format!(
        "{{\"status\":\"ok\",\"kind\":\"web_explain\",\"request\":{},\"route\":{{\"method\":{},\"path\":{},\"auth\":{},\"file\":{},\"line\":{},\"function\":{}}},\"inputs\":{},\"path_values\":{{{}}},\"effects\":{},\"calls\":{},\"responses\":{{{}}}}}",
        s(&format!("{method} {target}")),
        s(&method),
        s(&route.path),
        s(&route.auth),
        s(&route.file.to_string_lossy().replace('\\', "/")),
        route.line,
        s(&route.method),
        inputs_json(route),
        bound.join(","),
        list(effects(function).iter().map(|e| s(e))),
        list(calls(modules, index, &route.function).iter().map(|c| s(c))),
        responses
            .iter()
            .map(|(code, why)| format!(
                "{}:{}",
                s(&code.to_string()),
                list(why.iter().map(|w| s(w)))
            ))
            .collect::<Vec<_>>()
            .join(","),
    ))
}
