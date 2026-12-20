mod calls;

use crate::{
    pattern::Framework,
    source::{Code, File, Function, unquote},
};
use gosyn::{
    ast::{Expression as Expr, FieldList, FuncLit, Ident},
    token::{LitKind, Operator},
};
use openidea_plugin::Location;
use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

#[derive(Clone, Default)]
pub enum Value<'a> {
    Router(usize),
    GorillaRoute(usize),
    Object(String),
    Callable(String),
    Handler(Rc<Target<'a>>),
    MethodMap {
        entries: Rc<[MethodEntry<'a>]>,
        issue: Option<Rc<Location>>,
    },
    Text(String),
    #[default]
    Unknown,
}

pub struct MethodEntry<'a> {
    pub method: String,
    pub site: Location,
    pub handler: Rc<Target<'a>>,
    pub middleware: Vec<Target<'a>>,
}

impl Value<'_> {
    pub fn router(&self) -> Option<usize> {
        if let Self::Router(id) = self {
            Some(*id)
        } else {
            None
        }
    }
}

#[derive(Clone)]
pub enum Layer {
    Always,
    ChiGetHead,
    FiberPaths(Rc<[String]>),
}

#[derive(Clone)]
pub struct Target<'a> {
    pub label: String,
    pub location: Option<Location>,
    pub layer: Layer,
    reference: (&'a File, &'a Expr),
    use_site: Option<(&'a File, &'a Expr)>,
    function: Option<Function<'a>>,
    inline: Option<(&'a FuncLit, Rc<Scope<'a>>)>,
}

pub fn label(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Ident(id) => Some(id.name.clone()),
        Expr::Selector(s) => Some(format!("{}.{}", label(&s.x)?, s.sel.name)),
        Expr::Call(c) => Some(format!("{}()", label(&c.func)?)),
        Expr::Paren(p) => label(&p.expr),
        Expr::FuncLit(_) => Some("inline function".into()),
        _ => None,
    }
}

#[derive(Clone)]
pub struct Scope<'a> {
    pub file: &'a File,
    pub vars: BTreeMap<String, Value<'a>>,
    assigned: BTreeSet<String>,
}

impl<'a> Scope<'a> {
    pub fn new(file: &'a File) -> Self {
        Self {
            file,
            vars: BTreeMap::new(),
            assigned: BTreeSet::new(),
        }
    }

    pub fn nested(&self) -> Self {
        Self {
            vars: self.vars.clone(),
            ..Self::new(self.file)
        }
    }

    pub fn assign(&mut self, name: String, value: Value<'a>, op: Operator) {
        if op != Operator::Define {
            self.assigned.insert(name.clone());
        }
        self.vars.insert(name, value);
    }

    // A branch can reassign an outer binding. Never keep following the old
    // handler, router or path after that branch. A local := only shadows it.
    pub fn merge_branch(&mut self, branch: Self) {
        for name in branch.assigned {
            if let Some(value) = self.vars.get_mut(&name) {
                *value = Value::Unknown;
                self.assigned.insert(name);
            }
        }
    }

