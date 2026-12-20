use crate::{
    pattern::{Framework, HttpPattern, Options, Pattern, valid_method},
    resolve::{Layer, Target},
};
use openidea_plugin::{Location, endpoints::Endpoint};
use std::rc::Rc;

pub struct Registration<'a> {
    pub method: Option<String>,
    pub options: Options,
    pub path: String,
    pub host: Option<String>,
    pub location: Location,
    pub calls: Vec<Rc<Location>>,
    pub handler: Target<'a>,
    pub fallback: Option<Rc<Target<'a>>>,
    pub middleware: Vec<Target<'a>>,
}

pub struct Route<'a> {
    pub endpoint: Endpoint,
    pub root_router: usize,
    pub registered: (Option<String>, Option<String>),
    pub setup: Vec<Rc<Location>>,
    pub pattern: Pattern,
    pub host: Option<String>,
    pub handler: Target<'a>,
    pub fallback: Option<Rc<Target<'a>>>,
    pub middleware: Vec<Target<'a>>,
}

struct Mount<'a> {
    site: Rc<Location>,
    calls: Vec<Rc<Location>>,
    prefix: String,
    dispatch: Option<HttpPattern>,
    child: usize,
    middleware: Vec<Target<'a>>,
}

pub struct Router<'a> {
    pub framework: Framework,
    pub options: Options,
    pub chain_path: Option<String>,
    pub echo_engine: bool,
    pub pre: Vec<Target<'a>>,
    pub global: Vec<Target<'a>>,
    pub middleware: Vec<Target<'a>>,
    pub registrations: Vec<Registration<'a>>,
    pub created_in: Vec<Rc<Location>>,
    nested: bool,
    mounts: Vec<Mount<'a>>,
}

#[derive(Default)]
pub struct Graph<'a> {
    pub routers: Vec<Router<'a>>,
    pub calls: Vec<Rc<Location>>,
    pub partial: bool,
    pub incomplete_map: Option<Location>,
}

pub struct Routes<'a> {
    pub list: Vec<Route<'a>>,
    pub partial: bool,
    pub incomplete_map: Option<Location>,
}

#[derive(Default)]
struct Visit<'a> {
    id: usize,
    router: usize,
    base: String,
    required: HttpPattern,
    inherited: Vec<Target<'a>>,
    ancestors: Vec<usize>,
    setup: Vec<Rc<Location>>,
}

impl<'a> Graph<'a> {
    pub fn router(&mut self, framework: Framework) -> usize {
        let id = self.routers.len();
        self.routers.push(Router {
            framework,
            options: Options::default(),
            chain_path: None,
            echo_engine: framework == Framework::Echo,
            pre: vec![],
            global: vec![],
            middleware: vec![],
            registrations: vec![],
            created_in: self.calls.clone(),
            nested: false,
            mounts: vec![],
        });
        id
    }

    // Keep mount edges until all registrations are known. A router may be
    // populated after mounting or mounted more than once, even across files.
    pub fn attach(&mut self, parent: usize, child: usize, prefix: Option<String>, site: Location) {
        let middleware = self.routers[parent].middleware.clone();
        self.mount(parent, child, prefix, None, middleware, site);
    }

    pub fn mount(
        &mut self,
        parent: usize,
        child: usize,
        prefix: Option<String>,
        dispatch: Option<HttpPattern>,
        middleware: Vec<Target<'a>>,
        site: Location,
    ) {
        if parent == child {
            return;
        }
        self.routers[child].nested = true;
        // An unknown prefix must not leak its descendants as top-level routes.
        if let Some(prefix) = prefix {
            self.routers[parent].mounts.push(Mount {
                site: Rc::new(site),
                calls: self.calls.clone(),
                child,
                prefix,
                dispatch,
                middleware,
            });
        }
    }

