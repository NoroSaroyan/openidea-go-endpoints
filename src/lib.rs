mod analyze;
mod conflict;
mod graph;
mod pattern;
mod resolve;
mod search;
mod sidebar;
mod source;

use analyze::analyze;
use graph::Route;
#[cfg(target_arch = "wasm32")]
use openidea_plugin::HoverActions;
use openidea_plugin::{
    Error, Invocation, Location, PickItem, Plugin, Project,
    endpoints::{Endpoint, EndpointsProvider},
    host, register_plugin,
};
use pattern::Request;
use source::{Code, Sources};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
struct GoEndpoints {
    sources: Sources,
    filter: Option<sidebar::Filter>,
    editor_access: bool,
}

register_plugin!(GoEndpoints, endpoints, views, hover_actions);

impl EndpointsProvider for GoEndpoints {
    fn endpoints(&mut self, ctx: &Invocation) -> Result<Vec<Endpoint>, Error> {
        let Some(project) = ctx.project() else {
            return Ok(vec![]);
        };
        let sources = self.sources.refresh(&project)?;
        let code = Code::new(&sources.files);
        Ok(analyze(&code)
            .list
            .into_iter()
            .map(|r| r.endpoint)
            .collect())
    }
}

impl Plugin for GoEndpoints {
    fn activate(&mut self, ctx: &openidea_plugin::Context) -> Result<(), Error> {
        self.editor_access = ctx.has("editor.read");
        Ok(())
    }

    fn run_command(
        &mut self,
        id: &str,
        ctx: &Invocation,
        arg: Option<&str>,
    ) -> Result<Option<String>, Error> {
        if id == "inspect" {
            return sidebar::inspect(self, ctx, arg);
        }
        if matches!(id, "show" | "related" | "selection" | "file" | "folder") {
            return sidebar::show(self, ctx, id);
        }
        let project = ctx.project().ok_or("Open a Go project first.")?;
        let input;
        let mut query = None;
        let request = match id {
            "find" => {
                let Some(line) = host::input("Request URL or path, e.g. GET /users/42", None)?
                else {
                    return Ok(None);
                };
                input = line;
                let Some(req) = Request::parse(&input) else {
                    return Ok(Some(search::INVALID_REQUEST.into()));
                };
                Some(req)
            }
            "code" => {
                let Some(line) =
                    host::input("Handler, middleware, called function or Go file", None)?
                else {
                    return Ok(None);
                };
                let Some(term) = search::code_term(&line) else {
                    return Ok(Some(search::INVALID_CODE.into()));
                };
                query = Some(term);
                None
            }
            "browse" | "conflicts" => None,
            _ => return Err("Unknown Go Endpoints command.".into()),
        };
        let sources = self.sources.refresh(&project)?;
        let code = Code::new(&sources.files);
        let routes = if id == "conflicts" {
            analyze::registrations(&code)
        } else {
            analyze(&code)
        };
        let root = project.root()?;
        if id == "conflicts" && !routes.list.is_empty() {
            return conflict::review(
                &project,
                sources,
                &routes.list,
                sources.partial() || routes.partial,
            );
        }
        let mut partial = sources.partial() || routes.partial;
        let (indices, via) = if let Some(q) = &query {
            search::by_code(
                &code,
                &routes.list,
                &root,
                search::CodeQuery::Text(q),
                &mut partial,
            )
        } else if let Some(req) = &request {
            (search::by_request(&routes.list, req), vec![])
        } else {
            ((0..routes.list.len()).collect(), vec![])
        };
        let matches: Vec<_> = indices.into_iter().map(|i| &routes.list[i]).collect();
        partial |= matches.len() > 5_000;
        if matches.is_empty() {
            let mut message = if routes.list.is_empty() {
                "No Go routes found. Check the project root and route declarations.".to_owned()
            } else if let Some(req) = &request {
                search::explain_miss(req, &routes.list)
            } else {
                search::NO_CODE.to_owned()
            };
            if partial {
                message.push_str(" Some files, routes or calls were skipped.");
            }
            return Ok(Some(message));
        }
        let note = if partial { " · Partial results" } else { "" };
        let selected = if matches.len() == 1 && (request.is_some() || query.is_some()) {
            0
        } else {
            let title = if request.is_some() {
                format!(
                    "{} matching routes · Choose a registration{note}",
                    matches.len()
                )
            } else if query.is_some() {
                format!("{} routes using this code{note}", matches.len())
            } else if matches.len() == 1 {
                format!("Go routes · 1 registration{note}")
            } else {
                format!("Go routes · {} registrations{note}", matches.len())
            };
            let mut items = route_items(&matches, &root);
            for (item, why) in items.iter_mut().zip(&via) {
                item.description = Some(format!(
                    "{} · {}",
                    why.label,
                    item.description.as_deref().unwrap_or_default()
                ));
            }
            let Some(i) = host::pick(&title, &items)?.and_then(|key| key.parse::<usize>().ok())
            else {
                return Ok(None);
            };
            i
        };
        let Some(&route) = matches.get(selected) else {
            return Ok(None);
        };
        let why = via
            .get(selected)
            .map(|hit| format!(" · {}", hit.label))
            .unwrap_or_default();
        let actions = destinations(&code, route, &mut partial);
        let note = if partial { " · Partial results" } else { "" };
        let items: Vec<_> = actions
            .iter()
            .map(|(key, name, loc)| PickItem::new(key, name).description(&source_label(&root, loc)))
            .collect();
        if let Some(key) = host::pick(&format!("{}{why}{note}", title(route)), &items)?
            && let Some((_, _, location)) = actions.iter().find(|(k, _, _)| k == &key)
        {
            open_checked(
                &project,
                sources,
                actions.iter().map(|(_, _, loc)| loc),
                location,
            )?;
        }
        Ok(None)
    }
}

