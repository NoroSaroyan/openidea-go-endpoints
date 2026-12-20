//! A literal map binds the HTTP method and handler together at the caller.
//! Never expand arbitrary loops or infer behavior from a helper's name.
use super::{Analyzer, Expr, Gorilla, Rc, Scope, Target, Value, valid_method};
use crate::{
    resolve::MethodEntry,
    source::{Code, File},
};
use gosyn::{
    ast::{Call, Element, FieldList, MapType, RangeStmt, Selector, Statement},
    token::Operator,
};

const MAX_ENTRIES: usize = 32;

pub(in crate::analyze) fn handler_map(file: &File, typ: &MapType) -> bool {
    named(&typ.key, "string")
        && matches!(typ.val.as_ref(), Expr::Selector(_))
        && matches!(
            file.ty(&typ.val).as_deref(),
            Some("net/http::HandlerFunc" | "net/http::Handler")
        )
}

fn named(expr: &Expr, name: &str) -> bool {
    matches!(expr, Expr::Ident(id) if id.name == name)
}

fn selector(call: &Call) -> Option<&Selector> {
    let Expr::Selector(s) = &*call.func else {
        return None;
    };
    Some(s)
}

fn statement(stmt: &Statement) -> Option<&Call> {
    let Statement::Expr(s) = stmt else {
        return None;
    };
    let Expr::Call(c) = &s.expr else { return None };
    Some(c)
}

fn literal<'a>(scope: &Scope, expr: &'a Expr) -> Option<&'a [gosyn::ast::KeyedElement]> {
    let Expr::CompositeLit(lit) = expr else {
        return None;
    };
    let Expr::TypeMap(typ) = &*lit.typ else {
        return None;
    };
    handler_map(scope.file, typ).then_some(&lit.val.values)
}

// Keep a caret inside a handler expression tied to its own entry. An
// anonymous function's body is a separate context for reverse navigation.
fn handler_end(expr: &Expr) -> usize {
    match expr {
        Expr::Ident(id) => id.pos + id.name.chars().count(),
        Expr::Selector(s) => s.sel.pos + s.sel.name.chars().count(),
        Expr::Call(c) => c.pos.1 + 1,
        Expr::Index(i) => i.pos.1 + 1,
        Expr::IndexList(i) => i.pos.1 + 1,
        Expr::Paren(p) => p.pos.1 + 1,
        Expr::CompositeLit(lit) => lit.val.pos.1 + 1,
        Expr::Operation(o) if o.op == Operator::And && o.y.is_none() => handler_end(&o.x),
        _ => expr.pos(),
    }
}

impl<'a> Analyzer<'a> {
    // At edit time the imported helper is outside this document. Offer an
    // action for the typed router + path + handler map shape; a click still
    // requires the real loop, resolved import and full project scan.
    pub(in crate::analyze) fn method_lines(&mut self, scope: &Scope<'a>, call: &'a Call) {
        let [Expr::Ident(router), path, table] = call.args.as_slice() else {
            return;
        };
        let Some(items) = literal(scope, table) else {
            return;
        };
        if !scope
            .vars
            .get(&router.name)
            .and_then(Value::router)
            .is_some_and(|id| self.graph.routers[id].framework == Gorilla)
            || !scope
                .text(self.code, path)
                .is_some_and(|s| s.starts_with('/'))
        {
            return;
        }
        for item in items.iter().take(MAX_ENTRIES) {
            if let Some(Element::Expr(key)) = &item.key
                && scope
                    .text(self.code, key)
                    .is_some_and(|m| valid_method(&m.to_ascii_uppercase()))
            {
                self.editor_lines
                    .insert(scope.file.position(call.func.pos()).line);
                self.editor_lines
                    .insert(scope.file.position(key.pos()).line);
            }
        }
    }