    pub fn finish(self) -> Routes<'a> {
        let mut routes = Routes {
            list: vec![],
            partial: self.partial || self.incomplete_map.is_some(),
            incomplete_map: self.incomplete_map,
        };
        let mut bytes = 0;
        let mut visits = 0;
        let mut stack = vec![];
        for (root, node) in self.routers.iter().enumerate() {
            if !node.nested {
                stack.push(Visit {
                    id: root,
                    router: root,
                    ..Visit::default()
                });
            }
        }
        while let Some(Visit {
            id,
            router,
            base,
            required,
            mut inherited,
            mut ancestors,
            mut setup,
        }) = stack.pop()
        {
            visits += 1;
            if visits > 20_000 {
                routes.partial = true;
                break;
            }
            if ancestors.len() >= 40 || ancestors.contains(&id) || base.len() > 8192 {
                routes.partial = true;
                continue;
            }
            ancestors.push(id);
            let node = &self.routers[id];
            append_calls(&mut setup, &node.created_in);
            // Echo applies engine Pre and Use at request time, even when
            // middleware was installed after a route or group was declared.
            inherited.extend(
                node.pre
                    .iter()
                    .chain(&node.global)
                    .take(32 - inherited.len())
                    .cloned(),
            );
            // Router groups share their engine's configuration. A Fiber v3
            // mount can suppress automatic HEAD on either side of the mount.
            let mut options = ancestors
                .iter()
                .map(|&i| &self.routers[i])
                .find(|r| r.framework == node.framework)
                .unwrap()
                .options;
            options.disable_head |= ancestors
                .iter()
                .any(|&i| self.routers[i].options.disable_head);
            for mount in &node.mounts {
                if stack.len() + visits >= 20_000 {
                    routes.partial = true;
                    break;
                }
                // Plain ServeMux delegation keeps the URL intact. Restrict its
                // children to the outer subtree instead of adding it twice.
                let mut filter = required.clone();
                if let Some(outer) = &mount.dispatch {
                    let Some(restricted) = required.restrict(&outer.method, &outer.host, true)
                    else {
                        continue;
                    };
                    filter = restricted;
                    let next = join(&base, &outer.path);
                    if next.starts_with(&required.path) {
                        filter.path = next;
                    } else if !required.path.starts_with(&next) {
                        continue;
                    }
                }
                let mut middleware = inherited.clone();
                middleware.extend(
                    mount
                        .middleware
                        .iter()
                        .take(32 - middleware.len())
                        .map(|m| rebase(m, &base)),
                );
                let mut sites = setup.clone();
                append_calls(&mut sites, &mount.calls);
                sites.push(mount.site.clone());
                stack.push(Visit {
                    id: mount.child,
                    router: if mount.dispatch.is_some() {
                        mount.child
                    } else {
                        router
                    },
                    base: join(&base, &mount.prefix),
                    required: filter,
                    inherited: middleware,
                    ancestors: ancestors.clone(),
                    setup: sites,
                });
            }
            for r in &node.registrations {
                if r.method.as_deref().is_some_and(|s| !valid_method(s)) {
                    continue;
                }
                let raw = join(&base, &r.path);
                if !raw.starts_with(&required.path) {
                    continue;
                }
                let middleware: Vec<_> = inherited
                    .iter()
                    .cloned()
                    .chain(r.middleware.iter().map(|m| rebase(m, &base)))
                    .filter(|m| applies(m, &raw, node.framework, options.case_sensitive))
                    .take(32)
                    .collect();
                // Gorilla snapshots path settings when a route is created.
                let options = if node.framework == Framework::Gorilla {
                    r.options
                } else {
                    options
                };
                let head = !options.disable_head
                    && (r.options.implicit_head
                        || middleware
                            .iter()
                            .any(|m| matches!(m.layer, Layer::ChiGetHead)));
                let Some(effective) = required.restrict(&r.method, &r.host, head) else {
                    continue;
                };
                let settings = Options {
                    implicit_head: head,
                    chi_mount_root: node.framework == Framework::Chi
                        && !base.is_empty()
                        && r.path == "/",
                    ..options
                };
                let Some(pattern) = Pattern::parse(node.framework, &raw, settings) else {
                    continue;
                };
                let framework = node.framework.name().to_owned();
                bytes += r.location.path.len()
                    + framework.len()
                    + pattern.path.len()
                    + effective.method.as_ref().map_or(0, String::len)
                    + r.handler.label.len();
                // OpenIDEA validates the entire response as one batch.
                if bytes > 4 << 20 || routes.list.len() >= 10_000 {
                    routes.partial = true;
                    return routes;
                }
                let endpoint = Endpoint {
                    method: effective.method,
                    path: pattern.path.clone(),
                    framework,
                    handler: Some(r.handler.label.clone()),
                    location: r.location.clone(),
                };
                let mut sites = setup.clone();
                append_calls(&mut sites, &r.calls);
                routes.list.push(Route {
                    endpoint,
                    root_router: router,
                    registered: (r.method.clone(), r.host.clone()),
                    setup: sites,
                    pattern,
                    host: effective.host,
                    handler: r.handler.clone(),
                    fallback: r.fallback.clone(),
                    middleware,
                });
            }
        }
        routes.list.sort_by(|a, b| {
            let (a, b) = (&a.endpoint, &b.endpoint);
            (&a.path, &a.method, &a.location.path, a.location.range).cmp(&(
                &b.path,
                &b.method,
                &b.location.path,
                b.location.range,
            ))
        });
        routes
    }
}

// A single helper may create, mount and populate a router. Offer its
// invocation once, while retaining distinct calls through the same helper.
fn append_calls(sites: &mut Vec<Rc<Location>>, calls: &[Rc<Location>]) {
    for call in calls {
        if !sites.iter().any(|s| Rc::ptr_eq(s, call)) {
            sites.push(call.clone());
        }
    }
}

fn rebase<'a>(target: &Target<'a>, base: &str) -> Target<'a> {
    let mut result = target.clone();
    if let Layer::FiberPaths(paths) = &target.layer {
        result.layer = Layer::FiberPaths(paths.iter().map(|p| join(base, p)).collect());
    }
    result
}

fn applies(target: &Target, path: &str, framework: Framework, case_sensitive: bool) -> bool {
    let Layer::FiberPaths(prefixes) = &target.layer else {
        return true;
    };
    prefixes.iter().any(|p| {
        let p = p.trim_end_matches('/');
        let Some(start) = path.get(..p.len()) else {
            return false;
        };
        (start == p || (!case_sensitive && start.eq_ignore_ascii_case(p)))
            && (framework == Framework::Fiber
                || p.len() == path.len()
                || path[p.len()..].starts_with('/'))
    })
}

fn join(base: &str, path: &str) -> String {
    if path.is_empty() {
        return base.to_owned();
    }
    if base.is_empty() && path.starts_with('/') {
        return path.to_owned();
    }
    format!(
        "{}/{}",
        base.trim_end_matches('/'),
        path.trim_start_matches('/')
    )
}
