use regex_lite::RegexBuilder;
use std::borrow::Cow;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Framework {
    Http,
    Gin,
    Chi,
    Gorilla,
    Echo,
    Fiber,
    Fiber3,
}

impl Framework {
    pub fn name(self) -> &'static str {
        match self {
            Self::Http => "net/http",
            Self::Gin => "Gin",
            Self::Chi => "Chi",
            Self::Gorilla => "Gorilla Mux",
            Self::Echo => "Echo",
            Self::Fiber | Self::Fiber3 => "Fiber",
        }
    }

    pub fn package(path: &str) -> Option<Self> {
        Some(match path {
            "net/http" => Self::Http,
            "github.com/gin-gonic/gin" => Self::Gin,
            "github.com/go-chi/chi" | "github.com/go-chi/chi/v5" => Self::Chi,
            "github.com/gorilla/mux" => Self::Gorilla,
            "github.com/labstack/echo"
            | "github.com/labstack/echo/v4"
            | "github.com/labstack/echo/v5" => Self::Echo,
            "github.com/gofiber/fiber" | "github.com/gofiber/fiber/v2" => Self::Fiber,
            "github.com/gofiber/fiber/v3" => Self::Fiber3,
            _ => return None,
        })
    }
}

pub fn valid_method(s: &str) -> bool {
    !s.is_empty() && s.len() <= 32 && s.bytes().all(|b| b.is_ascii_uppercase() || b == b'-')
}

#[derive(Clone, Default)]
pub struct HttpPattern {
    pub method: Option<String>,
    pub host: Option<String>,
    pub path: String,
}

impl HttpPattern {
    pub fn parse(raw: &str) -> Option<Self> {
        let (method, target) = match raw.split_once([' ', '\t']) {
            Some((method, target)) if valid_method(method) => (
                Some(method.to_owned()),
                target.trim_start_matches([' ', '\t']),
            ),
            Some(_) => return None,
            None => (None, raw),
        };
        let (host, path) = target.split_at(target.find('/')?);
        if host.contains([':', '?', '#', '{', '}'])
            || host.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            return None;
        }
        Some(Self {
            method,
            host: (!host.is_empty()).then(|| host.to_owned()),
            path: path.to_owned(),
        })
    }

    // Both the parent ServeMux and its child must dispatch this request.
    pub fn restrict(
        &self,
        method: &Option<String>,
        host: &Option<String>,
        child_head: bool,
    ) -> Option<Self> {
        if self
            .host
            .as_ref()
            .zip(host.as_ref())
            .is_some_and(|(a, b)| a != b)
        {
            return None;
        }
        let method = match (self.method.as_deref(), method.as_deref()) {
            (None, m) | (m, None) => m,
            (Some(a), Some(b)) if a == b => Some(a),
            (Some("GET"), Some("HEAD")) => Some("HEAD"),
            (Some("HEAD"), Some("GET")) if child_head => Some("HEAD"),
            _ => return None,
        };
        Some(Self {
            method: method.map(str::to_owned),
            host: self.host.as_ref().or(host.as_ref()).cloned(),
            path: self.path.clone(),
        })
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Options {
    pub case_sensitive: bool,
    pub strict: bool,
    pub disable_head: bool,
    pub implicit_head: bool,
    pub chi_mount_root: bool,
    pub unescape: bool,
    pub raw_path: bool,
    pub escaped_path: bool,
    pub prefix: bool,
}

fn unreserved(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte)
}

// Decode path escapes once. A plus in a path is a literal plus. Fiber v3
// normally expands only unreserved bytes and uppercases the remaining escapes.
fn unescape(raw: &str, safe_only: bool) -> Option<Cow<'_, str>> {
    if !raw.contains('%') {
        return Some(Cow::Borrowed(raw));
    }
    let mut out = Vec::with_capacity(raw.len());
    let mut bytes = raw.bytes();
    while let Some(b) = bytes.next() {
        if b != b'%' {
            out.push(b);
            continue;
        }
        let (hi, lo) = (bytes.next()?, bytes.next()?);
        let value = (hi as char).to_digit(16)? * 16 + (lo as char).to_digit(16)?;
        if safe_only && !unreserved(value as u8) {
            out.extend([b'%', hi.to_ascii_uppercase(), lo.to_ascii_uppercase()]);
        } else {
            out.push(value as u8);
        }
    }
    String::from_utf8(out).ok().map(Cow::Owned)
}

