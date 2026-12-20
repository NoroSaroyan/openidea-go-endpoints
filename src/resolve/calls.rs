//! Follow concrete project calls without executing the program or guessing
//! which implementation an interface, callback or map entry might select.
use super::{Code, Expr, Function, Location, Scope, Target, Value, label};
use gosyn::ast::{Call, DeclStmt, FieldList, Statement};
use std::collections::BTreeSet;

const MAX_STEPS: usize = 1024;
const MAX_CALLS: usize = 32;

#[derive(Default)]
pub struct Calls {
    pub list: Vec<(String, Location)>,
    pub selected: Option<Location>,
    pub limited: bool,
}

impl<'a> Target<'a> {
    pub fn body(&self) -> Option<(Scope<'a>, &'a FieldList, &'a [Statement])> {
        if let Some(f) = self.function {
            let body = f.decl.body.as_ref()?;
            let mut scope = Scope::new(f.file);
            scope.bind_types(f);
            return Some((scope, &f.decl.typ.params, &body.list));
        }
        let (lit, scope) = self.inline.as_ref()?;
        Some((scope.as_ref().clone(), &lit.typ.params, &lit.body.list))
    }

    pub fn inline_at(&self, at: &Location) -> Option<&Location> {
        let (lit, scope) = self.inline.as_ref()?;
        let loc = self.location.as_ref()?;
        (loc.path == at.path
            && loc.range.start <= at.range.start
            && at.range.end <= scope.file.position(lit.body.pos.1 + 1))
        .then_some(loc)
    }

    pub fn referenced_at(&self, at: &Location) -> bool {
        let (file, expr) = self.reference;
        file.selected_name(expr, at)
            || self
                .use_site
                .is_some_and(|(file, expr)| file.selected_name(expr, at))
    }

    pub fn calls_at(&self, code: &Code<'a>, selection: Option<&Location>) -> Calls {
        let mut budget = MAX_STEPS;
        self.calls_with_budget(code, selection, &mut budget)
    }

    pub fn calls_with_budget(
        &self,
        code: &Code<'a>,
        selection: Option<&Location>,
        budget: &mut usize,
    ) -> Calls {
        let available = MAX_STEPS.min(*budget);
        let mut walk = Walk {
            code,
            selection,
            remaining: available,
            seen: BTreeSet::new(),
            direct: vec![],
            calls: Calls::default(),
        };
        if let Some((mut scope, _, body)) = self.body() {
            if let Some(handler) = self.function {
                walk.seen
                    .insert((&handler.file.path, handler.decl.name.pos));
            }
            walk.block(&mut scope, body, None);
        } else if self.location.is_some() {
            // A declaration has no body or a closure exceeded the capture budget.
            walk.calls.limited = true;
        }
        // Explore direct calls first. A function first seen two hops away
        // might also be called directly, making its own calls reachable.
        for (f, name) in std::mem::take(&mut walk.direct) {
            walk.function(f, Some(&name));
        }
        *budget -= available - walk.remaining;
        walk.calls
    }

    pub fn declaration(&self) -> Option<&str> {
        self.function.map(|f| f.decl.name.name.as_str())
    }

    // The same closure declaration can capture different callbacks when a
    // router helper is called twice. Mounts of one closure share its scope.
    pub fn inline_context(&self) -> Option<*const Scope<'a>> {
        self.inline
            .as_ref()
            .map(|(_, scope)| std::rc::Rc::as_ptr(scope))
    }
}

