use crate::{
    graph::{Graph, Registration, Routes},
    pattern::{
        Framework::{self, *},
        HttpPattern, Options,
    },
    resolve::{Layer, Scope, Target, Value, label},
    source::{Code, Function, router_type},
};
use gosyn::{
    ast::{self, DeclStmt, Declaration, Element, Expression as Expr, Statement},
    token::Operator,
};
use openidea_plugin::Location;
use std::collections::{BTreeMap, BTreeSet};

mod gorilla;

type FunctionKey<'a> = (&'a str, usize);

struct Invocation<'a> {
    site: Location,
    args: Vec<Option<Value<'a>>>,
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Routes,
    Registrations,
    Editor,
}

struct Analyzer<'a> {
    code: &'a Code<'a>,
    mode: Mode,
    graph: Graph<'a>,
    gorilla: gorilla::Builders<'a>,
    globals: BTreeMap<String, BTreeMap<String, Value<'a>>>,
    bound: BTreeMap<FunctionKey<'a>, bool>,
    replay: bool,
    active: BTreeSet<FunctionKey<'a>>,
    remaining: usize,
    editor_lines: BTreeSet<u32>,
}

pub fn analyze<'a>(code: &'a Code<'a>) -> Routes<'a> {
    scan(code, Mode::Routes)
}

// ServeMux checks registrations before dispatch. Include the mount itself,
// and check its child once with the child's own methods, hosts and paths.
pub fn registrations<'a>(code: &'a Code<'a>) -> Routes<'a> {
    scan(code, Mode::Registrations)
}

// For line actions we only need the positions of local registrations.
// Avoid replaying helpers, expanding mounts or compiling path matchers.
pub fn registration_lines(file: &crate::source::File) -> BTreeSet<u32> {
    let code = Code::new(std::slice::from_ref(file));
    let mut scan = index(&code, Mode::Editor, &BTreeMap::new());
    scan.gorilla.register(&mut scan.graph);
    scan.graph
        .routers
        .iter()
        .flat_map(|r| &r.registrations)
        .map(|r| r.location.range.start.line)
        .chain(scan.editor_lines)
        .collect()
}

fn scan<'a>(code: &'a Code<'a>, mode: Mode) -> Routes<'a> {
    let mut scan = index(code, mode, &BTreeMap::new());
    if scan.replay {
        // A helper was indexed as a standalone entry before we saw its
        // caller. Rebuild once from the actual roots, reusing the ASTs. Just
        // hiding the helper's routers would leave writes to shared muxes.
        let bound = std::mem::take(&mut scan.bound);
        drop(scan);
        scan = index(code, mode, &bound);
    }
    scan.gorilla.register(&mut scan.graph);
    scan.graph.finish()
}

fn index<'a>(code: &'a Code<'a>, mode: Mode, known: &BTreeMap<FunctionKey, bool>) -> Analyzer<'a> {
    let mut scan = Analyzer {
        code,
        mode,
        graph: Graph::default(),
        gorilla: gorilla::Builders::default(),
        globals: BTreeMap::new(),
        bound: BTreeMap::new(),
        replay: false,
        active: BTreeSet::new(),
        remaining: 512 * 1024,
        editor_lines: BTreeSet::new(),
    };
    scan.graph.router(Http); // net/http.DefaultServeMux
    for file in code.files {
        let mut scope = Scope::new(file);
        scope.vars = scan.globals.remove(&file.package).unwrap_or_default();
        for decl in &file.ast.decl {
            if let Declaration::Variable(v) = decl {
                scan.variables(&mut scope, &v.specs);
            }
        }
        // A mutable package variable is not a constant path.
        scope.vars.retain(|_, v| {
            matches!(
                v,
                Value::Router(_) | Value::GorillaRoute(_) | Value::Object(_)
            )
        });
        scan.globals.insert(file.package.clone(), scope.vars);
    }
    for &f in &code.declarations {
        if known.get(&(f.file.path.as_str(), f.decl.name.pos)) != Some(&true) {
            scan.function(f, None);
        }
    }
    scan
}