// net/url populates RawPath only for a spelling other than the default
// encoding of Path. Chi and Echo prefer that spelling when it is present.
fn default_encoding(decoded: &str, original: &str) -> bool {
    const HEX: &[u8] = b"0123456789ABCDEF";
    let mut input = original.bytes();
    for b in decoded.bytes() {
        if unreserved(b) || b"$&+,/:;=@".contains(&b) {
            if input.next() != Some(b) {
                return false;
            }
        } else if input.next() != Some(b'%')
            || input.next() != Some(HEX[(b >> 4) as usize])
            || input.next() != Some(HEX[(b & 15) as usize])
        {
            return false;
        }
    }
    input.next().is_none()
}

/// The request is ephemeral. Keep credentials, query strings and fragments out of UI labels.
#[derive(Debug)]
pub struct Request<'a> {
    pub method: Option<String>,
    pub host: Option<&'a str>,
    pub path: &'a str,
    decoded: Cow<'a, str>,
    fiber_path: Cow<'a, str>,
    has_raw_path: bool,
}

impl<'a> Request<'a> {
    pub fn parse(line: &'a str) -> Option<Self> {
        if line.len() > 16 * 1024 || line.trim().contains(['\r', '\n', '\0']) {
            return None;
        }
        let mut words = line.split_whitespace();
        let first = words.next()?;
        let (method, target) = match words.next() {
            None => (None, first),
            Some(url) => {
                let method = first.to_ascii_uppercase();
                if !valid_method(&method)
                    || words.next().is_some_and(|v| {
                        !matches!(
                            v,
                            "HTTP/1.0" | "HTTP/1.1" | "HTTP/2" | "HTTP/2.0" | "HTTP/3" | "HTTP/3.0"
                        )
                    })
                    || words.next().is_some()
                {
                    return None;
                }
                (Some(method), url)
            }
        };
        let target = target.split(['?', '#']).next()?;
        let (host, path) = if target.starts_with('/') {
            (None, target)
        } else {
            let (scheme, address) = target.split_once("://")?;
            if !scheme.eq_ignore_ascii_case("https") && !scheme.eq_ignore_ascii_case("http") {
                return None;
            }
            let i = address.find('/').unwrap_or(address.len());
            let host = address[..i].rsplit('@').next()?;
            let host = host
                .rsplit_once(':')
                .filter(|(_, port)| port.parse::<u16>().is_ok())
                .map_or(host, |(name, _)| name);
            if host.is_empty() {
                return None;
            }
            (
                Some(host),
                if i == address.len() {
                    "/"
                } else {
                    &address[i..]
                },
            )
        };
        if path.len() > 8192 || path.chars().any(char::is_control) {
            return None;
        }
        let decoded = unescape(path, false)?;
        Some(Self {
            method,
            host,
            path,
            has_raw_path: !default_encoding(&decoded, path),
            decoded,
            fiber_path: unescape(path, true)?,
        })
    }
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Segment {
    Literal(String),
    Prefix(String),
    Constraint(String),
    Parameter,
    Optional,
    Rest { required: bool },
}

#[derive(Debug)]
pub struct Pattern {
    pub path: String,
    pub segments: Vec<Segment>,
    pub framework: Framework,
    pub original: Option<String>,
    options: Options,
}

impl Pattern {
    // Keep the IDE's {name} spelling separate from the router's matching semantics.
    pub fn parse(framework: Framework, raw: &str, options: Options) -> Option<Self> {
        use Framework::*;
        use Segment::*;
        if !raw.starts_with('/')
            || raw.len() > 8192
            || raw.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            return None;
        }
        let mut path = String::new();
        let mut segments = Vec::new();
        let mut http_names = std::collections::BTreeSet::new();
        let fiber = matches!(framework, Fiber | Fiber3);
        let body = if fiber && !options.strict {
            raw[1..].trim_end_matches('/')
        } else {
            &raw[1..]
        };
        let mut parts = body.split('/').peekable();
        while let Some(s) = parts.next() {
            let last = parts.peek().is_none();
            path.push('/');
            let (name, segment) = match framework {
                Http if last && s == "{$}" => (None, Literal(String::new())),
                Http if last && s.is_empty() => (None, Rest { required: false }),
                Http | Chi | Gorilla if s.starts_with('{') => {
                    let body = s.strip_prefix('{')?.strip_suffix('}')?;
                    if let Some(name) = body
                        .strip_suffix("...")
                        .filter(|_| framework == Http && last)
                    {
                        (Some(name), Rest { required: false })
                    } else if let Some((name, re)) =
                        body.split_once(':').filter(|_| framework != Http)
                    {
                        if re.is_empty() || re.len() > 256 {
                            return None;
                        }
                        if framework == Gorilla && last && matches!(re, ".*" | ".+") {
                            (
                                Some(name),
                                Rest {
                                    required: re == ".+",
                                },
                            )
                        } else {
                            (Some(name), Constraint(re.to_owned()))
                        }
                    } else {
                        (Some(body), Parameter)
                    }
                }
                Gin | Echo | Fiber | Fiber3 if s.starts_with(':') => {
                    let name = &s[1..];
                    if let Some(name) = name
                        .strip_suffix('?')
                        .filter(|_| last && matches!(framework, Fiber | Fiber3))
                    {
                        (Some(name), Optional)
                    } else {
                        (Some(name), Parameter)
                    }
                }
                Chi | Gin | Echo | Fiber | Fiber3 if last && s.starts_with('*') => (
                    Some(if s == "*" { "wildcard" } else { &s[1..] }),
                    Rest { required: false },
                ),
                Fiber | Fiber3 if last && s == "+" => (Some("wildcard"), Rest { required: true }),
                _ => {
                    if s.contains(['{', '}', '?', '#'])
                        || (framework != Http && s.contains('*'))
                        || (matches!(framework, Gin | Echo | Fiber | Fiber3) && s.contains(':'))
                    {
                        return None;
                    }
                    path.push_str(s);
                    let literal = if framework == Http {
                        let literal = unescape(s, false).unwrap_or(Cow::Borrowed(s));
                        // ServeMux uses the same terminal segment for {$} and %2F.
                        if last && literal == "/" {
                            String::new()
                        } else {
                            literal.into_owned()
                        }
                    } else if fiber && !options.case_sensitive {
                        s.to_ascii_lowercase()
                    } else {
                        s.to_owned()
                    };
                    if last && options.prefix {
                        (None, Prefix(literal))
                    } else {
                        (None, Literal(literal))
                    }
                }
            };
            if let Some(name) = name {
                if name.is_empty()
                    || !name
                        .chars()
                        .all(|c| c.is_alphanumeric() || c == '_' || c == '-')
                    || (framework == Http
                        && (name.contains('-')
                            || name.starts_with(char::is_numeric)
                            || !http_names.insert(name)))
                {
                    return None;
                }
                path.push('{');
                path.push_str(name);
                path.push('}');
            }
            segments.push(segment);
        }
        let original = (raw != path).then(|| raw.to_owned());
        (path.len() <= 8192).then_some(Self {
            path,
            segments,
            original,
            framework,
            options,
        })
    }

