//! The sidebar receives display text and indices only. Resolve every jump
//! against the current project; never accept a file or position from the frame.
use crate::{
    Code, GoEndpoints, Request, Route, Sources, analyze, conflict, destinations, open_checked,
    pattern::HttpPattern, search, source, source_label, title,
};
use openidea_plugin::{
    Error, Invocation, Location, Position, Project, Range, host,
    language_features::{Document, HoverAction, HoverActions},
    text,
    views::{View, ViewEvent, Viewport, Views},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    hash::{DefaultHasher, Hash, Hasher},
};

const VIEW: &str = "routes";

#[derive(Hash)]
pub(super) enum Lookup {
    Selection,
    Related,
    Line,
}

// Keep only the most recent native search. Never save a selected URL or
// accept a project path or editor range from the frame, even on refresh.
#[derive(Hash)]
pub(super) enum Filter {
    Resource(String, bool),
    Editor {
        path: String,
        range: Range,
        digest: u64,
        lookup: Lookup,
    },
}

fn fingerprint(value: impl Hash) -> u64 {
    let mut hash = DefaultHasher::new();
    value.hash(&mut hash);
    hash.finish()
}

impl Filter {
    fn key(&self, root: &str) -> String {
        format!("{:016x}", fingerprint((root, self)))
    }
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase", deny_unknown_fields)]
enum Action {
    List,
    Request {
        value: String,
    },
    Code {
        value: String,
    },
    Refresh {
        scope: String,
    },
    // Only a native menu command can supply a file. Never deserialize paths
    // received from the sandboxed sidebar.
    #[serde(skip)]
    Resource {
        path: String,
        folder: bool,
    },
    #[serde(skip)]
    Related,
    #[serde(skip)]
    Line,
    Conflicts,
    Details {
        revision: String,
        index: usize,
    },
    Open {
        revision: String,
        index: usize,
        key: String,
    },
    Site {
        revision: String,
        index: usize,
        side: usize,
    },
}

#[derive(Deserialize)]
struct Message {
    token: u64,
    #[serde(flatten)]
    action: Action,
}

fn post(body: Value) -> Result<(), Error> {
    host::post_view_message(VIEW, &body.to_string())
}

impl HoverActions for GoEndpoints {
    fn hover_actions(&mut self, doc: &Document) -> Vec<HoverAction> {
        if !self.editor_access || doc.language != "go" {
            return vec![];
        }
        let Some(root) = host::invoking_project().and_then(|p| p.root().ok()) else {
            return vec![];
        };
        let Some(path) = doc
            .path
            .strip_prefix(root.trim_end_matches(['/', '\\']))
            .and_then(|s| s.strip_prefix(['/', '\\']))
        else {
            return vec![];
        };
        let Some(file) = source::File::editing(path, &doc.text) else {
            return vec![];
        };
        let digest = fingerprint((&doc.path, &doc.text));
        analyze::registration_lines(&file)
            .into_iter()
            .take(256)
            .map(|line| HoverAction {
                line,
                start_line: line,
                end_line: line,
                icon: Some("routes.svg".into()),
                label: "Show Endpoint Details".into(),
                tooltip: Some("Show this line’s routes, handlers and calls in Go Endpoints".into()),
                command: "inspect".into(),
                argument: Some(format!("{line}:{:016x}", fingerprint((digest, line)))),
            })
            .collect()
    }
}

// OpenIDEA supplies the editor but no selection on hover-action clicks.
// Validate the line against that exact buffer, then resolve it in the project.
pub fn inspect(
    plugin: &mut GoEndpoints,
    ctx: &Invocation,
    arg: Option<&str>,
) -> Result<Option<String>, Error> {
    const STALE: &str = "This file changed. Right-click the registration again.";
    let editor = ctx.editor().ok_or(STALE)?;
    let (line, key) = arg.and_then(|s| s.split_once(':')).ok_or(STALE)?;
    let line = line.parse::<u32>().map_err(|_| STALE)?;
    let path = editor.path();
    let doc = editor.document()?;
    let digest = fingerprint((&path, &doc.text));
    if key != format!("{:016x}", fingerprint((digest, line))) {
        host::notify(
            openidea_plugin::NotificationLevel::Info,
            "Go Endpoints",
            STALE,
        );
        return Err(STALE.into());
    }
    let pos = Position::new(line, 0);
    let range = Range::new(pos, pos);
    let project = ctx.project().ok_or("Open a Go project first.")?;
    from_editor(
        plugin,
        &project,
        &doc.text,
        Location { path, range },
        Action::Line,
    )
}

pub fn show(
    plugin: &mut GoEndpoints,
    ctx: &Invocation,
    command: &str,
) -> Result<Option<String>, Error> {
    if command == "show" {
        plugin.filter = None;
        host::reveal_view(VIEW)?;
        post(json!({"show":true}))?;
        return Ok(None);
    }
    let project = ctx.project().ok_or("Open a Go project first.")?;
    if matches!(command, "file" | "folder") {
        let folder = command == "folder";
        let path = match ctx.selected_paths().as_slice() {
            [file] => Some(file.clone()),
            [] if !folder => ctx.editor().map(|editor| editor.path()),
            _ => None,
        };
        let path = if folder {
            let Some(dir) = path.filter(|p| {
                project
                    .stat(p)
                    .is_ok_and(|s| s.kind == openidea_plugin::FileKind::Directory)
            }) else {
                return Ok(Some("Select one folder in the project tree.".into()));
            };
            dir.trim_end_matches(['/', '\\']).to_owned()
        } else if let Some(file) = path.filter(|p| p.ends_with(".go")) {
            file
        } else {
            return Ok(Some("Open or select one Go file in the project.".into()));
        };
        plugin.filter = Some(Filter::Resource(path.clone(), folder));
        let body = respond(plugin, &project, Action::Resource { path, folder }, None)?;
        host::reveal_view(VIEW)?;
        post(body)?;
        return Ok(None);
    }
    let editor = ctx
        .editor()
        .ok_or("Select a route or function name in a Go file.")?;
    let ranges = match editor.selections() {
        Ok(r) => r,
        Err(Error::Denied(_)) => {
            plugin.filter = None;
            host::reveal_view(VIEW)?;
            post(
                json!({"show":true, "notice":"Enter a request or Go name here, or allow editor access in Settings › Plugins to use your caret or selection."}),
            )?;
            return Ok(None);
        }
        Err(e) => return Err(e),
    };
    let [range] = ranges.as_slice() else {
        return Ok(Some("Select one request, path or Go name.".into()));
    };
    let doc = editor.document()?;
    let Some(raw) = doc.text_in(*range) else {
        return Ok(Some(
            "The selection changed. Try again in the Go editor.".into(),
        ));
    };
    let related = command == "related";
    let text = raw.trim();
    if !related && (text.is_empty() || raw.len() > 16 * 1024 || raw.contains(['\n', '\r', '\0'])) {
        return Ok(Some(
            "Select a single request, path or Go name on one line.".into(),
        ));
    }
    let mut start = range.start.min(range.end);
    let mut end = range.start.max(range.end);
    if !text.is_empty() {
        let leading = raw.len() - raw.trim_start().len();
        let offset = text::offset(&doc.text, start).unwrap() + leading;
        start = text::position(&doc.text, offset);
        end = text::position(&doc.text, offset + text.len());
    }
    let selected = Location {
        path: editor.path(),
        range: Range::new(start, end),
    };
    let action = if related {
        Action::Related
    } else {
        selection_query(&doc.text, text, start)
    };
    from_editor(plugin, &project, &doc.text, selected, action)
}

fn from_editor(
    plugin: &mut GoEndpoints,
    project: &Project,
    document: &str,
    selected: Location,
    action: Action,
) -> Result<Option<String>, Error> {
    let previous = plugin.filter.replace(Filter::Editor {
        path: selected.path.clone(),
        range: selected.range,
        digest: fingerprint(document),
        lookup: match action {
            Action::Related => Lookup::Related,
            Action::Line => Lookup::Line,
            _ => Lookup::Selection,
        },
    });
    match respond(plugin, project, action, Some(selected)) {
        Ok(body) if body["opened"] != true => {
            host::reveal_view(VIEW)?;
            post(body)?;
        }
        other => {
            // A direct jump or failed search leaves the previous refresh key alone.
            plugin.filter = previous;
            other?;
        }
    }
    Ok(None)
}

fn selection_query(document: &str, text: &str, start: Position) -> Action {
    let value = source::unquote(text)
        .or_else(|| {
            // An editor selection often omits the surrounding quotes. Decode Go
            // escapes only when both of the quotes are actually present.
            if !text.contains('\\') {
                return None;
            }
            let at = text::offset(document, start)?;
            source::unquote(document.get(at.checked_sub(1)?..at + text.len() + 1)?)
        })
        .unwrap_or_else(|| text.to_owned());
    if Request::parse(&value).is_some()
        || HttpPattern::parse(&value).is_some_and(|p| {
            p.host.is_some()
                && (p.method.is_some()
                    || !p.path.ends_with(".go") && p.host.is_some_and(|h| h.contains('.')))
        })
    {
        Action::Request { value }
    } else {
        Action::Code { value }
    }
}

impl Views for GoEndpoints {
    fn render(&mut self, _: &str, _: Option<Viewport>, _: &Invocation) -> Result<View, Error> {
        Ok(View::message("Open Go Endpoints in the right sidebar."))
    }