impl<'a> Analyzer<'a> {
    fn function(&mut self, f: Function<'a>, caller: Option<Invocation<'a>>) -> Option<usize> {
        if self.mode == Mode::Editor && caller.is_some() {
            return None;
        }
        let key = (f.file.path.as_str(), f.decl.name.pos);
        let body = f.decl.body.as_ref()?;
        if caller.is_none() && self.bound.contains_key(&key) {
            return None;
        }
        if self.active.len() >= 24 || self.active.contains(&key) {
            self.graph.partial = true;
            return None;
        }
        if let Some(previous) = self.bound.insert(key, caller.is_some()) {
            self.replay |= !previous;
            // Count repeated work in source characters, with a minimum cost
            // per call so tiny mutually branching helpers are bounded too.
            let Some(left) = self
                .remaining
                .checked_sub((body.pos.1 - body.pos.0).max(512))
            else {
                self.graph.partial = true;
                return None;
            };
            self.remaining = left;
        }
        self.active.insert(key);
        if let Some(call) = &caller {
            self.graph.calls.push(call.site.clone().into());
        }
        let mut scope = Scope::new(f.file);
        scope.vars = self
            .globals
            .get(&f.file.package)
            .cloned()
            .unwrap_or_default();
        scope.bind_types(f);
        let mut index = 0;
        for field in &f.decl.typ.params.list {
            let ty = f.file.ty(&field.typ);
            let framework = ty.as_deref().and_then(router_type);
            for name in &field.name {
                if let Some(call) = &caller {
                    if let Some(Some(value)) = call.args.get(index) {
                        scope.vars.insert(name.name.clone(), value.clone());
                    } else if framework.is_some() {
                        scope.vars.insert(name.name.clone(), Value::Unknown);
                    }
                } else if let Some(kind) = framework {
                    let id = self.graph.router(kind);
                    if ty.as_ref().is_some_and(|s| s.ends_with("::Group")) {
                        self.graph.routers[id].echo_engine = false;
                    }
                    scope.vars.insert(name.name.clone(), Value::Router(id));
                }
                index += 1;
            }
            if field.name.is_empty() {
                index += 1;
            }
        }
        let returned = self.block(&mut scope, &body.list);
        if caller.is_some() {
            self.graph.calls.pop();
        }
        self.active.remove(&key);
        returned
    }

    fn variables(&mut self, scope: &mut Scope<'a>, specs: &'a [ast::VarSpec]) {
        for spec in specs {
            for (i, id) in spec.name.iter().enumerate() {
                let value = if let Some(expr) = spec.values.get(i) {
                    scope
                        .local_handler(self.code, id, expr)
                        .unwrap_or_else(|| self.eval(scope, expr))
                } else if let Some(ty) = spec.typ.as_ref().and_then(|t| scope.file.ty(t)) {
                    router_type(&ty)
                        .map(|k| Value::Router(self.graph.router(k)))
                        .unwrap_or(Value::Object(ty))
                } else {
                    Value::Unknown
                };
                scope.vars.insert(id.name.clone(), value);
            }
        }
    }