struct Walk<'code, 'a> {
    code: &'code Code<'a>,
    selection: Option<&'code Location>,
    remaining: usize,
    seen: BTreeSet<(&'a str, usize)>,
    direct: Vec<(Function<'a>, String)>,
    calls: Calls,
}

impl<'a> Walk<'_, 'a> {
    fn step(&mut self) -> bool {
        if self.remaining == 0 || self.calls.list.len() >= MAX_CALLS {
            self.calls.limited = true;
            return false;
        }
        self.remaining -= 1;
        true
    }

    fn function(&mut self, f: Function<'a>, via: Option<&str>) {
        if let Some(body) = &f.decl.body {
            let mut scope = Scope::new(f.file);
            scope.bind_types(f);
            self.block(&mut scope, &body.list, via);
        }
    }

    fn call(&mut self, scope: &Scope<'a>, call: &Call, via: Option<&str>) {
        let function = scope.function(self.code, &call.func);
        // Check before deduplication: the cursor may be on a later call to
        // the same function or on a callback passed to a shared helper.
        if let Some(f) = function
            && self.selection.is_some_and(|at| {
                scope.file.selected_name(&call.func, at)
                    || scope.bound(&call.func).is_some_and(|t| t.referenced_at(at))
            })
        {
            self.calls.selected = Some(f.file.ident(&f.decl.name));
        }
        if let Some(f) = function
            && self.seen.insert((&f.file.path, f.decl.name.pos))
        {
            let name = scope
                .bound(&call.func)
                .map(|target| target.label.clone())
                .or_else(|| label(&call.func))
                .unwrap_or_else(|| f.decl.name.name.clone());
            let title = via.map_or_else(|| name.clone(), |parent| format!("{parent} → {name}"));
            self.calls.list.push((title, f.file.ident(&f.decl.name)));
            if via.is_none() {
                self.direct.push((f, name));
            }
        }
        for arg in &call.args {
            self.expr(scope, arg, via);
        }
    }

    fn expr(&mut self, scope: &Scope<'a>, expr: &Expr, via: Option<&str>) {
        if !self.step() {
            return;
        }
        match expr {
            Expr::Call(c) => self.call(scope, c, via),
            Expr::Paren(p) => self.expr(scope, &p.expr, via),
            Expr::Operation(o) => {
                self.expr(scope, &o.x, via);
                if let Some(y) = &o.y {
                    self.expr(scope, y, via);
                }
            }
            _ => {}
        }
    }

    fn block(&mut self, scope: &mut Scope<'a>, statements: &[Statement], via: Option<&str>) {
        use Statement::*;
        for stmt in statements {
            if !self.step() {
                return;
            }
            match stmt {
                Expr(e) => self.expr(scope, &e.expr, via),
                Go(g) => self.call(scope, &g.call, via),
                Defer(d) => self.call(scope, &d.call, via),
                Return(r) => {
                    for expr in &r.ret {
                        self.expr(scope, expr, via);
                    }
                }
                Declaration(DeclStmt::Variable(vars)) => {
                    for spec in &vars.specs {
                        for expr in &spec.values {
                            self.expr(scope, expr, via);
                        }
                        for (i, id) in spec.name.iter().enumerate() {
                            let ty = spec
                                .typ
                                .as_ref()
                                .and_then(|t| scope.file.ty(t))
                                .or_else(|| scope.object(self.code, spec.values.get(i)?));
                            scope
                                .vars
                                .insert(id.name.clone(), ty.map(Value::Object).unwrap_or_default());
                        }
                    }
                }
                Assign(a) => {
                    for expr in &a.right {
                        self.expr(scope, expr, via);
                    }
                    let values: Vec<_> = a
                        .right
                        .iter()
                        .map(|e| {
                            scope
                                .object(self.code, e)
                                .map(Value::Object)
                                .or_else(|| scope.callable(self.code, e).map(Value::Callable))
                                .unwrap_or_default()
                        })
                        .collect();
                    for (i, left) in a.left.iter().enumerate() {
                        if let gosyn::ast::Expression::Ident(id) = left {
                            scope.assign(
                                id.name.clone(),
                                values.get(i).cloned().unwrap_or_default(),
                                a.op,
                            );
                        }
                    }
                }
                Block(b) => {
                    let mut nested = scope.nested();
                    self.block(&mut nested, &b.list, via);
                    scope.merge_branch(nested);
                }
                If(s) => {
                    let mut branch = scope.nested();
                    if let Some(init) = s.init.as_deref() {
                        self.block(&mut branch, std::slice::from_ref(init), via);
                    }
                    self.expr(&branch, &s.cond, via);
                    let mut then = branch.nested();
                    self.block(&mut then, &s.body.list, via);
                    if let Some(other) = s.else_.as_deref() {
                        self.block(&mut branch, std::slice::from_ref(other), via);
                    }
                    scope.merge_branch(then);
                    scope.merge_branch(branch);
                }
                Switch(s) => {
                    let mut branch = scope.nested();
                    if let Some(init) = s.init.as_deref() {
                        self.block(&mut branch, std::slice::from_ref(init), via);
                    }
                    if let Some(tag) = &s.tag {
                        self.expr(&branch, tag, via);
                    }
                    for case in &s.block.body {
                        for expr in &case.list {
                            self.expr(&branch, expr, via);
                        }
                        let mut arm = branch.nested();
                        self.block(&mut arm, &case.body, via);
                        scope.merge_branch(arm);
                    }
                    scope.merge_branch(branch);
                }
                Range(s) => {
                    self.expr(scope, &s.expr, via);
                    let mut body = scope.nested();
                    for name in s.key.iter().chain(&s.value) {
                        if let gosyn::ast::Expression::Ident(id) = name {
                            body.vars.insert(id.name.clone(), Value::Unknown);
                        }
                    }
                    self.block(&mut body, &s.body.list, via);
                    scope.merge_branch(body);
                }
                For(s) => {
                    let mut body = scope.nested();
                    for part in [&s.init, &s.cond, &s.post].into_iter().flatten() {
                        self.block(&mut body, std::slice::from_ref(part.as_ref()), via);
                    }
                    self.block(&mut body, &s.body.list, via);
                    scope.merge_branch(body);
                }
                _ => {}
            }
        }
    }
}