    pub(in crate::analyze) fn method_map(
        &mut self,
        scope: &Scope<'a>,
        arg: &'a Expr,
    ) -> Option<Value<'a>> {
        let items = literal(scope, arg)?;
        let mut entries = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        let mut incomplete = items.len() > MAX_ENTRIES;
        for item in items.iter().take(MAX_ENTRIES) {
            let (Some(Element::Expr(key)), Element::Expr(handler)) = (&item.key, &item.val) else {
                incomplete = true;
                continue;
            };
            let Some(method) = scope
                .text(self.code, key)
                .map(|s| s.to_ascii_uppercase())
                .filter(|s| valid_method(s))
            else {
                incomplete = true;
                continue;
            };
            // Mux folds methods to uppercase. If two keys collide, Go map
            // iteration order cannot tell us which handler will run first.
            if !seen.insert(method.clone()) {
                incomplete = true;
            }
            let end = handler_end(handler);
            let (inner, middleware) = self.http_chain(scope, handler);
            entries.push(MethodEntry {
                method,
                site: scope
                    .file
                    .location(key.pos(), end.saturating_sub(key.pos())),
                handler: Rc::new(scope.http_handler(self.code, inner)),
                middleware,
            });
        }
        Some(Value::MethodMap {
            entries: entries.into(),
            issue: incomplete.then(|| Rc::new(scope.file.location(arg.pos(), 0))),
        })
    }

    // for method, h := range handlers { r.HandleFunc(path, h).Methods(method) }
    // Only the two range bindings vary. Reuse normal builder handling for
    // inherited method restrictions, host, encoded paths and middleware.
    pub(in crate::analyze) fn method_loop(
        &mut self,
        scope: &mut Scope<'a>,
        s: &'a RangeStmt,
        next: Option<&'a Statement>,
    ) -> bool {
        // A caller's literal only describes the first range. Even a loop we
        // cannot interpret can mutate the map or hand it to another function.
        let bound = if let Expr::Ident(id) = &s.expr
            && let Some(map @ Value::MethodMap { .. }) = scope.vars.get_mut(&id.name)
        {
            Some(std::mem::take(map))
        } else {
            None
        };
        let (Some(Expr::Ident(key)), Some(Expr::Ident(value)), Some((_, Operator::Define))) =
            (&s.key, &s.value, &s.op)
        else {
            return false;
        };
        let [Statement::Expr(body)] = s.body.list.as_slice() else {
            return false;
        };
        let Expr::Call(outer) = &body.expr else {
            return false;
        };
        let Some(methods) = selector(outer) else {
            return false;
        };
        let Expr::Call(inner) = &*methods.x else {
            return false;
        };
        let Some(handle) = selector(inner) else {
            return false;
        };
        let Expr::Ident(router) = &*handle.x else {
            return false;
        };
        let [path, handler] = inner.args.as_slice() else {
            return false;
        };
        let Some(id) = scope.vars.get(&router.name).and_then(Value::router) else {
            return false;
        };
        if self.graph.routers[id].framework != Gorilla
            || !matches!(handle.sel.name.as_str(), "Handle" | "HandleFunc")
            || methods.sel.name != "Methods"
            || !matches!(outer.args.as_slice(), [arg] if named(arg,&key.name))
            || !named(handler, &value.name)
            || key.name == "_"
            || value.name == "_"
            || key.name == router.name
            || value.name == router.name
        {
            return false;
        }
        if self.mode == crate::analyze::Mode::Editor {
            // The caller supplies the path and method map in another file.
            // Both builder steps can be recognized in the helper alone.
            for step in [&handle.sel, &methods.sel] {
                self.editor_lines.insert(scope.file.position(step.pos).line);
            }
        }
        let mut nested = scope.nested();
        nested.vars.insert(key.name.clone(), Value::Unknown);
        nested.vars.insert(value.name.clone(), Value::Unknown);
        let Some(pattern) = nested.text(self.code, path).filter(|s| s.starts_with('/')) else {
            return false;
        };
        let fallback = next
            .and_then(statement)
            .and_then(|call| fallback(self.code, scope, id, &pattern, call))
            .map(Rc::new);
        let Some(Value::MethodMap { entries, issue }) =
            bound.or_else(|| self.method_map(scope, &s.expr))
        else {
            // A dynamic table still has a recognizable 405 fallback. Never
            // report it as the application handler for every request.
            self.graph
                .incomplete_map
                .get_or_insert_with(|| scope.file.location(s.expr.pos(), 0));
            return fallback.is_some();
        };
        if let Some(issue) = issue {
            self.graph
                .incomplete_map
                .get_or_insert_with(|| (*issue).clone());
        }
        for entry in entries.iter() {
            // One short call can expand a long shared path many times.
            if self.gorilla.routes.len() >= 10_000 || self.remaining < pattern.len() {
                self.graph.partial = true;
                break;
            }
            self.remaining -= pattern.len();
            nested
                .vars
                .insert(key.name.clone(), Value::Text(entry.method.clone()));
            nested
                .vars
                .insert(value.name.clone(), Value::Handler(entry.handler.clone()));
            if let Value::GorillaRoute(i) = self.eval(&mut nested, &body.expr) {
                let builder = &mut self.gorilla.routes[i];
                builder.calls.push(Rc::new(std::mem::replace(
                    &mut builder.site,
                    entry.site.clone(),
                )));
                if let Some((_, chain)) = &mut builder.target {
                    chain.extend_from_slice(&entry.middleware);
                }
                builder.fallback = fallback.clone();
            }
        }
        fallback.is_some()
    }
}