    fn branch(&mut self, scope: &Scope<'a>, statements: &'a [Statement]) -> Scope<'a> {
        // A conditional Use call is known inside this branch only.
        let before: Vec<_> = scope
            .vars
            .values()
            .filter_map(Value::router)
            .map(|id| {
                let r = &self.graph.routers[id];
                (
                    id,
                    r.middleware.len(),
                    r.pre.len(),
                    r.global.len(),
                    r.options,
                )
            })
            .collect();
        let mut branch = scope.nested();
        self.block(&mut branch, statements);
        for (id, n, pre, global, options) in before {
            let r = &mut self.graph.routers[id];
            r.middleware.truncate(n);
            r.pre.truncate(pre);
            r.global.truncate(global);
            r.options = options;
        }
        branch
    }

    fn block(&mut self, scope: &mut Scope<'a>, statements: &'a [Statement]) -> Option<usize> {
        let mut returned = None;
        // gosyn can emit an empty statement for the semicolon after a loop.
        let mut statements = statements
            .iter()
            .filter(|s| !matches!(s, Statement::Empty(_)))
            .peekable();
        while let Some(stmt) = statements.next() {
            match stmt {
                Statement::Declaration(DeclStmt::Variable(v)) => self.variables(scope, &v.specs),
                Statement::Declaration(DeclStmt::Const(c)) => {
                    for spec in &c.specs {
                        for (id, expr) in spec.name.iter().zip(&spec.values) {
                            let value = scope
                                .text(self.code, expr)
                                .map(Value::Text)
                                .unwrap_or_default();
                            scope.vars.insert(id.name.clone(), value);
                        }
                    }
                }
                Statement::Assign(a) => {
                    let values: Vec<_> = a
                        .right
                        .iter()
                        .enumerate()
                        .map(|(i, e)| {
                            if let Some(Expr::Ident(id)) = a.left.get(i)
                                && let Some(value) = scope.local_handler(self.code, id, e)
                            {
                                return value;
                            }
                            self.eval(scope, e)
                        })
                        .collect();
                    for (i, left) in a.left.iter().enumerate() {
                        if let Expr::Selector(s) = left
                            && let Some(id) = label(&s.x).and_then(|n| scope.vars.get(&n)?.router())
                            && self.graph.routers[id].framework == Gin
                            && let Some(Expr::Ident(value)) = a.right.get(i)
                            && matches!(value.name.as_str(), "true" | "false")
                        {
                            let options = &mut self.graph.routers[id].options;
                            match s.sel.name.as_str() {
                                "UseRawPath" => options.raw_path = value.name == "true",
                                "UseEscapedPath" => options.escaped_path = value.name == "true",
                                _ => {}
                            }
                        }
                        if let Some(name) = label(left) {
                            let value = if matches!(a.op, Operator::Assign | Operator::Define) {
                                values.get(i).cloned().unwrap_or_default()
                            } else {
                                Value::Unknown
                            };
                            scope.assign(name, value, a.op);
                        }
                    }
                }
                Statement::Expr(e) => {
                    self.eval(scope, &e.expr);
                }
                Statement::Range(s) if self.method_loop(scope, s, statements.peek().copied()) => {
                    // The following statement is a verified 405 fallback.
                    statements.next();
                }
                Statement::Block(b) => {
                    let mut nested = scope.nested();
                    self.block(&mut nested, &b.list);
                    scope.merge_branch(nested);
                }
                Statement::If(s) => {
                    let mut branch = scope.nested();
                    if let Some(init) = &s.init {
                        self.block(&mut branch, std::slice::from_ref(init));
                    }
                    scope.merge_branch(self.branch(&branch, &s.body.list));
                    if let Some(other) = &s.else_ {
                        scope.merge_branch(self.branch(&branch, std::slice::from_ref(other)));
                    }
                    scope.merge_branch(branch);
                }
                Statement::Switch(s) => {
                    let mut branch = scope.nested();
                    if let Some(init) = &s.init {
                        self.block(&mut branch, std::slice::from_ref(init));
                    }
                    for case in &s.block.body {
                        scope.merge_branch(self.branch(&branch, &case.body));
                    }
                    scope.merge_branch(branch);
                }
                Statement::Return(r) => {
                    if let [expr] = r.ret.as_slice() {
                        returned = self.eval(scope, expr).router();
                    }
                }
                _ => {}
            }
        }
        returned
    }

    fn eval(&mut self, scope: &mut Scope<'a>, expr: &'a Expr) -> Value<'a> {
        match expr {
            Expr::Call(call) => return self.call(scope, call),
            Expr::Paren(p) => return self.eval(scope, &p.expr),
            Expr::Operation(o) if o.op == Operator::And && o.y.is_none() => {
                return self.eval(scope, &o.x);
            }
            Expr::Ident(id) => {
                if let Some(value) = scope.vars.get(&id.name) {
                    return value.clone();
                }
            }
            Expr::Selector(s) => {
                if s.sel.name == "DefaultServeMux" && scope.import(&s.x) == Some("net/http") {
                    return Value::Router(0);
                }
                if let Some(name) = label(expr)
                    && let Some(value) = scope.vars.get(&name)
                {
                    return value.clone();
                }
            }
            _ => {}
        }
        if let Some(ty) = scope.object(self.code, expr) {
            if let Some(kind) = router_type(&ty) {
                let value = Value::Router(self.graph.router(kind));
                if let Some(name) = label(expr) {
                    scope.vars.insert(name, value.clone());
                }
                return value;
            }
            return Value::Object(ty);
        }
        if let Some(key) = scope.callable(self.code, expr) {
            return Value::Callable(key);
        }
        scope
            .text(self.code, expr)
            .map(Value::Text)
            .unwrap_or_default()
    }

    fn call(&mut self, scope: &mut Scope<'a>, call: &'a ast::Call) -> Value<'a> {
        if self.mode == Mode::Editor {
            self.method_lines(scope, call);
        }
        if let Expr::Ident(id) = &*call.func
            && id.name == "new"
            && !scope.vars.contains_key("new")
            && let [arg] = call.args.as_slice()
            && let Some(ty) = scope.file.ty(arg)
        {
            return router_type(&ty)
                .map(|k| Value::Router(self.graph.router(k)))
                .unwrap_or(Value::Object(ty));
        }
        if let Expr::Selector(s) = &*call.func {
            let name = s.sel.name.as_str();
            if let Some(kind) = scope.import(&s.x).and_then(Framework::package) {
                return match (kind, name) {
                    (Http, "NewServeMux")
                    | (Gin, "New" | "Default")
                    | (Chi, "NewRouter" | "NewMux")
                    | (Gorilla, "NewRouter")
                    | (Echo, "New") => Value::Router(self.graph.router(kind)),
                    (Fiber | Fiber3, "New") => {
                        let id = self.graph.router(kind);
                        if let [Expr::CompositeLit(config)] = call.args.as_slice() {
                            let options = &mut self.graph.routers[id].options;
                            for item in &config.val.values {
                                let (
                                    Some(Element::Expr(Expr::Ident(key))),
                                    Element::Expr(Expr::Ident(val)),
                                ) = (&item.key, &item.val)
                                else {
                                    continue;
                                };
                                if val.name != "true" {
                                    continue;
                                }
                                match key.name.as_str() {
                                    "CaseSensitive" => options.case_sensitive = true,
                                    "StrictRouting" => options.strict = true,
                                    "DisableHeadAutoRegister" if kind == Fiber3 => {
                                        options.disable_head = true
                                    }
                                    "UnescapePath" => options.unescape = true,
                                    _ => {}
                                }
                            }
                        }
                        Value::Router(id)
                    }
                    (Http, "Handle" | "HandleFunc") => self.on_router(scope, 0, &s.sel, &call.args),
                    _ => Value::Unknown,
                };
            }
            match self.eval(scope, &s.x) {
                Value::Router(id) => return self.on_router(scope, id, &s.sel, &call.args),
                Value::GorillaRoute(i) => return self.gorilla_route(scope, i, &s.sel, &call.args),
                _ => {}
            }
        }
        let Some(f) = scope.function(self.code, &call.func) else {
            return Value::Unknown;
        };
        if f.route_helper {
            // Share the actual router. Use, configuration and mounts inside a
            // helper must be visible to subsequent calls on the same value.
            let mut args = Vec::new();
            for field in &f.decl.typ.params.list {
                let router = f.file.ty(&field.typ).as_deref().and_then(router_type);
                for i in 0..field.name.len().max(1) {
                    let value = call.args.get(args.len()).and_then(|arg| {
                        if let Some(kind) = router {
                            let id = self.eval(scope, arg).router()?;
                            (self.graph.routers[id].framework == kind).then_some(Value::Router(id))
                        } else if let Expr::TypeMap(typ) = &field.typ {
                            // Only carry an immediately consumed literal. A map
                            // may have been mutated or escaped after any use.
                            let Statement::Range(s) = f.decl.body.as_ref()?.list.first()? else {
                                return None;
                            };
                            let Expr::Ident(id) = &s.expr else {
                                return None;
                            };
                            if field.name.get(i)?.name != id.name
                                || !gorilla::handler_map(f.file, typ)
                            {
                                return None;
                            }
                            self.method_map(scope, arg)
                        } else {
                            scope.argument(self.code, f.file, &field.typ, arg)
                        }
                    });
                    args.push(value);
                }
            }
            let input = Invocation {
                site: scope.file.location(call.func.pos(), 0),
                args,
            };
            if let Some(router) = self.function(f, Some(input)) {
                return Value::Router(router);
            }
        }
        f.result_type().map(Value::Object).unwrap_or_default()
    }

    fn middleware(&self, scope: &Scope<'a>, args: &'a [Expr]) -> Vec<Target<'a>> {
        args.iter()
            .take(32)
            .map(|expr| {
                let mut item = scope.target(self.code, expr);
                if item.location.is_none() {
                    item.location = Some(scope.file.location(expr.pos(), 0));
                }
                item
            })
            .collect()
    }

    fn on_router(
        &mut self,
        scope: &mut Scope<'a>,
        id: usize,
        verb: &ast::Ident,
        args: &'a [Expr],
    ) -> Value<'a> {
        let kind = self.graph.routers[id].framework;
        let name = verb.name.as_str();
        let text = |i| args.get(i).and_then(|s| scope.text(self.code, s));
        match (kind, name) {
            (Gorilla, "UseEncodedPath" | "StrictSlash" | "SkipClean") => {
                if name == "UseEncodedPath" {
                    self.graph.routers[id].options.escaped_path = true;
                }
                return Value::Router(id);
            }
            (
                Gorilla,
                "Handle" | "HandleFunc" | "NewRoute" | "Path" | "PathPrefix" | "Methods" | "Host"
                | "Name",
            ) => {
                let index = self.gorilla.start(&self.graph, id, scope.file.ident(verb));
                return self.gorilla_route(scope, index, verb, args);
            }
            (Fiber3, "RouteChain") => {
                let Some(path) = text(0) else {
                    return Value::Unknown;
                };
                let child = self.graph.router(kind);
                self.graph
                    .attach(id, child, Some(String::new()), scope.file.ident(verb));
                self.graph.routers[child].chain_path = Some(path);
                return Value::Router(child);
            }
            (Fiber | Fiber3, "Name") => return Value::Router(id),
            (Gin | Echo | Fiber | Fiber3, "Group") | (Chi, "With") => {
                let (prefix, handlers) = if kind == Chi {
                    (Some(String::new()), args)
                } else {
                    (text(0), args.get(1..).unwrap_or_default())
                };
                let child = self.graph.router(kind);
                self.graph.attach(id, child, prefix, scope.file.ident(verb));
                self.graph.routers[child].echo_engine = false;
                self.graph.routers[child].middleware = self.middleware(scope, handlers);
                return Value::Router(child);
            }
            (Chi, "Route" | "Group") | (Fiber | Fiber3, "Route") => {
                let (prefix, index) = if name == "Group" {
                    (Some(String::new()), 0)
                } else {
                    (text(0), 1)
                };
                let Some(callback) = args.get(index) else {
                    return Value::Unknown;
                };
                if let Expr::FuncLit(lit) = callback {
                    let child = self.graph.router(kind);
                    self.graph.attach(id, child, prefix, scope.file.ident(verb));
                    let mut nested = scope.clone();
                    if let Some(param) = lit.typ.params.list.first().and_then(|f| f.name.first()) {
                        nested.vars.insert(param.name.clone(), Value::Router(child));
                    }
                    self.block(&mut nested, &lit.body.list);
                    return Value::Router(child);
                }
                if let Some(f) = scope.function(self.code, callback)
                    && let Some(first) = f.decl.typ.params.list.first()
                    && f.file.ty(&first.typ).as_deref().and_then(router_type) == Some(kind)
                {
                    let child = self.graph.router(kind);
                    self.graph.attach(id, child, prefix, scope.file.ident(verb));
                    self.function(
                        f,
                        Some(Invocation {
                            site: scope.file.location(callback.pos(), 0),
                            args: vec![Some(Value::Router(child))],
                        }),
                    );
                    return Value::Router(child);
                }
                return Value::Unknown;
            }
            (Chi | Fiber, "Mount") => {
                let prefix = text(0);
                if let Some(arg) = args.get(1)
                    && let Some(child) = self.eval(scope, arg).router()
                {
                    self.graph.attach(id, child, prefix, scope.file.ident(verb));
                }
                return Value::Unknown;
            }
            (Gin | Chi | Fiber | Fiber3 | Echo | Gorilla, "Use") | (Echo, "Pre") => {
                let path = text(0);
                let paths: Vec<String> = match args.first() {
                    Some(Expr::CompositeLit(paths)) if matches!(kind, Fiber | Fiber3) => paths
                        .val
                        .values
                        .iter()
                        .take(32)
                        .filter_map(|item| match &item.val {
                            Element::Expr(e) => scope.text(self.code, e),
                            _ => None,
                        })
                        .collect(),
                    _ if matches!(kind, Fiber | Fiber3) => path.into_iter().collect(),
                    _ => vec![],
                };
                if kind == Fiber3
                    && matches!(args.len(), 1 | 2)
                    && let Some(child) = self.eval(scope, args.last().unwrap()).router()
                {
                    if paths.is_empty() {
                        self.graph.attach(
                            id,
                            child,
                            (args.len() == 1).then(String::new),
                            scope.file.ident(verb),
                        );
                    } else {
                        for path in paths {
                            self.graph
                                .attach(id, child, Some(path), scope.file.ident(verb));
                        }
                    }
                    return Value::Router(id);
                }
                let handlers = if paths.is_empty() { args } else { &args[1..] };
                let mut middleware = self.middleware(scope, handlers);
                if !paths.is_empty() {
                    let layer = Layer::FiberPaths(paths.into());
                    for m in &mut middleware {
                        m.layer = layer.clone();
                    }
                } else if kind == Chi {
                    for (m, expr) in middleware.iter_mut().zip(handlers) {
                        if let Expr::Selector(s) = expr
                            && s.sel.name == "GetHead"
                            && matches!(
                                scope.import(&s.x),
                                Some(
                                    "github.com/go-chi/chi/v5/middleware"
                                        | "github.com/go-chi/chi/middleware"
                                )
                            )
                        {
                            m.layer = Layer::ChiGetHead;
                        }
                    }
                }
                let router = &mut self.graph.routers[id];
                let list = if name == "Pre" {
                    &mut router.pre
                } else if router.echo_engine || kind == Gorilla {
                    &mut router.global
                } else {
                    &mut router.middleware
                };
                list.extend(middleware.into_iter().take(32 - list.len()));
                return Value::Router(id);
            }
            (Http, "Handle" | "HandleFunc") => {
                self.http(scope, id, verb, args);
                return Value::Unknown;
            }
            _ => {}
        }
        let (methods, index) = match (kind, name) {
            (Gin, "Handle") | (Chi, "Method" | "MethodFunc") | (Echo | Fiber, "Add") => {
                let Some(method) = text(0) else {
                    return Value::Unknown;
                };
                (vec![Some(method)], 1)
            }
            (Gin | Echo, "Match") | (Fiber3, "Add") => {
                let Some(Expr::CompositeLit(lit)) = args.first() else {
                    return Value::Unknown;
                };
                let methods = lit
                    .val
                    .values
                    .iter()
                    .take(32)
                    .filter_map(|item| match &item.val {
                        Element::Expr(e) => scope.text(self.code, e).map(Some),
                        _ => None,
                    })
                    .collect();
                (methods, 1)
            }
            (Gin | Echo, "Any") | (Chi, "Handle" | "HandleFunc") | (Fiber | Fiber3, "All") => {
                (vec![None], 0)
            }
            (
                Gin | Echo,
                "GET" | "POST" | "PUT" | "PATCH" | "DELETE" | "OPTIONS" | "HEAD" | "CONNECT"
                | "TRACE",
            )
            | (
                Chi | Fiber | Fiber3,
                "Get" | "Post" | "Put" | "Patch" | "Delete" | "Options" | "Head" | "Connect"
                | "Trace",
            )
            | (Fiber3, "Query") => (vec![Some(name.to_ascii_uppercase())], 0),
            _ => return Value::Unknown,
        };
        let (path, handlers) = if let Some(fixed) = &self.graph.routers[id].chain_path {
            let Some(handlers) = args.get(index..) else {
                return Value::Unknown;
            };
            (fixed.clone(), handlers)
        } else {
            let Some(path) = text(index) else {
                return Value::Unknown;
            };
            (path, &args[index + 1..])
        };
        if kind == Chi && !path.starts_with('/') {
            return Value::Unknown;
        }
        let Some((handler, middleware)) = (match kind {
            Gin | Fiber | Fiber3 => handlers.split_last(),
            _ => handlers.split_first(),
        }) else {
            return Value::Unknown;
        };
        let handler = scope.target(self.code, handler);
        let mut chain = self.graph.routers[id].middleware.clone();
        chain.extend(self.middleware(scope, middleware));
        for method in methods {
            self.graph.routers[id].registrations.push(Registration {
                method,
                options: Options {
                    implicit_head: kind == Fiber3 || (kind == Fiber && name == "Get"),
                    ..Options::default()
                },
                path: path.clone(),
                host: None,
                location: scope.file.ident(verb),
                calls: self.graph.calls.clone(),
                handler: handler.clone(),
                fallback: None,
                middleware: chain.clone(),
            });
        }
        if matches!(kind, Gin | Fiber | Fiber3) {
            Value::Router(id)
        } else {
            Value::Unknown
        }
    }

    fn http(&mut self, scope: &mut Scope<'a>, id: usize, verb: &ast::Ident, args: &'a [Expr]) {
        let [pattern, handler] = args else { return };
        let raw = scope
            .text(self.code, pattern)
            .as_deref()
            .and_then(HttpPattern::parse);
        let (handler, middleware) = self.http_chain(scope, handler);
        let stripped = if let Expr::Call(call) = handler
            && let Expr::Selector(s) = &*call.func
            && s.sel.name == "StripPrefix"
            && scope.import(&s.x) == Some("net/http")
            && let [prefix, inner] = call.args.as_slice()
        {
            Some((prefix, inner))
        } else {
            None
        };
        // A factory call builds a distinct mux even when checking only its
        // local registrations. In that mode, leave both routers as roots.
        if verb.name == "Handle"
            && let Some(child) = self
                .eval(scope, stripped.map_or(handler, |(_, inner)| inner))
                .router()
            && self.mode == Mode::Routes
        {
            let subtree = raw
                .as_ref()
                .filter(|r| r.path.ends_with('/') && !r.path.contains('{'));
            if stripped.is_some() || subtree.is_some() {
                let prefix = match stripped {
                    Some((prefix, _)) => scope.text(self.code, prefix).filter(|p| {
                        subtree.is_some_and(|r| {
                            r.path.trim_end_matches('/') == p.trim_end_matches('/')
                        })
                    }),
                    None => Some(String::new()),
                };
                self.graph
                    .mount(id, child, prefix, raw, middleware, scope.file.ident(verb));
                return;
            }
            // The outer pattern could not be statically combined with the
            // subrouter. Keep the dispatch point only when known.
            self.graph.attach(id, child, None, scope.file.ident(verb));
        }
        let Some(raw) = raw else { return };
        self.graph.routers[id].registrations.push(Registration {
            method: raw.method,
            options: Options {
                implicit_head: true,
                ..Options::default()
            },
            path: raw.path,
            host: raw.host,
            location: scope.file.ident(verb),
            calls: self.graph.calls.clone(),
            handler: scope.http_handler(self.code, handler),
            fallback: None,
            middleware,
        });
    }

    // Unwrap only project functions declared as http.Handler → http.Handler
    // (or HandlerFunc), so arbitrary handler factories stay opaque.
    fn http_chain(&self, scope: &Scope<'a>, mut expr: &'a Expr) -> (&'a Expr, Vec<Target<'a>>) {
        let mut chain = Vec::new();
        while let Expr::Call(call) = expr {
            let [inner] = call.args.as_slice() else { break };
            let Some(f) = scope.function(self.code, &call.func) else {
                break;
            };
            let [param] = f.decl.typ.params.list.as_slice() else {
                break;
            };
            let is_handler = |t: Option<String>| {
                matches!(
                    t.as_deref(),
                    Some("net/http::Handler" | "net/http::HandlerFunc")
                )
            };
            if !is_handler(f.file.ty(&param.typ))
                || !is_handler(f.result_type())
                || chain.len() >= 32
            {
                break;
            }
            chain.push(scope.target(self.code, &call.func));
            expr = inner;
        }
        (expr, chain)
    }
}