    pub fn local_handler(&self, code: &Code<'a>, id: &Ident, expr: &'a Expr) -> Option<Value<'a>> {
        let literal = match expr {
            Expr::FuncLit(_) => expr,
            Expr::Call(c) if matches!(&*c.func, Expr::Selector(s) if self.import(&s.x) == Some("net/http") && s.sel.name == "HandlerFunc") =>
            {
                let [lit @ Expr::FuncLit(_)] = c.args.as_slice() else {
                    return None;
                };
                lit
            }
            _ => return None,
        };
        let mut target = self.target(code, literal);
        if id.name.len() <= 512 {
            target.label = id.name.clone();
        }
        target.location = Some(self.file.ident(id));
        Some(Value::Handler(Rc::new(target)))
    }

    pub fn bind_types(&mut self, f: Function) {
        if let Some(recv) = &f.decl.recv {
            self.bind_fields(recv);
        }
        self.bind_fields(&f.decl.typ.params);
        self.bind_fields(&f.decl.typ.result);
    }

    // Only carry known strings and concrete callbacks across a router
    // helper call. An arbitrary interface argument has no known method set.
    pub fn argument(
        &self,
        code: &Code<'a>,
        file: &File,
        typ: &Expr,
        arg: &'a Expr,
    ) -> Option<Value<'a>> {
        if matches!(typ, Expr::Ident(id) if id.name == "string") {
            return self.text(code, arg).map(Value::Text);
        }
        let target = if matches!(typ, Expr::TypeFunction(_)) {
            self.target(code, arg)
        } else {
            let ty = file.ty(typ)?;
            let (pkg, name) = ty.rsplit_once("::")?;
            Framework::package(pkg)?;
            match name {
                "Handler" if pkg == "net/http" => self.http_handler(code, arg),
                "Handler" | "HandlerFunc" | "MiddlewareFunc" => self.target(code, arg),
                _ => return None,
            }
        };
        target.location.as_ref()?;
        Some(Value::Handler(Rc::new(target)))
    }

    fn bind_fields(&mut self, fields: &FieldList) {
        for field in &fields.list {
            let value = self
                .file
                .ty(&field.typ)
                .map(Value::Object)
                .unwrap_or_default();
            for id in &field.name {
                self.vars.insert(id.name.clone(), value.clone());
            }
        }
    }

    pub fn import(&self, x: &Expr) -> Option<&str> {
        let Expr::Ident(id) = x else { return None };
        if self.vars.contains_key(&id.name) {
            return None;
        }
        self.file.imports.get(&id.name).map(String::as_str)
    }

    pub fn object(&self, code: &Code<'a>, expr: &Expr) -> Option<String> {
        match expr {
            Expr::Ident(id) => match self.vars.get(&id.name)? {
                Value::Object(ty) => Some(ty.clone()),
                _ => None,
            },
            Expr::Selector(s) => {
                let ty = self.object(code, &s.x)?;
                code.fields.get(&format!("{ty}::{}", s.sel.name))?.clone()
            }
            Expr::Operation(o) if o.op == Operator::And && o.y.is_none() => self.object(code, &o.x),
            Expr::CompositeLit(l) => self.file.ty(&l.typ),
            Expr::Paren(p) => self.object(code, &p.expr),
            Expr::Call(c) => self.function(code, &c.func)?.result_type(),
            _ => None,
        }
    }

    pub fn callable(&self, code: &Code, expr: &Expr) -> Option<String> {
        let key = match expr {
            Expr::Ident(id) => match self.vars.get(&id.name) {
                Some(Value::Callable(key)) => return Some(key.clone()),
                Some(_) => return None,
                None => format!("{}::{}", self.file.package, id.name),
            },
            Expr::Selector(s) => {
                let owner = self
                    .import(&s.x)
                    .map(str::to_owned)
                    .or_else(|| self.object(code, &s.x))?;
                format!("{owner}::{}", s.sel.name)
            }
            Expr::Paren(p) => return self.callable(code, &p.expr),
            Expr::Index(i) => return self.instantiation(code, &i.left),
            Expr::IndexList(i) => return self.instantiation(code, &i.left),
            _ => return None,
        };
        code.functions.get(&key)?.as_ref().map(|_| key)
    }

    fn instantiation(&self, code: &Code, base: &Expr) -> Option<String> {
        let key = self.callable(code, base)?;
        let f = code.functions.get(&key)?.as_ref()?;
        (!f.decl.typ.typ_params.list.is_empty()).then_some(key)
    }

    fn bound(&self, expr: &Expr) -> Option<&Target<'a>> {
        let Expr::Ident(id) = expr else { return None };
        let Value::Handler(target) = self.vars.get(&id.name)? else {
            return None;
        };
        Some(target)
    }

    pub fn function(&self, code: &Code<'a>, expr: &Expr) -> Option<Function<'a>> {
        if let Some(target) = self.bound(expr) {
            return target.function;
        }
        *code.functions.get(&self.callable(code, expr)?)?
    }

    // A name alone is insufficient evidence for a method. Resolve only a unique
    // declaration on a known type, in this package, or via a resolved import.
    pub fn target(&self, code: &Code<'a>, expr: &'a Expr) -> Target<'a> {
        if let Some(target) = self.bound(expr) {
            let mut used = target.clone();
            used.use_site = Some((self.file, expr));
            return used;
        }
        if let Expr::Call(call) = expr
            && let Expr::Selector(s) = &*call.func
            && self.import(&s.x) == Some("net/http")
            && s.sel.name == "HandlerFunc"
            && let [arg] = call.args.as_slice()
        {
            return self.target(code, arg);
        }
        let function = self.function(code, expr);
        let mut inline = None;
        let location = match expr {
            Expr::FuncLit(lit) => {
                // Remember shadowed names as well as receiver types. Keep a
                // single, bounded context even when a group is mounted twice.
                if self.vars.len() <= 96 {
                    let mut captured = Scope::new(self.file);
                    for (name, value) in &self.vars {
                        let binding = match value {
                            Value::Handler(t) if t.function.is_some() => value.clone(),
                            Value::Object(_) | Value::Callable(_) => value.clone(),
                            _ => Value::Unknown,
                        };
                        captured.vars.insert(name.clone(), binding);
                    }
                    captured.bind_fields(&lit.typ.params);
                    captured.bind_fields(&lit.typ.result);
                    inline = Some((lit, Rc::new(captured)));
                }
                Some(self.file.location(lit.typ.pos, 4))
            }
            _ => function.map(|f| f.file.ident(&f.decl.name)),
        };
        let label = label(expr)
            .or_else(|| function.map(|f| f.decl.name.name.clone()))
            .filter(|s| s.len() <= 512)
            .unwrap_or_else(|| "handler expression".into());
        Target {
            label,
            location,
            layer: Layer::Always,
            reference: (self.file, expr),
            use_site: None,
            function,
            inline,
        }
    }

    pub fn http_handler(&self, code: &Code<'a>, expr: &'a Expr) -> Target<'a> {
        let mut target = self.target(code, expr);
        if target.location.is_none()
            && let Some(ty) = self.object(code, expr)
            && let Some(Some(f)) = code.functions.get(&format!("{ty}::ServeHTTP"))
        {
            let name = ty.rsplit("::").next().unwrap_or(&ty);
            target.label = if name.len() <= 512 {
                format!("{name}.ServeHTTP")
            } else {
                "ServeHTTP".into()
            };
            target.location = Some(f.file.ident(&f.decl.name));
            target.function = Some(*f);
        }
        target
    }

    pub fn text(&self, code: &Code, expr: &Expr) -> Option<String> {
        self.string_expr(code, expr, &mut 80)
    }

    fn string_expr(&self, code: &Code, expr: &Expr, fuel: &mut usize) -> Option<String> {
        *fuel = fuel.checked_sub(1)?;
        let key = match expr {
            Expr::BasicLit(lit) if lit.kind == LitKind::String => {
                return unquote(&lit.value).filter(|s| s.len() <= 8192);
            }
            Expr::Paren(p) => return self.string_expr(code, &p.expr, fuel),
            Expr::Operation(o) if o.op == Operator::Add => {
                let mut a = self.string_expr(code, &o.x, fuel)?;
                let b = self.string_expr(code, o.y.as_deref()?, fuel)?;
                if a.len() + b.len() > 8192 {
                    return None;
                }
                a.push_str(&b);
                return Some(a);
            }
            Expr::Ident(id) => match self.vars.get(&id.name) {
                Some(Value::Text(s)) => return Some(s.clone()),
                Some(_) => return None,
                None => format!("{}::{}", self.file.package, id.name),
            },
            Expr::Selector(s) => {
                let pkg = self.import(&s.x)?;
                if pkg == "net/http" {
                    let method = s.sel.name.strip_prefix("Method")?;
                    return matches!(
                        method,
                        "Get"
                            | "Post"
                            | "Put"
                            | "Patch"
                            | "Delete"
                            | "Head"
                            | "Connect"
                            | "Options"
                            | "Trace"
                    )
                    .then(|| method.to_ascii_uppercase());
                }
                format!("{pkg}::{}", s.sel.name)
            }
            _ => return None,
        };
        let (file, value) = (*code.constants.get(&key)?)?;
        Scope::new(file).string_expr(code, value, fuel)
    }
}
