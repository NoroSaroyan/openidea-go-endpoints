use crate::{Code, Location, Request, Route, resolve::Target};
use std::collections::{BTreeMap, BTreeSet};

pub const INVALID_REQUEST: &str =
    "Enter a path or HTTP URL, optionally with a method. Try GET /users/42.";
pub const INVALID_CODE: &str =
    "Enter a function name or a project path, such as Lookup or books/catalog.go.";
pub const NO_CODE: &str = "No routes found for that code. Try part of a name or a Go filename.";

pub fn code_term(input: &str) -> Option<String> {
    let term = input.trim();
    (!term.is_empty() && term.len() <= 256 && !term.chars().any(char::is_control))
        .then(|| term.replace('\\', "/").to_lowercase())
}

pub fn by_request(routes: &[Route], req: &Request) -> Vec<usize> {
    let mut matched: Vec<_> = routes
        .iter()
        .enumerate()
        .filter(|(_, r)| {
            r.pattern
                .matches(req, r.endpoint.method.as_deref(), r.host.as_deref())
        })
        .map(|(i, _)| i)
        .collect();
    matched.sort_by_key(|&i| {
        let r = &routes[i];
        let method = r.endpoint.method.as_deref();
        (
            req.host.is_some() && r.host.is_none(),
            method.is_none(),
            method != req.method.as_deref(),
            r.pattern.segments.as_slice(),
        )
    });
    matched
}

#[derive(Clone)]
pub struct CodeHit {
    pub label: String,
    pub key: String,
}

pub enum CodeQuery<'a> {
    Text(&'a str),
    Selection(&'a Location),
    File(&'a str),
    Folder(&'a str),
}

/// Inspect each handler body at most once per query. Multiple registrations
/// of the same handler may have different middleware and mount points.
pub fn by_code<'a>(
    code: &Code<'a>,
    routes: &[Route<'a>],
    root: &str,
    query: CodeQuery,
    partial: &mut bool,
) -> (Vec<usize>, Vec<CodeHit>) {
    // Editor and project-tree commands carry exact locations. A short name
    // or basename can be shared by unrelated receivers and packages.
    let contains =
        |s: &str| matches!(query, CodeQuery::Text(term) if s.to_lowercase().contains(term));
    let location = |loc: &Location| match query {
        CodeQuery::Selection(at) => at == loc,
        CodeQuery::File(file) => file == loc.path,
        CodeQuery::Folder(dir) => loc
            .path
            .strip_prefix(dir)
            .is_some_and(|s| s.starts_with(['/', '\\'])),
        CodeQuery::Text(_) => contains(
            &loc.path
                .strip_prefix(root)
                .unwrap_or(&loc.path)
                .replace('\\', "/"),
        ),
    };
    let file_query = matches!(query, CodeQuery::File(_) | CodeQuery::Folder(_))
        || matches!(query, CodeQuery::Text(q) if q.ends_with(".go") || q.contains('/'));
    let selection = match query {
        CodeQuery::Selection(at) => Some(at),
        _ => None,
    };
    let target = |t: &Target| {
        contains(&t.label)
            || t.declaration().is_some_and(contains)
            || t.location.as_ref().is_some_and(location)
            || selection.is_some_and(|at| t.referenced_at(at))
    };
    let mut calls = BTreeMap::new();
    // Let a complex handler use more of the search without multiplying its
    // worst-case cost by every distinct handler in a large workspace.
    let mut budget = 150_000;
    routes
        .iter()
        .enumerate()
        .filter_map(|(i, r)| {
            let reason = if target(&r.handler) {
                CodeHit {
                    label: format!("Handler · {}", r.handler.label),
                    key: if r.handler.location.is_some() {
                        "handler"
                    } else {
                        "registration"
                    }
                    .into(),
                }
            } else if let Some((n, mw)) = r.middleware.iter().enumerate().find(|(_, mw)| target(mw))
            {
                CodeHit {
                    label: format!("Middleware · {}", mw.label),
                    key: if mw.location.is_some() {
                        format!("middleware:{n}")
                    } else {
                        "registration".into()
                    },
                }
            } else if file_query && location(&r.endpoint.location)
                || selection.is_some_and(|at| {
                    let loc = &r.endpoint.location;
                    loc.path == at.path
                        && loc.range.start <= at.range.start
                        && at.range.end <= loc.range.end
                })
            {
                CodeHit {
                    label: format!("Registered · {}", r.handler.label),
                    key: "registration".into(),
                }
            } else if file_query
                && let Some((n, site)) = r.setup.iter().rev().enumerate().find(|(_, s)| location(s))
            {
                CodeHit {
                    label: format!("Router setup · {}", crate::source_label(root, site)),
                    key: format!("setup:{n}"),
                }
            } else if let Some(fallback) = r.fallback.as_deref().filter(|t| target(t)) {
                CodeHit {
                    label: format!("405 fallback · {}", fallback.label),
                    key: "fallback".into(),
                }
            } else {
                let loc = r.handler.location.as_ref()?;
                let key = (&loc.path, loc.range.start, r.handler.inline_context());
                if (calls.len() >= 1500 || budget == 0) && !calls.contains_key(&key) {
                    *partial = true;
                    return None;
                }
                calls
                    .entry(key)
                    .or_insert_with(|| {
                        let calls = r.handler.calls_with_budget(code, selection, &mut budget);
                        *partial |= calls.limited;
                        calls
                            .list
                            .into_iter()
                            .enumerate()
                            .find(|(_, (name, loc))| {
                                contains(name)
                                    || location(loc)
                                    || calls.selected.as_ref() == Some(loc)
                            })
                            .map(|(n, (name, _))| CodeHit {
                                label: format!("Called · {name}"),
                                key: format!("call:{n}"),
                            })
                    })
                    .clone()?
            };
            Some((i, reason))
        })
        .unzip()
}

/// Keep all user-entered request data, including credentials, out of messages.
pub fn explain_miss(req: &Request, routes: &[Route]) -> String {
    let mut methods = BTreeSet::new();
    let mut other_host = false;
    for r in routes {
        if !r.pattern.matches_path(req) {
            continue;
        }
        if req.host.zip(r.host.as_deref()).is_some_and(|(a, b)| a != b) {
            other_host = true;
        } else if let Some(method) = r.endpoint.method.as_deref() {
            methods.insert(method);
            if method == "GET" && r.pattern.implicit_head() {
                methods.insert("HEAD");
            }
        }
    }
    if !methods.is_empty() {
        return format!(
            "No matching method. Try {}.",
            methods.into_iter().collect::<Vec<_>>().join(", ")
        );
    }
    if other_host {
        return "No route matches this host. A different host has this path. Try the path alone."
            .into();
    }
    if req.path != "/" {
        let (other, advice) = match req.path.strip_suffix('/') {
            Some(p) => (p.to_owned(), "Remove the trailing slash"),
            None => (format!("{}/", req.path), "Add a trailing slash"),
        };
        if let Some(mut alt) = Request::parse(&other) {
            alt.method.clone_from(&req.method);
            alt.host = req.host;
            if routes.iter().any(|r| {
                r.pattern
                    .matches(&alt, r.endpoint.method.as_deref(), r.host.as_deref())
            }) {
                return format!("No exact match. {advice} and try again.");
            }
        }
    }
    "No route matches. Check the method, path and trailing slash.".into()
}