    fn handle(&mut self, view: &str, event: ViewEvent, ctx: &Invocation) -> Result<(), Error> {
        let ViewEvent::Message(text) = event else {
            return Ok(());
        };
        if view != VIEW || text.len() > 64 * 1024 {
            return Ok(());
        }
        let Ok(input) = serde_json::from_str::<Message>(&text) else {
            return Ok(());
        };
        let mut body = match ctx.project() {
            Some(project) => respond(self,&project, input.action, None)
                .unwrap_or_else(|_| json!({"error":"Couldn’t read this route. Refresh Go Endpoints and try again."})),
            None => json!({"error":"Open a Go project, then refresh Go Endpoints."}),
        };
        body["token"] = json!(input.token);
        post(body)
    }
}

// Indices are local to a scan. Include source text and module resolution so
// an edit, reordered helper call or project switch cannot retarget an old row.
fn revision(root: &str, sources: &Sources) -> String {
    let mut hash = DefaultHasher::new();
    root.hash(&mut hash);
    for file in &sources.files {
        (&file.path, &file.package, &file.text).hash(&mut hash);
    }
    format!("{:016x}", hash.finish())
}

fn respond(
    plugin: &mut GoEndpoints,
    project: &Project,
    mut action: Action,
    mut selection: Option<Location>,
) -> Result<Value, Error> {
    let root = project.root()?;
    let sources = plugin.sources.refresh(project)?;
    let mut reset = None;
    let jump = matches!(action, Action::Related);
    if let Action::Refresh { scope } = &action {
        action = match plugin.filter.as_ref().filter(|f| f.key(&root) == *scope) {
            Some(Filter::Resource(path, folder)) => Action::Resource {
                path: path.clone(),
                folder: *folder,
            },
            Some(Filter::Editor {
                path,
                range,
                digest,
                lookup,
            }) => {
                if let Some(file) = sources
                    .files
                    .iter()
                    .find(|f| &f.path == path && fingerprint(&f.text) == *digest)
                    && let Some(start) = text::offset(&file.text, range.start)
                    && let Some(end) = text::offset(&file.text, range.end)
                    && let Some(value) = file.text.get(start..end)
                {
                    selection = Some(Location {
                        path: path.clone(),
                        range: *range,
                    });
                    match lookup {
                        Lookup::Related => Action::Related,
                        Lookup::Line => Action::Line,
                        Lookup::Selection => selection_query(&file.text, value, range.start),
                    }
                } else {
                    reset = Some(
                        "The selected file changed or is unavailable. Run the editor action again.",
                    );
                    Action::List
                }
            }
            None => {
                reset = Some("This search expired. Use the context menu to run it again.");
                Action::List
            }
        };
    }
    let revision = revision(&root, sources);
    let stale = match &action {
        Action::Open { revision: old, .. }
        | Action::Details { revision: old, .. }
        | Action::Site { revision: old, .. } => old != &revision,
        _ => false,
    };
    let action = if stale { Action::List } else { action };
    let code = Code::new(&sources.files);
    let mut issues = sources.issues.clone();
    let report_limits = |scan: &crate::graph::Routes, issues: &mut Vec<String>| {
        if let Some(site) = &scan.incomplete_map {
            issues.push(format!(
                "{}: Couldn’t resolve every Gorilla Mux method map. Check for dynamic entries, repeated methods or more than 32 keys.",
                source_label(&root, site)
            ));
        } else if scan.partial {
            issues.push("The scan reached a router, nesting or registration limit.".into());
        }
    };
    if matches!(action, Action::Conflicts | Action::Site { .. }) {
        let registrations = analyze::registrations(&code);
        let routes = &registrations.list;
        let (pairs, limited) = conflict::find(routes);
        if let Action::Site { index, side, .. } = action {
            let pair = pairs.get(index).ok_or("Unknown route pair.")?;
            let [a, b] = pair.indices.map(|i| &routes[i]);
            let sites = conflict::sites(a, b);
            let location = sites.get(side).ok_or("Unknown registration.")?;
            let evidence = [a, b].into_iter().flat_map(|r| {
                std::iter::once(&r.endpoint.location)
                    .chain(r.handler.location.as_ref())
                    .chain(r.setup.iter().map(AsRef::as_ref))
            });
            open_checked(project, sources, evidence, location)?;
            return Ok(json!({"opened":true}));
        }
        let pairs = pairs
            .iter()
            .map(|p| {
                let [a, b] = p.indices.map(|i| &routes[i]);
                let sites = conflict::sites(a, b);
                let entries = [a,b].into_iter().zip(sites).map(|(r,loc)| {
                json!({"title":title(r),"handler":r.handler.label,"source":source_label(&root,loc)})
            }).collect::<Vec<_>>();
                json!({"example":p.example,"entries":entries})
            })
            .collect::<Vec<_>>();
        report_limits(&registrations, &mut issues);
        if limited {
            issues.push("The conflict check reached its comparison or result limit.".into());
        }
        return Ok(
            json!({"pairs":pairs,"revision":revision,"total":routes.len(),
            "partial":!issues.is_empty(),"issues":issues}),
        );
    }

    let scan = analyze(&code);
    let routes = &scan.list;
    report_limits(&scan, &mut issues);
    let mut search_limited = false;
    let mut empty = String::new();
    let mut file = None;
    let selection = selection.as_ref();
    let mut kind = selection.map(|_| {
        if matches!(action, Action::Request { .. }) {
            "request"
        } else {
            "code"
        }
    });
    let mut by_name = false;
    let mut reverse = false;
    let (indices, via) = match action {
        Action::Details { index, .. } | Action::Open { index, .. } => {
            let route = routes.get(index).ok_or("Unknown route.")?;
            let actions = destinations(&code, route, &mut search_limited);
            if let Action::Open { key, .. } = action {
                let (_, _, location) = actions
                    .iter()
                    .find(|(k, _, _)| k == &key)
                    .ok_or("Unknown destination.")?;
                open_checked(
                    project,
                    sources,
                    actions.iter().map(|(_, _, loc)| loc),
                    location,
                )?;
                return Ok(json!({"opened":true}));
            }
            let mut details = detail_items(&root, &actions, search_limited);
            details["index"] = json!(index);
            details["revision"] = json!(revision);
            return Ok(details);
        }
        Action::List => ((0..routes.len()).collect(), vec![]),
        Action::Related | Action::Line => {
            let line = matches!(action, Action::Line);
            kind = Some(if line { "line" } else { "related" });
            let at = selection.ok_or("Place the caret in a Go file.")?;
            let digest = match &plugin.filter {
                Some(Filter::Editor { digest, .. }) => *digest,
                _ => return Err("Run Go to Related Endpoint again.".into()),
            };
            empty = if line {
                "No routes found on this line. Check the router and path, or browse all routes."
            } else {
                "Place the caret in a registration, handler, middleware or function called by a handler."
            }.into();
            if let Some(file) = code.files.iter().find(|f| f.path == at.path) {
                if fingerprint(&file.text) != digest {
                    return Err("The file changed. Run Go to Related Endpoint again.".into());
                }
                let calls = (!line).then(|| call_sites(file, at.range));
                let decl = calls
                    .as_ref()
                    .and_then(|_| enclosing_function(&code, routes, file, at));
                let rank = |loc: &Location| {
                    // A jump to an inline handler lands on `func`, before the
                    // opening brace. Its enclosing registration is outside it.
                    if loc.path != at.path
                        || decl
                            .as_ref()
                            .is_some_and(|d| loc.range.start < d.range.start)
                    {
                        return None;
                    }
                    match &calls {
                        // A method-map entry is itself a registration, even
                        // though its key and handler aren't function calls.
                        Some(_)
                            if !loc.range.is_empty()
                                && loc.range.start <= at.range.start
                                && at.range.end <= loc.range.end =>
                        {
                            Some(0)
                        }
                        Some(sites) => sites.get(&loc.range.start).map(|rank| rank + 1),
                        None => (loc.range.start.line == at.range.start.line).then_some(0),
                    }
                };
                let mut best = usize::MAX;
                let mut hits = Vec::new();
                for (i, route) in routes.iter().enumerate() {
                    let Some(depth) = rank(&route.endpoint.location)
                        .into_iter()
                        .chain(route.setup.iter().filter_map(|s| rank(s)))
                        .min()
                    else {
                        continue;
                    };
                    if depth < best {
                        best = depth;
                        hits.clear();
                    }
                    if depth == best {
                        hits.push(i);
                    }
                }
                if !hits.is_empty() {
                    (hits, vec![])
                } else if let Some(decl) = decl {
                    reverse = true;
                    search::by_code(
                        &code,
                        routes,
                        &root,
                        search::CodeQuery::Selection(&decl),
                        &mut search_limited,
                    )
                } else {
                    (vec![], vec![])
                }
            } else {
                empty = sources
                    .omission(&at.path, at.path.strip_prefix(&root).unwrap_or(&at.path))
                    .into();
                (vec![], vec![])
            }
        }
        Action::Request { value } => {
            let mut found = selection
                .and_then(|at| {
                    HttpPattern::parse(&value).map(|p| selected_pattern(sources, routes, &p, at))
                })
                .unwrap_or_default();
            if found.is_empty() {
                let Some(req) = Request::parse(&value) else {
                    return Ok(json!({"error":search::INVALID_REQUEST,"selection":kind}));
                };
                found = search::by_request(routes, &req);
                if found.is_empty() {
                    empty = search::explain_miss(&req, routes);
                }
            }
            (found, vec![])
        }
        Action::Code { value } => {
            let Some(term) = search::code_term(&value) else {
                return Ok(json!({"error":search::INVALID_CODE,"selection":kind}));
            };
            empty = search::NO_CODE.to_owned();
            let mut find = |q| search::by_code(&code, routes, &root, q, &mut search_limited);
            if let Some(at) = selection {
                let exact = find(search::CodeQuery::Selection(at));
                if !exact.0.is_empty()
                    || code.declarations.iter().any(|f| {
                        f.file.path == at.path
                            && f.decl.name.name == value
                            && f.file.ident(&f.decl.name).range == at.range
                    })
                {
                    exact
                } else {
                    by_name = true;
                    find(search::CodeQuery::Text(&term))
                }
            } else {
                find(search::CodeQuery::Text(&term))
            }
        }
        Action::Resource { path, folder } => {
            kind = Some(if folder { "folder" } else { "file" });
            let base = root.trim_end_matches(['/', '\\']);
            let name = if folder && path == base {
                "."
            } else if let Some(rel) = path
                .strip_prefix(base)
                .and_then(|p| p.strip_prefix(['/', '\\']))
            {
                rel
            } else {
                return Ok(
                    json!({"selection":"file","error":"Choose a file or folder in this project."}),
                );
            };
            file = Some(if folder {
                format!("{}/", name.replace('\\', "/"))
            } else {
                name.to_owned()
            });
            if folder || sources.files.iter().any(|f| f.path == path) {
                let query = if folder {
                    empty = "No routes use code from this folder or its subfolders.".into();
                    search::CodeQuery::Folder(&path)
                } else {
                    empty =
                        "No routes use this file. Try another Go file or browse all routes.".into();
                    search::CodeQuery::File(&path)
                };
                search::by_code(&code, routes, &root, query, &mut search_limited)
            } else {
                empty = sources.omission(&path, name).into();
                (vec![], vec![])
            }
        }
        Action::Refresh { .. } | Action::Conflicts | Action::Site { .. } => unreachable!(),
    };
    if search_limited {
        issues.push("Some calls were skipped. Search checks up to 1,500 handlers and 150,000 steps, with 32 functions and 1,024 steps per handler.".into());
    }
    if jump
        && issues.is_empty()
        && let [index] = indices.as_slice()
    {
        let route = &routes[*index];
        let target = if reverse {
            Some(&route.endpoint.location)
        } else {
            route.handler.location.as_ref()
        };
        if let Some(target) = target {
            let actions = destinations(&code, route, &mut false);
            open_checked(
                project,
                sources,
                actions.iter().map(|(_, _, loc)| loc).chain(selection),
                target,
            )?;
            return Ok(json!({"opened":true}));
        }
    }
    let expand = kind == Some("line") && indices.len() == 1;
    let mut rows = Vec::with_capacity(indices.len());
    // Leave space for the envelope under OpenIDEA's 8 MiB message limit.
    let mut remaining = (8usize << 20) - 4096 - json!([issues, file]).to_string().len();
    for (n, i) in indices.into_iter().enumerate() {
        let r = &routes[i];
        let e = &r.endpoint;
        let mut row = json!({
            "index":i, "method":e.method, "path":r.pattern.original.as_ref().unwrap_or(&e.path),
            "prefix":r.pattern.is_prefix(),
            "host":r.host, "handler":r.handler.label, "resolved":r.handler.location.is_some(),
            "source":source_label(&root,&e.location), "framework":e.framework,
            "via":via.get(n).map(|h|&h.label), "viaKey":via.get(n).map(|h|&h.key),
        });
        // A short name such as h.get can refer to many receivers. Group by
        // declaration, including the column for same-line function literals.
        // Navigation still uses only the validated index and destination key.
        if let Some(loc) = &r.handler.location {
            row["handlerAt"] = json!(format!(
                "{}:{}",
                source_label(&root, loc),
                loc.range.start.character + 1
            ));
        }
        if r.pattern.original.is_some() {
            row["normalized"] = json!(e.path);
        }
        if expand {
            let mut limited = false;
            let actions = destinations(&code, r, &mut limited);
            row["details"] = detail_items(&root, &actions, limited);
        }
        let Some(left) = remaining.checked_sub(row.to_string().len() + 1) else {
            issues.push("The route list reached the sidebar’s 8 MiB limit.".into());
            break;
        };
        remaining = left;
        rows.push(row);
    }
    let mut body = json!({"routes":rows,"total":routes.len(),"partial":!issues.is_empty(),"issues":issues,
        "empty":empty,"revision":revision,"stale":stale});
    if by_name {
        body["byName"] = json!(true);
    }
    if reverse {
        body["reverse"] = json!(true);
    }
    if let Some(kind) = kind {
        body["selection"] = json!(kind);
        body["scope"] = json!(plugin.filter.as_ref().map(|f| f.key(&root)));
    }
    if let Some(message) = reset {
        body["reset"] = json!(message);
    }
    if let Some(path) = file {
        body["file"] = json!(path);
    }
    Ok(body)
}

fn detail_items(root: &str, actions: &[(String, String, Location)], limited: bool) -> Value {
    let items = actions
        .iter()
        .map(|(key, label, loc)| json!({"key":key,"label":label,"source":source_label(root,loc)}))
        .collect::<Vec<_>>();
    json!({"items":items, "callsLimited":limited})
}

// Rank the calls enclosing the caret from inside out. A verb points to its
// name, while a helper call can point to the start of a qualified selector.
// A callback body belongs to a new block, not to the enclosing registration.
fn call_sites(file: &source::File, range: Range) -> BTreeMap<Position, usize> {
    use gosyn::token::{LitKind, Operator, Token};
    let mut sites = BTreeMap::new();
    let Ok(mut tokens) = gosyn::tokenize_source(&file.text) else {
        return sites;
    };
    tokens.retain(|t| !matches!(t.token, Token::Comment(_)));
    let mut opens = Vec::new();
    let mut blocks = Vec::new();
    let mut chains = BTreeMap::new();
    for (i, t) in tokens.iter().enumerate() {
        match t.token {
            Token::Operator(Operator::BraceLeft) if file.position(t.start) < range.start => {
                blocks.push(i)
            }
            Token::Operator(Operator::BraceRight) if file.position(t.start) < range.start => {
                blocks.pop();
            }
            Token::Operator(Operator::ParenLeft) => opens.push(i),
            Token::Operator(Operator::ParenRight) => {
                let Some(open) = opens.pop() else { break };
                if open == 0 {
                    continue;
                }
                let name = &tokens[open - 1];
                if !matches!(name.token, Token::Literal(LitKind::Ident, _)) {
                    continue;
                }
                let mut start = name.start;
                let mut site = name.start;
                if open >= 3 && tokens[open - 2].token == Token::Operator(Operator::Dot) {
                    if matches!(tokens[open - 3].token, Token::Literal(LitKind::Ident, _)) {
                        start = tokens[open - 3].start;
                        site = start;
                    } else if let Some(first) = chains.remove(&(open - 3)) {
                        start = first;
                    }
                }
                // Include the whole chained expression when selected, while
                // keeping each individual method's source identity distinct.
                if tokens
                    .get(i + 1)
                    .is_some_and(|t| t.token == Token::Operator(Operator::Dot))
                {
                    chains.insert(i, start);
                }
                if blocks.last().is_none_or(|&b| open >= b)
                    && file.position(t.end) >= range.end
                    && file.position(start) <= range.start
                    && (site == start || file.position(site) <= range.end)
                {
                    let rank = sites.len();
                    sites.insert(file.position(name.start), rank);
                    sites.insert(file.position(site), rank);
                }
            }
            _ => {}
        }
    }
    sites
}

fn enclosing_function(
    code: &Code,
    routes: &[Route],
    file: &source::File,
    at: &Location,
) -> Option<Location> {
    routes
        .iter()
        .flat_map(|r| {
            std::iter::once(&r.handler)
                .chain(&r.middleware)
                .chain(r.fallback.as_deref())
        })
        .filter_map(|t| t.inline_at(at))
        .max_by_key(|loc| loc.range.start)
        .cloned()
        .or_else(|| {
            code.declarations.iter().find_map(|f| {
                let body = f.decl.body.as_ref()?;
                (f.file.path == file.path
                    && file.position(f.decl.typ.pos) <= at.range.start
                    && at.range.end <= file.position(body.pos.1 + 1))
                .then(|| file.ident(&f.decl.name))
            })
        })
}

// A Chi regex won't match its own braces; a nested group's prefix may be
// in the middle of the final route.
fn selected_pattern(
    sources: &Sources,
    routes: &[Route],
    req: &HttpPattern,
    at: &Location,
) -> Vec<usize> {
    let Some(file) = sources.files.iter().find(|f| f.path == at.path) else {
        return vec![];
    };
    let sites = call_sites(file, at.range);
    let local = |loc: &Location| loc.path == at.path && sites.contains_key(&loc.range.start);
    routes
        .iter()
        .enumerate()
        .filter_map(|(i, r)| {
            let e = &r.endpoint;
            let pattern = r.pattern.original.as_ref().unwrap_or(&e.path);
            let setup = r.setup.iter().any(|loc| local(loc));
            let pattern_matches = [pattern, &e.path].iter().any(|p| {
                p.ends_with(&req.path)
                    || (setup
                        && p.match_indices(req.path.trim_end_matches('/'))
                            .any(|(i, part)| p[i + part.len()..].starts_with('/')))
            });
            ((local(&e.location) || setup)
                && req.host.as_ref().is_none_or(|h| r.host.as_ref() == Some(h))
                && req
                    .method
                    .as_ref()
                    .is_none_or(|m| e.method.as_ref() == Some(m))
                && pattern_matches)
                .then_some(i)
        })
        .collect()
}