fn open_checked<'a>(
    project: &Project,
    sources: &Sources,
    evidence: impl IntoIterator<Item = &'a Location>,
    location: &Location,
) -> Result<(), Error> {
    // Include intermediate call files: the target can be unchanged even
    // after the handler has stopped calling it.
    let paths: std::collections::BTreeSet<_> =
        evidence.into_iter().map(|loc| loc.path.as_str()).collect();
    for file in &sources.files {
        if (file.path == location.path || paths.contains(file.path.as_str()))
            && project.read_file(&file.path)? != file.text
        {
            return Err("The route or destination changed. Run the search again.".into());
        }
    }
    let pos = location.range.start;
    host::open_location(&location.path, pos.line, pos.character)
}

fn title(route: &Route) -> String {
    let e = &route.endpoint;
    format!(
        "{} {}{}{}",
        e.method.as_deref().unwrap_or("*"),
        route.host.as_deref().unwrap_or(""),
        route.pattern.original.as_deref().unwrap_or(&e.path),
        if route.pattern.is_prefix() {
            " (prefix)"
        } else {
            ""
        }
    )
}

fn source_label(root: &str, location: &Location) -> String {
    let path = location
        .path
        .strip_prefix(root)
        .unwrap_or(&location.path)
        .trim_start_matches(['/', '\\']);
    format!("{}:{}", path, location.range.start.line + 1)
}

fn route_items(routes: &[&Route], root: &str) -> Vec<PickItem> {
    let mut counts = BTreeMap::new();
    for r in routes {
        *counts
            .entry((r.root_router, &r.registered, &r.pattern.segments))
            .or_insert(0) += 1;
    }
    routes
        .iter()
        .take(5_000)
        .enumerate()
        .map(|(i, r)| {
            let e = &r.endpoint;
            let count = counts[&(r.root_router, &r.registered, &r.pattern.segments)];
            let duplicate = if count > 1 {
                format!(" · Possible conflict: {count} with same pattern on this router")
            } else {
                String::new()
            };
            let description = format!(
                "{} · {} · {}{duplicate}",
                r.handler.label,
                e.framework,
                source_label(root, &e.location)
            );
            PickItem::new(&i.to_string(), &title(r)).description(&description)
        })
        .collect()
}

fn destinations<'a>(
    code: &Code<'a>,
    route: &Route<'a>,
    limited: &mut bool,
) -> Vec<(String, String, Location)> {
    let mut items = vec![];
    let name = &route.handler.label;
    let registration = if let Some(loc) = &route.handler.location {
        items.push((
            "handler".into(),
            format!("Open handler · {name}"),
            loc.clone(),
        ));
        format!("Open registration · {}", route.endpoint.framework)
    } else {
        format!("Open registration · {name} (handler unresolved)")
    };
    items.push((
        "registration".into(),
        registration,
        route.endpoint.location.clone(),
    ));
    if let Some(loc) = route.fallback.as_ref().and_then(|t| t.location.as_ref()) {
        items.push((
            "fallback".into(),
            "405 · Method not allowed".into(),
            loc.clone(),
        ));
    }
    // Keep every column for caret lookups, but show only one link to a
    // fluent chain such as PathPrefix(...).Subrouter() on a single line.
    let registration = &route.endpoint.location;
    let mut lines = BTreeSet::from([(&registration.path, registration.range.start.line)]);
    for (i, loc) in route.setup.iter().rev().enumerate() {
        if !lines.insert((&loc.path, loc.range.start.line)) {
            continue;
        }
        items.push((
            format!("setup:{i}"),
            "Open router setup".into(),
            loc.as_ref().clone(),
        ));
    }
    for (i, mw) in route.middleware.iter().enumerate() {
        if let Some(loc) = &mw.location {
            items.push((
                format!("middleware:{i}"),
                format!("Middleware · {}", mw.label),
                loc.clone(),
            ));
        }
    }
    let calls = route.handler.calls_at(code, None);
    *limited |= calls.limited;
    for (i, (name, loc)) in calls.list.into_iter().enumerate() {
        items.push((format!("call:{i}"), format!("Called · {name}"), loc));
    }
    items
}

#[cfg(test)]
mod tests;
