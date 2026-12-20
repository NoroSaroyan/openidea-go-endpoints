//! A mux.Route stays mutable after HandleFunc: Methods, Host and even the
//! handler can be supplied later, including through an alias. Emit once the
//! router setup has been read so a temporary ANY route never escapes.
use super::{
    Analyzer, Expr, Gorilla, Graph, Location, Options, Registration, Scope, Target, Value,
};
use crate::pattern::valid_method;
use gosyn::ast::Ident;
use std::{collections::BTreeMap, rc::Rc};

mod table;
pub(super) use table::handler_map;

#[derive(Clone, Default)]
struct Matchers {
    host: Option<String>,
    methods: Option<Vec<String>>,
    skip: bool,
}

struct Builder<'a> {
    router: usize,
    site: Location,
    calls: Vec<Rc<Location>>,
    path: String,
    options: Options,
    matchers: Matchers,
    target: Option<(Target<'a>, Vec<Target<'a>>)>,
    fallback: Option<Rc<Target<'a>>>,
}

#[derive(Default)]
pub(super) struct Builders<'a> {
    routes: Vec<Builder<'a>>,
    inherited: BTreeMap<usize, Matchers>,
}

impl<'a> Builders<'a> {
    pub(super) fn start(&mut self, graph: &Graph, router: usize, site: Location) -> usize {
        let index = self.routes.len();
        self.routes.push(Builder {
            router,
            site,
            calls: graph.calls.clone(),
            path: String::new(),
            options: graph.routers[router].options,
            matchers: self.inherited.get(&router).cloned().unwrap_or_default(),
            target: None,
            fallback: None,
        });
        index
    }

    pub(super) fn register(self, graph: &mut Graph<'a>) {
        let mut remaining = 4usize << 20;
        for r in self.routes {
            let Some((handler, middleware)) = r.target else {
                continue;
            };
            if r.path.is_empty() || r.matchers.skip {
                continue;
            }
            let methods = r.matchers.methods.unwrap_or_else(|| vec![String::new()]);
            for method in methods {
                let Some(left) = remaining
                    .checked_sub(r.path.len() + r.site.path.len() + handler.label.len() + 1)
                else {
                    graph.partial = true;
                    return;
                };
                remaining = left;
                graph.routers[r.router].registrations.push(Registration {
                    method: (!method.is_empty()).then_some(method),
                    host: r.matchers.host.clone(),
                    options: r.options,
                    path: r.path.clone(),
                    handler: handler.clone(),
                    fallback: r.fallback.clone(),
                    middleware: middleware.clone(),
                    location: r.site.clone(),
                    calls: r.calls.clone(),
                });
            }
        }
    }
}

impl<'a> Analyzer<'a> {
    pub(super) fn gorilla_route(
        &mut self,
        scope: &Scope<'a>,
        index: usize,
        verb: &Ident,
        args: &'a [Expr],
    ) -> Value<'a> {
        let name = verb.name.as_str();
        let handler = match (name, args) {
            ("Handle" | "HandleFunc", [_, h]) | ("Handler" | "HandlerFunc", [h]) => Some(h),
            _ => None,
        };
        if let Some(handler) = handler {
            let (inner, chain) = self.http_chain(scope, handler);
            self.gorilla.routes[index].target = Some((scope.http_handler(self.code, inner), chain));
        }
        let r = &mut self.gorilla.routes[index];
        // The path is the primary registration. Keep the other builder
        // steps so a caret on Methods or HandlerFunc also finds this route,
        // including when the calls use different aliases or lines.
        let mut step = scope.file.ident(verb);
        if matches!(name, "Handle" | "HandleFunc" | "Path" | "PathPrefix") {
            std::mem::swap(&mut r.site, &mut step);
        }
        if step != r.site {
            if r.calls.len() < 64 {
                r.calls.push(Rc::new(step));
            } else {
                self.graph.partial = true;
            }
        }
        let text = || args.first().and_then(|e| scope.text(self.code, e));
        match name {
            "Handle" | "HandleFunc" | "Path" | "PathPrefix" => {
                let path = text().unwrap_or_default();
                r.matchers.skip |= !r.path.is_empty() || !path.starts_with('/');
                r.path = path;
                r.options.prefix = name == "PathPrefix";
            }
            "Methods" => {
                let mut methods = Vec::new();
                for arg in args.iter().take(32) {
                    let Some(method) = scope
                        .text(self.code, arg)
                        .map(|s| s.to_ascii_uppercase())
                        .filter(|s| valid_method(s))
                    else {
                        r.matchers.skip = true;
                        break;
                    };
                    if !methods.contains(&method) {
                        methods.push(method);
                    }
                }
                if args.len() > 32 {
                    self.graph.partial = true;
                }
                if let Some(outer) = &r.matchers.methods {
                    methods.retain(|m| outer.contains(m));
                }
                r.matchers.methods = Some(methods);
            }
            "Host" => {
                let host = text().unwrap_or_default();
                r.matchers.skip |= host.is_empty()
                    || host.len() > 255
                    || !host
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"-._".contains(&c))
                    || r.matchers.host.as_ref().is_some_and(|h| *h != host);
                r.matchers.host = Some(host);
            }
            "Subrouter" => {
                let child = self.graph.router(Gorilla);
                self.graph.routers[child]
                    .created_in
                    .extend(r.calls.iter().cloned());
                // A fixed Path on the parent would also require an exact
                // match. Only prefix or pathless parent routes compose here.
                let prefix = (r.path.is_empty() || r.options.prefix).then(|| r.path.clone());
                self.graph.attach(r.router, child, prefix, r.site.clone());
                self.graph.routers[child].options.escaped_path = r.options.escaped_path;
                self.gorilla.inherited.insert(child, r.matchers.clone());
                return Value::Router(child);
            }
            // These constraints cannot be checked from just a method and
            // path. In particular, never turn a dynamic filter into ANY.
            "BuildOnly" | "Headers" | "HeadersRegexp" | "Queries" | "Schemes" | "MatcherFunc" => {
                r.matchers.skip = true;
            }
            _ => {}
        }
        Value::GorillaRoute(index)
    }
}