    pub fn matches_path(&self, req: &Request) -> bool {
        use Framework::*;
        use Segment::*;
        let fiber = matches!(self.framework, Fiber | Fiber3);
        let path = match self.framework {
            Gin | Gorilla if self.options.escaped_path => req.path,
            Gin if self.options.raw_path && req.has_raw_path => req.path,
            Gin | Gorilla => &req.decoded,
            Chi | Echo if !req.has_raw_path => &req.decoded,
            Fiber | Fiber3 if self.options.unescape => &req.decoded,
            Fiber3 => &req.fiber_path,
            _ => req.path,
        };
        let body = if fiber && !self.options.strict {
            path[1..].trim_end_matches('/')
        } else {
            &path[1..]
        };
        let mut parts = body.split('/');
        for segment in &self.segments {
            // ServeMux splits before unescaping: a%2Fb is one value, a/b is two.
            let decoded;
            let value = match parts.next() {
                Some(part) if self.framework == Http && part.contains('%') => {
                    let Some(v) = unescape(part, false) else {
                        return false;
                    };
                    decoded = v;
                    Some(decoded.as_ref())
                }
                other => other,
            };
            match segment {
                Prefix(s) => return value.is_some_and(|v| v.starts_with(s)),
                Literal(s) if value == Some(s.as_str()) => {}
                Literal(s) if self.framework == Http && s.is_empty() && value == Some("/") => {}
                Literal(s) if value.is_none() && s.is_empty() && self.options.chi_mount_root => {}
                Literal(s)
                    if fiber
                        && !self.options.case_sensitive
                        && value.is_some_and(|v| v.eq_ignore_ascii_case(s)) => {}
                Parameter
                    if value
                        .is_some_and(|v| !v.is_empty() && (self.framework != Http || v != "/")) => {
                }
                Optional => {}
                Rest { required } => {
                    return value.map_or(fiber && !required, |v| !required || !v.is_empty());
                }
                Constraint(pattern)
                    if value.is_some_and(|v| {
                        !v.is_empty()
                            && RegexBuilder::new(&format!(r"\A(?:{pattern})\z"))
                                .size_limit(64 * 1024)
                                .nest_limit(16)
                                .build()
                                .is_ok_and(|re| re.is_match(v))
                    }) => {}
                _ => return false,
            }
        }
        self.options.prefix || parts.next().is_none()
    }