// Keep ordinary method-less handlers, even when called MethodNotAllowed.
// Only fold the immediate same-router, same-path response into details when
// the handler unconditionally writes 405, directly or via a response helper.
fn fallback<'a>(
    code: &Code<'a>,
    scope: &Scope<'a>,
    router: usize,
    path: &str,
    call: &'a Call,
) -> Option<Target<'a>> {
    let site = selector(call)?;
    let Expr::Ident(id) = &*site.x else {
        return None;
    };
    let [pattern, handler] = call.args.as_slice() else {
        return None;
    };
    if !matches!(site.sel.name.as_str(), "HandleFunc" | "Handle")
        || scope.vars.get(&id.name)?.router()? != router
        || scope.text(code, pattern)? != path
    {
        return None;
    }
    let target = scope.http_handler(code, handler);
    let (local, params, body) = target.body()?;
    let [stmt] = body else { return None };
    let call = statement(stmt)?;
    let writer = param(local.file, params, 0, "net/http::ResponseWriter")?;
    let is_405 = |expr: &Expr| match expr {
        Expr::BasicLit(lit) => lit.value == "405",
        Expr::Selector(s) => {
            s.sel.name == "StatusMethodNotAllowed" && local.import(&s.x) == Some("net/http")
        }
        _ => false,
    };
    let writes = match (selector(call), call.args.as_slice()) {
        (Some(s), [status]) if s.sel.name == "WriteHeader" && named(&s.x, writer) => is_405(status),
        (Some(s), [w, _, status])
            if s.sel.name == "Error"
                && local.import(&s.x) == Some("net/http")
                && named(w, writer) =>
        {
            is_405(status)
        }
        _ => {
            let helper = local.function(code, &call.func)?;
            let params = &helper.decl.typ.params;
            let w = param(
                helper.file,
                params,
                call.args.iter().position(|a| named(a, writer))?,
                "net/http::ResponseWriter",
            )?;
            let status = param(
                helper.file,
                params,
                call.args.iter().position(is_405)?,
                "int",
            )?;
            let mut list = helper.decl.body.as_ref()?.list.iter();
            // Allow header setup before committing the response.
            let first = statement(list.next()?)?;
            let first_sel = selector(first)?;
            let send = if matches!(first_sel.sel.name.as_str(), "Set" | "Add")
                && let Expr::Call(headers) = &*first_sel.x
                && selector(headers)?.sel.name == "Header"
                && named(&selector(headers)?.x, w)
            {
                statement(list.next()?)?
            } else {
                first
            };
            let sel = selector(send)?;
            sel.sel.name == "WriteHeader"
                && named(&sel.x, w)
                && matches!(send.args.as_slice(),[arg] if named(arg,status))
        }
    };
    writes.then_some(target)
}

fn param<'a>(file: &File, params: &'a FieldList, index: usize, ty: &str) -> Option<&'a str> {
    let (field, id) = params
        .list
        .iter()
        .flat_map(|p| p.name.iter().map(move |id| (p, id)))
        .nth(index)?;
    let matches = if ty == "int" {
        named(&field.typ, ty)
    } else {
        file.ty(&field.typ).as_deref() == Some(ty)
    };
    matches.then_some(id.name.as_str())
}