    pub fn is_prefix(&self) -> bool {
        self.options.prefix
    }

    pub fn implicit_head(&self) -> bool {
        self.framework == Framework::Http || self.options.implicit_head
    }

    pub fn matches(&self, req: &Request, method: Option<&str>, host: Option<&str>) -> bool {
        if let (Some(wanted), Some(actual)) = (req.method.as_deref(), method)
            && wanted != actual
            && !(wanted == "HEAD" && actual == "GET" && self.implicit_head())
        {
            return false;
        }
        host.zip(req.host).is_none_or(|(a, b)| a == b) && self.matches_path(req)
    }
}

#[cfg(test)]
mod tests {
    use super::{Framework::*, *};

    #[test]
    fn concrete_request_with_host_and_method() {
        let p = Pattern::parse(Http, "/docs/{name}", Options::default()).unwrap();
        let req =
            Request::parse("head https://user@example.com:8000/docs/a%2Fb?key=123#bio HTTP/1.1")
                .unwrap();
        assert!(p.matches(&req, Some("GET"), Some("example.com")));
        assert!(
            !Pattern::parse(Gin, "/docs/:name", Options::default())
                .unwrap()
                .matches(&req, Some("GET"), None)
        );
        assert!(!p.matches(&req, None, Some("other.com")));
        assert!(p.matches(&Request::parse("/docs/x").unwrap(), Some("POST"), None));
        for s in [
            "",
            "GET",
            "GET foo",
            "GET https://",
            "GET /abc junk",
            "GET /abc HTTP/undefined",
            "GET /abc\nX-Secret: abc",
            "GET /abc%",
            "GET /abc%Gh",
            "GET /abc%2",
            "ftp://example.com",
        ] {
            assert!(Request::parse(s).is_none(), "{s}");
        }
    }

    #[test]
    fn normalize_and_match() {
        for (framework, raw, path, yes, no) in [
            (Http, "/a/{$}", "/a/", "/a/", "/a/b"),
            (Http, "/a/", "/a/", "/a/b/c", "/a"),
            (Http, "/a/{rest...}", "/a/{rest}", "/a/b/c", "/a"),
            (Chi, "/a/{id:[0-9]{2,3}}", "/a/{id}", "/a/23", "/a/2345"),
            (Gin, "/users/:id", "/users/{id}", "/users/1", "/users/"),
            (Gin, "/files/*path", "/files/{path}", "/files/a/b", "/files"),
            (
                Echo,
                "/files/*",
                "/files/{wildcard}",
                "/files/a/b",
                "/file/a",
            ),
            (Fiber, "/a/:id?", "/a/{id}", "/a", "/a/b/c"),
        ] {
            let p = Pattern::parse(framework, raw, Options::default()).unwrap();
            assert_eq!(p.path, path);
            assert!(
                p.matches_path(&Request::parse(yes).unwrap()),
                "{raw}: {yes}"
            );
            assert!(!p.matches_path(&Request::parse(no).unwrap()), "{raw}: {no}");
        }
    }
}
