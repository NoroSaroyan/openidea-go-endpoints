use super::*;
use openidea_plugin::{Position, mock::MockHost};

fn project(files: &[(&str, &str)]) -> MockHost {
    let host = MockHost::install().with_capabilities(&["project.read"]);
    host.add_file("go.mod", "module example.test\n\ngo 1.22\n");
    for (path, text) in files {
        host.add_file(path, text);
    }
    host
}

fn endpoints(host: &MockHost) -> Vec<Endpoint> {
    GoEndpoints::default()
        .endpoints(&host.invocation())
        .unwrap()
}

fn names(host: &MockHost) -> Vec<String> {
    endpoints(host)
        .iter()
        .map(|e| {
            format!(
                "{} {} {} → {}",
                e.framework,
                e.method.as_deref().unwrap_or("*"),
                e.path,
                e.handler.as_deref().unwrap()
            )
        })
        .collect()
}

fn run(host: &MockHost, id: &str, responses: &[&str]) -> Option<String> {
    for key in responses {
        host.answer_next_prompt(Some(&[key]));
    }
    GoEndpoints::default()
        .run_command(id, &host.invocation(), None)
        .unwrap()
}

fn sidebar(host: &MockHost, msg: serde_json::Value) -> serde_json::Value {
    view_event(&mut GoEndpoints::default(), host, msg)
}

fn view_event(
    plugin: &mut GoEndpoints,
    host: &MockHost,
    msg: serde_json::Value,
) -> serde_json::Value {
    use openidea_plugin::views::{ViewEvent, Views};
    let before = host.view_messages().len();
    plugin
        .handle(
            "routes",
            ViewEvent::Message(msg.to_string()),
            &host.invocation(),
        )
        .unwrap();
    let messages = host.view_messages();
    if messages.len() == before {
        return serde_json::Value::Null;
    }
    assert_eq!(messages.len(), before + 1);
    serde_json::from_str(&messages[before].1).unwrap()
}

#[test]
fn cached_syntax_tracks_unsaved_text_module_changes_and_declared_package_names() {
    let main = r#"package main
import ("net/http"; "example.test/domain")
func routes() { /* 📚 */ http.HandleFunc("GET /books", books.Read) }
"#;
    let host = project(&[
        ("main.go", main),
        ("domain/store.go", "package books\nfunc Read() {}"),
    ]);
    let mut plugin = GoEndpoints::default();
    let mut scan = || {
        let project = host.invocation().project().unwrap();
        let sources = plugin.sources.refresh(&project).unwrap();
        let code = Code::new(&sources.files);
        let result = analyze(&code).list.remove(0);
        (result.endpoint, result.handler.location)
    };
    let (registration, handler) = scan();
    assert_eq!(handler.unwrap().path, "/project/domain/store.go");
    for _ in 0..3 {
        let (same, handler) = scan();
        assert_eq!(same.location, registration.location);
        assert!(handler.is_some());
    }
    host.add_file("go.mod", "module another.test\n");
    assert!(scan().1.is_none());
    host.add_file("go.mod", "module example.test\n");
    assert!(scan().1.is_some());
    host.add_file("domain/store.go", "package items\nfunc Read() {}");
    assert!(scan().1.is_none());
    host.open_editor(
        "/project/main.go",
        "go",
        &main.replace("books", "items"),
        &[],
    );
    let (changed, handler) = scan();
    assert_eq!(changed.path, "/items");
    assert_eq!(handler.unwrap().path, "/project/domain/store.go");
    host.add_file("domain/ambiguous.go", "package items\nfunc Read() {}");
    assert!(scan().1.is_none());
}

#[test]
fn nested_or_ambiguous_modules_never_supply_an_unrelated_handler() {
    let host = project(&[
        (
            "main.go",
            "package main\nimport (\"net/http\"; \"example.test/api\")\nfunc main(){ http.HandleFunc(\"/books\", api.Show) }",
        ),
        ("api/routes.go", "package api\nfunc Show() {}"),
    ]);
    let mut plugin = GoEndpoints::default();
    let mut lookup = || {
        let project = host.invocation().project().unwrap();
        let sources = plugin.sources.refresh(&project).unwrap();
        let code = Code::new(&sources.files);
        let route = analyze(&code).list.remove(0);
        (route.handler.location.map(|l| l.path), sources.partial())
    };
    assert_eq!(lookup(), (Some("/project/api/routes.go".into()), false));
    host.add_file("api/go.mod", "go 1.26\n");
    assert_eq!(lookup(), (None, true), "broken nested module");
    host.add_file("api/go.mod", "module example.test/api\n");
    assert_eq!(lookup(), (Some("/project/api/routes.go".into()), false));
    host.add_file("mirror/go.mod", "module example.test/api\n");
    host.add_file("mirror/routes.go", "package api\nfunc Other() {}");
    assert_eq!(lookup(), (None, true), "ambiguous import");
    host.add_file("mirror/go.mod", "module example.test/mirror\n");
    assert_eq!(lookup(), (Some("/project/api/routes.go".into()), false));
    host.add_file("api/platform.go", "package mismatched\nfunc Other() {}");
    assert_eq!(lookup(), (None, true), "ambiguous package name");
}

#[test]
fn selected_go_declarations_use_the_actual_route_including_hosts_mounts_and_regexes() {
    let code = r#"package api
import ("net/http"; "github.com/go-chi/chi/v5")
func routes() {
    /*📚*/ http.HandleFunc("GET shop.example.test/users/{id}", get)
    http.HandleFunc("GET /users/{id}", other)
    r := chi.NewRouter()
    r.Route("/orgs/{org}", func(r chi.Router) {
        r.Get(
            /* an argument on a different line */ `/{num:[0-9]{2,3}}`,
            item,
        )
        r.Get("/staff", staff)
    })
    r.Route("/v1", func(g chi.Router) {
        g.Route("/catalog", func(n chi.Router) {
            n.Get("/hot", featured)
        })
    })
    r.Get("/other/same", first); /*📚*/ r.Get("/same", second)
    r.Get("/same", third)
    r.Get("/users/\x61ll", all)
}
"#;
    let host = MockHost::install().with_capabilities(&["project.read", "editor.read"]);
    host.add_file("routes.go", code);
    for (selected, handlers) in [
        ("GET shop.example.test/users/{id}", vec!["get"]),
        ("\"GET /users/{id}\"", vec!["other"]),
        ("`/{num:[0-9]{2,3}}`", vec!["item"]),
        ("/orgs/{org}", vec!["staff", "item"]),
        ("/catalog", vec!["featured"]),
        ("\"/same\"", vec!["second"]),
        (r"/users/\x61ll", vec!["all"]),
        ("staff", vec!["staff"]),
    ] {
        let start = code.find(selected).unwrap();
        let pos = openidea_plugin::text::position(code, start);
        let end = pos.character + selected.encode_utf16().count() as u32;
        host.open_editor(
            "/project/routes.go",
            "go",
            code,
            &[(pos.line, pos.character, pos.line, end)],
        );
        assert_eq!(run(&host, "selection", &[]), None);
        let payload: serde_json::Value =
            serde_json::from_str(&host.view_messages().last().unwrap().1).unwrap();
        assert_eq!(
            payload["routes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r["handler"].as_str().unwrap())
                .collect::<Vec<_>>(),
            handlers,
            "{selected}: {payload}"
        );
    }
}

#[test]
fn selected_go_declaration_distinguishes_identically_named_methods_and_substrings() {
    let text = r#"package api
import "net/http"
type Users struct{}
type Books struct{}
func (u Users) Show(w http.ResponseWriter, r *http.Request) { load() }
func (b Books) Show(w http.ResponseWriter, r *http.Request) { loadMore() }
func ShowDetail(w http.ResponseWriter, r *http.Request) { }
func load() {}
func loadMore() {}
func routes(u Users, b Books) {
    http.HandleFunc("GET /users", u.Show)
    http.HandleFunc("GET /books", b.Show)
    http.HandleFunc("GET /other", ShowDetail)
}
"#;
    let host = MockHost::install().with_capabilities(&["project.read", "editor.read"]);
    host.add_file("routes.go", text);
    for (line, symbol, want, key) in [
        (4, "Show", "/users", "handler"),
        (5, "Show", "/books", "handler"),
        (7, "load", "/users", "call:0"),
        (4, "load", "/users", "call:0"),
        (10, "Show", "/users", "handler"),
        (11, "Show", "/books", "handler"),
    ] {
        let col = text.lines().nth(line).unwrap().find(symbol).unwrap() as u32;
        host.open_editor(
            "/project/routes.go",
            "go",
            text,
            &[(line as u32, col, line as u32, col + symbol.len() as u32)],
        );
        run(&host, "selection", &[]);
        let msg = &host.view_messages().pop().unwrap().1;
        let response: serde_json::Value = serde_json::from_str(msg).unwrap();
        let rows = response["routes"].as_array().unwrap();
        assert_eq!(rows.len(), 1, "{msg}");
        assert_eq!(rows[0]["path"], want);
        assert_eq!(rows[0]["viaKey"], key);
    }
}

#[test]
fn selected_references_identify_the_specific_registration_middleware_or_call() {
    let text = r#"package api
import "github.com/gin-gonic/gin"
type Books struct{}
type Users struct{}
func (u Users) Log(c *gin.Context) {}
func (b Books) Log(c *gin.Context) {}
func (u Users) Fetch() {}
func (b Books) Fetch() {}
func (u Users) Show(c *gin.Context) { u.Fetch(); /* 📚 */ u.Fetch() }
func (b Books) Show(c *gin.Context) { b.Fetch() }
func routes(r *gin.Engine, u Users, b Books) {
    r.GET("/users", u.Log, u.Show)
    r.GET("/books", b.Log, b.Show)
    r.GET("/recent", u.Log, u.Show)
}
"#;
    let host = MockHost::install().with_capabilities(&["project.read", "editor.read"]);
    host.add_file("routes.go", text);
    for (line, symbol, paths, key) in [
        (11, "Show", vec!["/users"], "handler"),
        (12, "Log", vec!["/books"], "middleware:0"),
        (13, "u.Log", vec!["/recent"], "middleware:0"),
        (8, "Fetch", vec!["/recent", "/users"], "call:0"),
        (9, "b.Fetch", vec!["/books"], "call:0"),
        (4, "Log", vec!["/recent", "/users"], "middleware:0"),
        (8, "Show", vec!["/recent", "/users"], "handler"),
    ] {
        let row = text.lines().nth(line).unwrap();
        let start = row[..row.rfind(symbol).unwrap()].encode_utf16().count() as u32;
        let end = start + symbol.encode_utf16().count() as u32;
        host.open_editor(
            "/project/routes.go",
            "go",
            text,
            &[(line as u32, start, line as u32, end)],
        );
        assert_eq!(run(&host, "selection", &[]), None);
        let msg = &host.view_messages().pop().unwrap().1;
        let response: serde_json::Value = serde_json::from_str(msg).unwrap();
        let rows = response["routes"].as_array().unwrap();
        assert_eq!(
            rows.iter()
                .map(|r| r["path"].as_str().unwrap())
                .collect::<Vec<_>>(),
            paths,
            "{line} {symbol}: {msg}"
        );
        assert!(rows.iter().all(|r| r["viaKey"] == key));
    }
}

#[test]
fn file_action_finds_exact_registration_setup_handler_middleware_and_call_files() {
    let files = [
        (
            "main.go",
            r#"package main
import ("github.com/gin-gonic/gin"; "example.test/users"; "example.test/admin")
func routes() {
    r := gin.New()
    users.Wire(r.Group("/users"))
    admin.Wire(r.Group("/admin"))
}
"#,
        ),
        (
            "users/wire.go",
            r#"package users
import "github.com/gin-gonic/gin"
func Wire(r *gin.RouterGroup) {
    r.GET("/list", auth, show)
    r.GET("/other", other)
}
"#,
        ),
        ("users/show.go", "package users\nfunc show() { load() }"),
        ("users/load.go", "package users\nfunc load() {}"),
        ("users/auth.go", "package users\nfunc auth() {}"),
        ("users/other.go", "package users\nfunc other() {}"),
        ("users/unrelated.go", "package users\nfunc unrelated() {}"),
        (
            "admin/wire.go",
            r#"package admin
import "github.com/gin-gonic/gin"
func Wire(r *gin.RouterGroup) { r.GET("/list", show) }
"#,
        ),
        ("admin/show.go", "package admin\nfunc show() {}"),
    ];
    let host = project(&files);
    host.open_editor("/project/users/show.go", "go", files[2].1, &[]);
    let check = |path: Option<&str>, routes: &[&str], key: &str| {
        let paths = path.map(|p| format!("/project/{p}"));
        host.select_paths(&paths.as_deref().into_iter().collect::<Vec<_>>());
        assert_eq!(run(&host, "file", &[]), None);
        let payload: serde_json::Value =
            serde_json::from_str(&host.view_messages().last().unwrap().1).unwrap();
        assert_eq!(payload["selection"], "file");
        assert_eq!(payload["file"], path.unwrap_or("users/show.go"));
        let listed = payload["routes"].as_array().unwrap();
        assert_eq!(
            listed
                .iter()
                .map(|r| r["path"].as_str().unwrap())
                .collect::<Vec<_>>(),
            routes,
            "{payload}"
        );
        for r in listed {
            assert_eq!(r["viaKey"], key, "{payload}");
            let ack = sidebar(
                &host,
                serde_json::json!({"op":"open","token":1,"index":r["index"],"key":key,"revision":payload["revision"]}),
            );
            assert_eq!(ack["opened"], true);
            assert_eq!(
                host.opened_locations().last().unwrap().0,
                format!("/project/{}", path.unwrap_or("users/show.go"))
            );
        }
    };
    check(None, &["/users/list"], "handler");
    check(Some("admin/show.go"), &["/admin/list"], "handler");
    check(Some("users/load.go"), &["/users/list"], "call:0");
    check(Some("users/auth.go"), &["/users/list"], "middleware:0");
    check(
        Some("users/wire.go"),
        &["/users/list", "/users/other"],
        "registration",
    );
    check(
        Some("main.go"),
        &["/admin/list", "/users/list", "/users/other"],
        "setup:0",
    );
    check(Some("users/unrelated.go"), &[], "");
    for (q, key) in [("users/wire.go", "registration"), ("main.go", "setup:0")] {
        let payload = sidebar(&host, serde_json::json!({"op":"code","token":5,"value":q}));
        assert_eq!(payload["routes"][0]["viaKey"], key, "{payload}");
    }
    for invalid in [
        vec!["/project/users/show.go", "/project/admin/show.go"],
        vec!["/project/readme.txt"],
    ] {
        host.select_paths(&invalid);
        assert!(run(&host, "file", &[]).unwrap().contains("one Go file"));
    }
    assert!(
        sidebar(
            &host,
            serde_json::json!({"op":"file","token":8,"path":"/project/main.go"})
        )
        .is_null()
    );
}

#[test]
fn folder_action_uses_whole_path_components_and_includes_descendants() {
    let host = project(&[
        (
            "routes.go",
            r#"package api
import ("net/http"; "example.test/book"; "example.test/books"; "example.test/book/history")
func routes() {
    http.HandleFunc("GET /book", book.Show)
    http.HandleFunc("GET /books", books.List)
    http.HandleFunc("GET /history", history.Read)
    http.HandleFunc("GET /recent", recent)
}
func recent() { book.Find() }
"#,
        ),
        (
            "book/show.go",
            "package book\nfunc Show() {}\nfunc Find() {}",
        ),
        ("book/history/show.go", "package history\nfunc Read() {}"),
        ("books/show.go", "package books\nfunc List() {}"),
    ]);
    host.add_dir("book");
    host.select_paths(&["/project/book"]);
    assert_eq!(run(&host, "folder", &[]), None);
    let msg = &host.view_messages().pop().unwrap().1;
    let response: serde_json::Value = serde_json::from_str(msg).unwrap();
    assert_eq!(response["selection"], "folder");
    assert_eq!(response["file"], "book/");
    let items = response["routes"].as_array().unwrap();
    assert_eq!(
        items
            .iter()
            .map(|r| r["path"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["/book", "/history", "/recent"]
    );
    assert_eq!(items[2]["viaKey"], "call:0");
    assert_eq!(response["total"], 4);
    assert!(!msg.contains("/project/"));
    for selected in [
        vec![],
        vec!["/project/book/show.go"],
        vec!["/project/book", "/project/books"],
    ] {
        host.select_paths(&selected);
        assert!(run(&host, "folder", &[]).unwrap().contains("one folder"));
    }
    assert!(
        sidebar(
            &host,
            serde_json::json!({"op":"folder","path":"/project/book","token":1})
        )
        .is_null()
    );
}

#[test]
fn related_jumps_from_an_exact_call_or_enclosing_function_without_text_search() {
    let text = r#"package books
import ("net/http"; "github.com/go-chi/chi/v5")
func routes() {
    m := http.NewServeMux()
    /*📚*/ m.HandleFunc("GET /users/{id}", show); m.HandleFunc("POST /users", save)
    m.Handle("GET /nested", wrap(http.HandlerFunc(nested)))
    m.HandleFunc(
        "GET /inline",
        func(w http.ResponseWriter, r *http.Request) {
            w.WriteHeader(204)
        },
    )
    mux := chi.NewRouter()
    mux.Route("/orgs", func(r chi.Router) {
        r.Get("/staff", list)
    })
    register(m, "/helper", hello)
}
func register(m *http.ServeMux, path string, h http.HandlerFunc) { m.HandleFunc(path, h) }
func show(w http.ResponseWriter, r *http.Request) { load() }
func save(w http.ResponseWriter, r *http.Request) {}
func nested(w http.ResponseWriter, r *http.Request) {}
func list(w http.ResponseWriter, r *http.Request) {}
func hello(w http.ResponseWriter, r *http.Request) {}
func load() { println("details") }
func wrap(h http.Handler) http.Handler { return h }
func unrelated() { println("GET /users/{id}") }
"#;
    let host = MockHost::install().with_capabilities(&["project.read", "editor.read"]);
    host.add_file("routes.go", text);
    for (needle, want) in [
        ("m.HandleFunc(\"GET", "show(w"),
        ("GET /users/{id}", "show(w"),
        ("POST /users", "save(w"),
        ("save)", "save(w"),
        ("HandlerFunc(nested)", "nested(w"),
        ("GET /inline", "func(w"),
        ("func(w", "HandleFunc(\n"),
        ("w http.ResponseWriter, r", "HandleFunc(\n"),
        ("w.WriteHeader", "HandleFunc(\n"),
        ("/staff", "list(w"),
        ("/helper", "hello(w"),
        ("show(w", "HandleFunc(\"GET"),
        ("load() }", "HandleFunc(\"GET"),
        ("details", "HandleFunc(\"GET"),
        ("hello(w", "HandleFunc(path"),
    ] {
        let at = openidea_plugin::text::position(text, text.find(needle).unwrap() + 1);
        host.open_editor(
            "/project/routes.go",
            "go",
            text,
            &[(at.line, at.character, at.line, at.character)],
        );
        let n = host.opened_locations().len();
        assert_eq!(run(&host, "related", &[]), None);
        assert_eq!(
            host.opened_locations().len(),
            n + 1,
            "{needle}: {:?}",
            host.view_messages()
        );
        let location = host.opened_locations().pop().unwrap();
        let destination = openidea_plugin::text::position(text, text.find(want).unwrap());
        assert_eq!(
            location,
            (
                "/project/routes.go".into(),
                destination.line,
                destination.character
            ),
            "{needle}"
        );
    }
    assert!(host.revealed_views().is_empty());
    let n = host.opened_locations().len();
    let off = text.rfind("GET /users").unwrap();
    let at = openidea_plugin::text::position(text, off);
    host.open_editor(
        "/project/routes.go",
        "go",
        text,
        &[(at.line, at.character, at.line, at.character)],
    );
    run(&host, "related", &[]);
    let msg: serde_json::Value =
        serde_json::from_str(&host.view_messages().pop().unwrap().1).unwrap();
    assert_eq!(msg["routes"], serde_json::json!([]));
    assert!(msg["empty"].as_str().unwrap().contains("registration"));
    assert_eq!(host.opened_locations().len(), n);
}

#[test]
fn direct_calls_take_priority_over_deeper_paths_through_the_same_function() {
    let text = r#"package books
import "net/http"
func init() { http.HandleFunc("/books", show) }
func show(w http.ResponseWriter, r *http.Request) {
    first()
    shared()
}
func first() { shared() }
func shared() { load() }
func load() { thirdHop() }
func thirdHop() {}
"#;
    let host = project(&[("routes.go", text)]);
    let results = sidebar(
        &host,
        serde_json::json!({"op":"code","token":1,"value":"load"}),
    );
    assert_eq!(results["routes"][0]["via"], "Called · shared → load");
    assert_eq!(results["routes"][0]["viaKey"], "call:2");
    assert_eq!(results["partial"], false);
    let missed = sidebar(
        &host,
        serde_json::json!({"op":"code","token":2,"value":"thirdHop"}),
    );
    assert_eq!(missed["routes"], serde_json::json!([]));
}

#[test]
fn longer_handlers_still_find_both_registrations_for_a_shared_call() {
    let text = format!(
        r#"package books
import "net/http"
func init() {{ http.HandleFunc("/first", one); http.HandleFunc("/other", two) }}
func load() {{}}
func one(w http.ResponseWriter, r *http.Request) {{ load() }}
func two(w http.ResponseWriter, r *http.Request) {{ {}{} load() }}
{}"#,
        "println(1); ".repeat(217),
        (0..21).map(|i| format!("f{i}(); ")).collect::<String>(),
        (0..21)
            .map(|i| format!("func f{i}() {{}}\n"))
            .collect::<String>(),
    );
    let host = MockHost::install().with_capabilities(&["project.read", "editor.read"]);
    host.add_file("routes.go", &text);
    host.open_editor("/project/routes.go", "go", &text, &[(3, 6, 3, 6)]);
    run(&host, "related", &[]);
    let report: serde_json::Value =
        serde_json::from_str(&host.view_messages().pop().unwrap().1).unwrap();
    assert_eq!(report["partial"], false);
    assert_eq!(report["routes"].as_array().unwrap().len(), 2);
    assert_eq!(report["routes"][1]["viaKey"], "call:21");
    let link = &report["routes"][1];
    let response = sidebar(
        &host,
        serde_json::json!({"op":"open","token":1,"index":link["index"],"key":link["viaKey"],"revision":report["revision"]}),
    );
    assert_eq!(response["opened"], true);
    assert_eq!(
        host.opened_locations(),
        [("/project/routes.go".into(), 3, 5)]
    );
}

#[test]
fn truncated_call_search_does_not_jump_past_a_possible_second_registration() {
    use serde_json::{Value, json};
    let host = MockHost::install().with_capabilities(&["project.read", "editor.read"]);
    for (spacer, definitions) in [
        ("println(1); ".repeat(520), String::new()),
        (
            (0..32).map(|i| format!("f{i}(); ")).collect(),
            (0..32).map(|i| format!("func f{i}() {{}}\n")).collect(),
        ),
    ] {
        let text = format!(
            r#"package books
import "net/http"
func init() {{ http.HandleFunc("/first", one); http.HandleFunc("/other", two) }}
func load() {{}}
func one(w http.ResponseWriter, r *http.Request) {{ load() }}
func two(w http.ResponseWriter, r *http.Request) {{ {spacer}load() }}
{definitions}"#
        );
        host.add_file("routes.go", &text);
        host.open_editor("/project/routes.go", "go", &text, &[(3, 6, 3, 6)]);
        run(&host, "related", &[]);
        assert!(host.opened_locations().is_empty());
        let reply: Value = serde_json::from_str(&host.view_messages().pop().unwrap().1).unwrap();
        assert_eq!(reply["partial"], true);
        assert_eq!(reply["routes"][0]["path"], "/first");
        assert!(reply["issues"].to_string().contains("calls"));
        let list = sidebar(&host, json!({"op":"list","token":1}));
        let details = sidebar(
            &host,
            json!({"op":"details","revision":list["revision"],"index":1,"token":2}),
        );
        assert_eq!(details["callsLimited"], true);
        let first = sidebar(
            &host,
            json!({"op":"details","revision":list["revision"],"index":0,"token":3}),
        );
        assert_ne!(first["callsLimited"], true);
        assert!(run(&host, "code", &["absent"]).unwrap().contains("skipped"));
    }
}

#[test]
fn local_handler_variables_keep_their_declaration_and_concrete_calls() {
    let text = r#"package books
import h "net/http"
func routes(m *h.ServeMux) {
    show := func(w h.ResponseWriter, r *h.Request) { load() }
    m.HandleFunc("GET /one", show)
    m.HandleFunc("GET /two", show)
    var save = h.HandlerFunc(func(w h.ResponseWriter, r *h.Request) { create() })
    m.Handle("POST /two", save)
    show = unknown()
    m.HandleFunc("GET /dynamic", show)
}
func load() {}
func create() {}
"#;
    let host = MockHost::install().with_capabilities(&["project.read", "editor.read"]);
    host.add_file("routes.go", text);
    let list = sidebar(&host, serde_json::json!({"op":"list","token":1}));
    let rows = list["routes"].as_array().unwrap();
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0]["resolved"], false);
    for (i, name) in [(1, "show"), (2, "show"), (3, "save")] {
        assert_eq!(rows[i]["resolved"], true, "{rows:?}");
        assert_eq!(rows[i]["handler"], name);
    }
    for (line, name, n) in [
        (3, "show", 2),
        (4, "show", 1),
        (5, "show", 1),
        (6, "save", 1),
        (7, "save", 1),
    ] {
        let col = text.lines().nth(line).unwrap().rfind(name).unwrap() as u32;
        host.open_editor(
            "/project/routes.go",
            "go",
            text,
            &[(line as u32, col, line as u32, col + name.len() as u32)],
        );
        run(&host, "selection", &[]);
        let reply: serde_json::Value =
            serde_json::from_str(&host.view_messages().pop().unwrap().1).unwrap();
        assert_eq!(
            reply["routes"].as_array().unwrap().len(),
            n,
            "{line}: {reply}"
        );
        assert!(reply.get("byName").is_none());
    }
    for (line, col, expected) in [(4, 22, 3), (7, 20, 6), (6, 8, 7), (6, 69, 7), (12, 6, 7)] {
        host.open_editor("/project/routes.go", "go", text, &[(line, col, line, col)]);
        let before = host.opened_locations().len();
        run(&host, "related", &[]);
        assert_eq!(
            host.opened_locations().len(),
            before + 1,
            "{line}:{col} {:?}",
            host.view_messages().last()
        );
        assert_eq!(host.opened_locations().last().unwrap().1, expected);
    }
}

#[test]
fn conditional_reassignment_cannot_silently_pick_an_earlier_handler() {
    let text = r#"package api
import "net/http"
func routes(m *http.ServeMux, condition bool) {
    show := func(w http.ResponseWriter, r *http.Request) {}
    m.HandleFunc("GET /before", show)
    if condition { show = fallback }
    m.HandleFunc("GET /uncertain", show)
    show = fallback
    m.HandleFunc("GET /after", show)
}
func fallback(w http.ResponseWriter, r *http.Request) {}
"#;
    let host = project(&[("routes.go", text)]);
    let results = sidebar(&host, serde_json::json!({"op":"list","token":1}));
    assert_eq!(results["routes"][0]["resolved"], true);
    assert_eq!(results["routes"][1]["resolved"], true);
    assert_eq!(results["routes"][2]["resolved"], false);
}

#[test]
fn related_opens_the_handler_from_gorilla_builder_steps_and_chained_selections() {
    let text = r#"package books
import ("net/http"; "github.com/gorilla/mux")
func routes(r *mux.Router) {
    r.HandleFunc("/books", list).Methods("GET")
    add := r.NewRoute().Methods("POST")
    add.Path("/books").HandlerFunc(create)
    get := r.Path("/books/{id}")
    get.Methods("GET")
    get.HandlerFunc(show)
}
func list(w http.ResponseWriter, r *http.Request) {}
func create(w http.ResponseWriter, r *http.Request) {}
func show(w http.ResponseWriter, r *http.Request) {}
"#;
    let host = MockHost::install().with_capabilities(&["project.read", "editor.read"]);
    host.add_file("routes.go", text);
    for (line, fragment, dest) in [
        (3, "Methods", 10),
        (3, "r.HandleFunc(\"/books\", list).Methods(\"GET\")", 10),
        (4, "NewRoute", 11),
        (4, "POST", 11),
        (5, "create", 11),
        (6, "/books/{id}", 12),
        (7, "Methods", 12),
        (8, "show", 12),
    ] {
        let start = text.lines().nth(line).unwrap().find(fragment).unwrap() as u32;
        host.open_editor(
            "/project/routes.go",
            "go",
            text,
            &[(
                line as u32,
                start,
                line as u32,
                start + fragment.len() as u32,
            )],
        );
        let n = host.opened_locations().len();
        run(&host, "related", &[]);
        assert_eq!(
            host.opened_locations().len(),
            n + 1,
            "{fragment}: {:?}",
            host.view_messages().last()
        );
        assert_eq!(host.opened_locations().last().unwrap().1, dest);
    }
}

#[test]
fn endpoint_line_actions_use_syntax_and_resolve_details_against_the_current_project() {
    use openidea_plugin::language_features::{Document, HoverActions};
    use serde_json::{Value, json};
    let text = r#"package books
import ("net/http")
func routes(m *http.ServeMux) {
    // m.HandleFunc("GET /ignored", show)
    _ = `m.HandleFunc("GET /ignored", show)`
    /* 📖 */ m.HandleFunc("GET /books/{id}", show)
    m.HandleFunc("GET /one", show); m.HandleFunc("GET /two", show)
    m.HandleFunc(dynamic(), show)
    { m := new(other); m.HandleFunc("GET /ignored", show) }
}
"#;
    let host = MockHost::install().with_capabilities(&["project.read", "editor.read"]);
    host.add_file("routes.go", text);
    host.add_file(
        "show.go",
        "package books\nfunc show() { load() }\nfunc load() {}\n",
    );
    let mut plugin = GoEndpoints::default();
    let doc = Document {
        path: "/project/routes.go".into(),
        language: "go".into(),
        text: text.into(),
        version: 1,
    };
    assert!(plugin.hover_actions(&doc).is_empty());
    plugin
        .activate(&host.context("norosaroyan.go-endpoints"))
        .unwrap();
    let actions = plugin.hover_actions(&doc);
    assert_eq!(actions.iter().map(|a| a.line).collect::<Vec<_>>(), [5, 6]);
    assert!(plugin.sources.files.is_empty());
    let inspect = |plugin: &mut GoEndpoints, i: usize| {
        let a = &actions[i];
        let arg = a.argument.as_deref().unwrap();
        assert!(!arg.contains("book") && !arg.contains("routes.go"));
        plugin
            .run_command(&a.command, &host.invocation(), Some(arg))
            .unwrap();
        serde_json::from_str::<Value>(&host.view_messages().pop().unwrap().1).unwrap()
    };
    host.open_editor(&doc.path, "go", text, &[]);
    let multiple = inspect(&mut plugin, 1);
    assert_eq!(multiple["routes"].as_array().unwrap().len(), 2);
    assert!(multiple["routes"][0].get("details").is_none());
    let single = inspect(&mut plugin, 0);
    let items = &single["routes"][0]["details"]["items"];
    assert_eq!(items[0]["source"], "show.go:2");
    assert_eq!(items[2]["label"], "Called · load");
    host.add_file(
        "show.go",
        "package books\nfunc show() { save() }\nfunc save() {}\n",
    );
    let refresh = json!({"op":"refresh","scope":single["scope"],"token":1});
    let updated = view_event(&mut plugin, &host, refresh.clone());
    assert_eq!(
        updated["routes"][0]["details"]["items"][2]["label"],
        "Called · save"
    );
    assert!(view_event(&mut plugin, &host, json!({"op":"line","token":3,"line":5})).is_null());
    let arg = actions[0].argument.as_deref();
    host.open_editor("/project/copy.go", "go", text, &[]);
    assert!(
        plugin
            .run_command("inspect", &host.invocation(), arg)
            .is_err()
    );
    host.open_editor(&doc.path, "go", &text.replace("/books/", "/other/"), &[]);
    assert!(
        plugin
            .run_command("inspect", &host.invocation(), arg)
            .is_err()
    );
    assert!(view_event(&mut plugin, &host, refresh)["reset"].is_string());
    assert!(host.opened_locations().is_empty());
}

#[test]
fn endpoint_line_actions_skip_tests_generated_files_and_unrecognized_routers() {
    use openidea_plugin::language_features::{Document, HoverActions};
    let host = MockHost::install().with_capabilities(&["project.read", "editor.read"]);
    let mut plugin = GoEndpoints::default();
    plugin
        .activate(&host.context("norosaroyan.go-endpoints"))
        .unwrap();
    let text = "package books\nimport web \"github.com/go-chi/chi/v5\"\nfunc routes(r web.Router){r.Get(\"/books\",list)}";
    let mut doc = Document {
        language: "go".into(),
        text: text.into(),
        ..Default::default()
    };
    for path in [
        "/project/testdata/routes.go",
        "/project/vendor/router.go",
        "/project/routes_test.go",
        "/other/routes.go",
        "/project2/api.go",
    ] {
        doc.path = path.into();
        assert!(plugin.hover_actions(&doc).is_empty());
    }
    doc.path = "/project/routes.go".into();
    assert_eq!(plugin.hover_actions(&doc).len(), 1);
    for input in [
        format!("// Code generated by demo. DO NOT EDIT.\n{text}"),
        format!("{text}\n//{}", "x".repeat(65536)),
        text.replace("github.com/go-chi/chi/v5", "example.test/custom"),
        text.replace("r.Get(", "r.Get(("),
    ] {
        doc.text = input;
        assert!(plugin.hover_actions(&doc).is_empty());
    }
}

#[test]
fn related_offers_ambiguous_routes_in_the_sidebar_and_refresh_never_jumps() {
    use serde_json::{Value, json};
    let host = MockHost::install().with_capabilities(&["project.read", "editor.read"]);
    let shared = "package books\nfunc show() { doWork() }\n";
    let registrations = "package books\nimport \"net/http\"\nfunc init() { http.HandleFunc(\"GET /one\", show); http.HandleFunc(\"GET /two\", show) }\n";
    host.add_file("routes.go", registrations);
    host.add_file("handler.go", shared);
    host.open_editor("/project/handler.go", "go", shared, &[(1, 16, 1, 16)]);
    let mut plugin = GoEndpoints::default();
    plugin
        .run_command("related", &host.invocation(), None)
        .unwrap();
    let reply: Value = serde_json::from_str(&host.view_messages().pop().unwrap().1).unwrap();
    assert_eq!(reply["selection"], "related");
    assert_eq!(reply["reverse"], true);
    assert_eq!(reply["routes"].as_array().unwrap().len(), 2);
    let refresh = json!({"op":"refresh","scope":reply["scope"],"token":3});
    host.add_file(
        "routes.go",
        &registrations.replace("; http.HandleFunc(\"GET /two\", show)", ""),
    );
    let fresh = view_event(&mut plugin, &host, refresh.clone());
    assert_eq!(fresh["routes"].as_array().unwrap().len(), 1);
    assert_eq!(fresh["reverse"], true);
    assert!(view_event(&mut plugin, &host, json!({"op":"related","token":42})).is_null());
    host.open_editor(
        "/project/handler.go",
        "go",
        &format!("// moved\n{shared}"),
        &[],
    );
    assert!(view_event(&mut plugin, &host, refresh)["reset"].is_string());
    assert!(host.opened_locations().is_empty());
    host.open_editor("/project/handler.go", "go", shared, &[(1, 5, 1, 5)]);
    host.add_file("broken.go", "package ???");
    run(&host, "related", &[]);
    let partial: Value = serde_json::from_str(&host.view_messages().pop().unwrap().1).unwrap();
    assert_eq!(partial["partial"], true);
    assert_eq!(partial["routes"].as_array().unwrap().len(), 1);
    assert!(host.opened_locations().is_empty());
}

#[test]
fn selection_never_echoes_request_secrets_and_ignores_empty_or_multiple_ranges() {
    let host = MockHost::install().with_capabilities(&["project.read", "editor.read"]);
    host.add_file("routes.go", "package api\nimport \"net/http\"\nfunc init() { http.HandleFunc(\"GET /users/{id}\", get) }\n");
    let req = "GET https://user:pass@api.test/users/314?token=secret#frag";
    let end = req.len() as u32;
    let code = format!("package api\n// {req}");
    let open = |ranges: &[(u32, u32, u32, u32)]| {
        host.open_editor("/project/example.go", "go", &code, ranges)
    };
    open(&[(1, 3, 1, 3)]);
    assert!(run(&host, "selection", &[]).unwrap().contains("Select"));
    open(&[(1, 3, 1, 6), (1, 7, 1, 3 + end)]);
    assert!(run(&host, "selection", &[]).unwrap().contains("Select"));
    open(&[(0, 0, 1, 6)]);
    assert!(run(&host, "selection", &[]).unwrap().contains("one line"));
    assert!(host.revealed_views().is_empty());
    open(&[(1, 3, 1, 3 + end)]);
    run(&host, "selection", &[]);
    let msg = host.view_messages().pop().unwrap().1;
    assert!(msg.contains("/users/{id}"));
    for private in ["pass", "314", "secret", "frag", "api.test"] {
        assert!(!msg.contains(private), "{private}: {msg}");
    }
}

#[test]
fn refresh_preserves_native_search_without_accepting_paths_or_reusing_changed_selections() {
    use serde_json::{Value, json};
    let host = MockHost::install().with_capabilities(&["project.read", "editor.read"]);
    let selected = "package users\nfunc Show() {}\n";
    let routes = "package api\nimport (\"net/http\"; \"example.test/users\")\nfunc routes(){ http.HandleFunc(\"GET /people\", users.Show); http.HandleFunc(\"GET /private\", other) }";
    host.add_file("go.mod", "module example.test\n");
    host.add_file("main.go", routes);
    host.add_file("users/show.go", selected);
    host.add_dir("users");
    let mut plugin = GoEndpoints::default();
    let command = |p: &mut GoEndpoints, name: &str| {
        p.run_command(name, &host.invocation(), None).unwrap();
        serde_json::from_str::<Value>(&host.view_messages().last().unwrap().1).unwrap()
    };
    let refresh = |p: &mut GoEndpoints, prev: &Value| {
        view_event(
            p,
            &host,
            json!({"op":"refresh","scope":prev["scope"],"token":7}),
        )
    };
    host.select_paths(&["/project/users"]);
    let folder = command(&mut plugin, "folder");
    assert!(folder["scope"].is_string());
    host.add_file("main.go", &routes.replace("/people", "/users"));
    let fresh = refresh(&mut plugin, &folder);
    assert_eq!(fresh["selection"], "folder");
    assert_eq!(fresh["file"], "users/");
    assert_eq!(fresh["routes"].as_array().unwrap().len(), 1);
    assert_eq!(fresh["routes"][0]["path"], "/users");
    assert_ne!(fresh["revision"], folder["revision"]);
    assert_eq!(fresh["scope"], folder["scope"]);
    host.select_paths(&["/project/users/show.go"]);
    let file = command(&mut plugin, "file");
    assert_eq!(refresh(&mut plugin, &file)["file"], "users/show.go");
    assert!(refresh(&mut plugin, &folder)["reset"].is_string());
    assert!(
        view_event(
            &mut plugin,
            &host,
            json!({"op":"refresh","scope":file["scope"],"token":8,"path":"/project/main.go"})
        )
        .is_null()
    );
    host.select_paths(&[]);
    host.open_editor("/project/users/show.go", "go", selected, &[(1, 5, 1, 9)]);
    let symbol = command(&mut plugin, "selection");
    host.add_file("main.go", routes);
    let fresh = refresh(&mut plugin, &symbol);
    assert_eq!(fresh["selection"], "code");
    assert_eq!(fresh["routes"][0]["path"], "/people");
    assert_eq!(fresh["routes"].as_array().unwrap().len(), 1);
    assert!(!fresh.to_string().contains("/project/"));
    host.open_editor(
        "/project/users/show.go",
        "go",
        &format!("// moved\n{selected}"),
        &[],
    );
    let reset = refresh(&mut plugin, &symbol);
    assert!(reset["reset"].as_str().unwrap().contains("changed"));
    assert_eq!(reset["routes"].as_array().unwrap().len(), 2);
    assert!(reset.get("selection").is_none());
    assert!(host.opened_locations().is_empty());
}

#[test]
fn sidebar_accepts_only_indices_from_the_current_project_and_matching_code_destinations() {
    use serde_json::json;
    let text = r#"package api
import "github.com/gin-gonic/gin"
func build() {
    r:=gin.New()
    r.GET("/orders", auth, list)
}
func auth() {}
func list() { audit(); load() }
func audit() {}
func load() {}
"#;
    let host = project(&[("routes.go", text)]);
    let first = sidebar(&host, json!({"op":"list","token":1}));
    let revision = &first["revision"];
    assert_eq!(first["total"], 1);
    assert!(!first.to_string().contains("/project"));
    for (word, key, line) in [
        ("auth", "middleware:0", 6),
        ("load", "call:1", 9),
        ("list", "handler", 7),
    ] {
        let found = sidebar(&host, json!({"op":"code","token":2,"value":word}));
        assert_eq!(found["routes"][0]["viaKey"], key);
        assert_eq!(
            sidebar(
                &host,
                json!({"op":"open","token":3,"revision":revision,"index":0,"key":key})
            )["opened"],
            true
        );
        assert_eq!(host.opened_locations().last().unwrap().1, line);
    }
    for msg in [
        json!({"op":"open","token":4,"revision":revision,"index":0,"key":"handler","path":"outside.go"}),
        json!({"op":"open","token":4,"revision":revision,"index":99,"key":"handler"}),
        json!({"op":"open","token":4,"revision":revision,"index":0,"key":"call:99"}),
        json!({"op":"open","token":4,"revision":revision,"index":0,"key":"../other.go"}),
        json!({"op":"open","token":4,"index":0,"key":"handler"}),
    ] {
        assert_ne!(sidebar(&host, msg)["opened"], true);
    }
    host.add_file("routes.go", &text.replace("load() }", "audit() }"));
    assert_eq!(
        sidebar(
            &host,
            json!({"op":"open","token":5,"revision":revision,"index":0,"key":"call:1"})
        )["stale"],
        true
    );
    assert_eq!(host.opened_locations().len(), 3);
}

#[test]
fn compact_import_groups_keep_original_file_positions() {
    for imports in [
        "import (\"net/http\")",
        "import(\"context\"; `net/http`)// comment",
        "import (a \"example.test/雪\"; /* 📎 */ \"net/http\" /* 👋 */)",
        "import (\"a\"); import(\"net/http\");",
    ] {
        let code = format!(
            "package main\n{imports}\nfunc setup() {{ /* 📎 */ http.HandleFunc(\"GET /ok\", show) }}\nfunc show() {{}}\n"
        );
        let host = project(&[("routes.go", &code)]);
        assert_eq!(names(&host), ["net/http GET /ok → show"], "{imports}");
        run(&host, "find", &["GET /ok", "registration"]);
        assert_eq!(
            host.opened_locations(),
            [("/project/routes.go".into(), 2, 29)]
        );
    }
}

#[test]
fn matches_real_router_dispatch() {
    let host = project(&[("routes.go", include_str!("../tests/routers/routes.go"))]);
    let sources = Sources::read(&host.invocation().project().unwrap()).unwrap();
    assert!(!sources.partial());
    let code = Code::new(&sources.files);
    let routes = analyze(&code);
    assert!(!routes.partial);
    let mut errors = vec![];
    for line in include_str!("../tests/routers/requests.txt").lines() {
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        let fields: Vec<_> = line.split_whitespace().collect();
        let [_, method, path, handler, middleware] = fields[..] else {
            panic!("bad fixture: {line}");
        };
        let input = format!("{method} {path}");
        let req = Request::parse(&input).unwrap();
        let got: Vec<_> = routes
            .list
            .iter()
            .filter(|r| {
                r.pattern
                    .matches(&req, r.endpoint.method.as_deref(), r.host.as_deref())
            })
            .map(|r| {
                assert!(r.handler.location.is_some(), "unresolved handler in {line}");
                let chain = r
                    .middleware
                    .iter()
                    .map(|m| m.label.as_str())
                    .collect::<Vec<_>>()
                    .join(",");
                (r.handler.label.as_str(), chain)
            })
            .collect();
        let want: Vec<_> = (handler != "-")
            .then(|| (handler, middleware.trim_start_matches('-').to_owned()))
            .into_iter()
            .collect();
        if want != got {
            errors.push(format!("{line}: got {got:?}"));
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

#[test]
fn gorilla_method_map_preserves_the_callers_handler_and_registration() {
    use openidea_plugin::language_features::{Document, HoverActions};
    use serde_json::{Value, json};
    let root = r#"package main
import ("github.com/gorilla/mux"; "example.test/books")
func mount(r *mux.Router) {
    books.Routes(r.PathPrefix("/v1").Subrouter())
    books.NewRoutes(r.PathPrefix("/v2").Subrouter())
}
"#;
    let helper = r#"package route
import (m "github.com/gorilla/mux"; h "net/http")
func Bind(router *m.Router, pattern string, methods map[string]h.HandlerFunc) {
    for verb, callback := range methods {
        router.HandleFunc(pattern, callback).Methods(verb)
    }
    router.HandleFunc(pattern, badMethod)
}
func badMethod(w h.ResponseWriter, r *h.Request) { write(w, h.StatusMethodNotAllowed, "no") }
func write(w h.ResponseWriter, status int, msg string) { w.WriteHeader(status) }
"#;
    let text = r#"package books
import ("github.com/gorilla/mux"; web "net/http"; "example.test/route")
func Routes(api *mux.Router) {
    h := &oldBooks{}
    route.Bind(api, "/books/{id:[0-9]+}", map[string]web.HandlerFunc{
        /*📘*/ "GET": h.read,
        "PATCH": h.change, "DELETE": h.delete,
    })
}
func NewRoutes(api *mux.Router) {
    h := &newBooks{}
    route.Bind(api, "/books/{id:[0-9]+}", map[string]web.HandlerFunc{
        web.MethodGet: h.read,
    })
}
"#;
    let impls = r#"package books
type oldBooks struct{}
type newBooks struct{}
func (b *oldBooks) read() { lookup() }
func (b *oldBooks) change() {}
func (b *oldBooks) delete() {}
func (b *newBooks) read() {}
func lookup() {}
"#;
    let host = MockHost::install().with_capabilities(&["project.read", "editor.read"]);
    for (path, body) in [
        ("go.mod", "module example.test"),
        ("main.go", root),
        ("route/register.go", helper),
        ("books/routes.go", text),
        ("books/handlers.go", impls),
    ] {
        host.add_file(path, body);
    }
    assert_eq!(
        names(&host),
        [
            "Gorilla Mux DELETE /v1/books/{id} → h.delete",
            "Gorilla Mux GET /v1/books/{id} → h.read",
            "Gorilla Mux PATCH /v1/books/{id} → h.change",
            "Gorilla Mux GET /v2/books/{id} → h.read",
        ]
    );
    let routes = sidebar(&host, json!({"op":"list","token":1}));
    assert_eq!(routes["partial"], false);
    assert_eq!(routes["routes"][1]["normalized"], "/v1/books/{id}");
    assert_eq!(routes["routes"][1]["path"], "/v1/books/{id:[0-9]+}");
    assert_eq!(routes["routes"][1]["handlerAt"], "books/handlers.go:4:20");
    assert_eq!(routes["routes"][3]["handlerAt"], "books/handlers.go:7:20");
    for (i, (line, decl)) in [(7, 6), (6, 4), (7, 5), (13, 7)].into_iter().enumerate() {
        assert_eq!(
            routes["routes"][i]["source"],
            format!("books/routes.go:{line}")
        );
        let details = sidebar(
            &host,
            json!({"op":"details","token":1,"index":i,"revision":routes["revision"]}),
        );
        assert_eq!(
            details["items"][0]["source"],
            format!("books/handlers.go:{decl}")
        );
        let items = details["items"].as_array().unwrap();
        assert_eq!(
            items
                .iter()
                .filter(|s| s["source"] == "route/register.go:5")
                .count(),
            1,
            "HandleFunc and Methods on one line need one setup link"
        );
        assert!(
            items
                .iter()
                .any(|s| s["key"] == "fallback" && s["source"] == "route/register.go:9")
        );
    }
    let miss = sidebar(
        &host,
        json!({"op":"request","token":3,"value":"OPTIONS /v1/books/42"}),
    );
    assert_eq!(miss["routes"], json!([]));
    assert!(
        miss["empty"]
            .as_str()
            .unwrap()
            .contains("DELETE, GET, PATCH")
    );
    let calls = sidebar(&host, json!({"op":"code","token":4,"value":"lookup"}));
    assert_eq!(calls["routes"].as_array().unwrap().len(), 1);
    assert_eq!(calls["routes"][0]["method"], "GET");
    let doc = Document {
        language: "go".into(),
        path: "/project/books/routes.go".into(),
        text: text.into(),
        version: 1,
    };
    let mut plugin = GoEndpoints::default();
    plugin
        .activate(&host.context("norosaroyan.go-endpoints"))
        .unwrap();
    let actions = plugin.hover_actions(&doc);
    assert_eq!(
        actions.iter().map(|a| a.line).collect::<Vec<_>>(),
        [4, 5, 6, 11, 12]
    );
    host.open_editor(&doc.path, "go", text, &[]);
    let mut inspect = |n: usize| {
        plugin
            .run_command(
                "inspect",
                &host.invocation(),
                actions[n].argument.as_deref(),
            )
            .unwrap();
        serde_json::from_str::<Value>(&host.view_messages().pop().unwrap().1).unwrap()
    };
    assert_eq!(inspect(0)["routes"].as_array().unwrap().len(), 3);
    assert_eq!(
        inspect(1)["routes"][0]["details"]["items"][0]["source"],
        "books/handlers.go:4"
    );
    for (needle, line) in [
        ("\"GET\"", 3),
        ("h.read", 3),
        ("h.delete", 5),
        ("PATCH", 4),
        ("web.MethodGet", 6),
    ] {
        let pos = openidea_plugin::text::position(text, text.find(needle).unwrap() + 1);
        host.open_editor(
            &doc.path,
            "go",
            text,
            &[(pos.line, pos.character, pos.line, pos.character)],
        );
        let n = host.opened_locations().len();
        run(&host, "related", &[]);
        assert_eq!(host.opened_locations().len(), n + 1, "{needle}");
        let dest = host.opened_locations().pop().unwrap();
        assert_eq!(
            (dest.0.as_str(), dest.1),
            ("/project/books/handlers.go", line)
        );
    }
    for needle in ["GET", "web.MethodGet", "h.delete", "/books/{id:[0-9]+}"] {
        let pos = text.find(needle).unwrap();
        let a = openidea_plugin::text::position(text, pos);
        let b = openidea_plugin::text::position(text, pos + needle.len());
        host.open_editor(
            &doc.path,
            "go",
            text,
            &[(a.line, a.character, b.line, b.character)],
        );
        run(&host, "selection", &[]);
        let result: Value = serde_json::from_str(&host.view_messages().pop().unwrap().1).unwrap();
        assert_eq!(
            result["routes"].as_array().unwrap().len(),
            if needle.starts_with('/') { 3 } else { 1 },
            "{needle}: {result}"
        );
        assert!(result.get("byName").is_none());
    }
    host.open_editor("/project/books/handlers.go", "go", impls, &[(3, 25, 3, 25)]);
    run(&host, "related", &[]);
    let pos = openidea_plugin::text::position(text, text.find("\"GET\"").unwrap());
    assert_eq!(
        host.opened_locations().pop().unwrap(),
        (doc.path, pos.line, pos.character)
    );
}

#[test]
fn sidebar_handler_groups_follow_declarations_instead_of_local_names() {
    let host = project(&[(
        "routes.go",
        r#"package books
import "net/http"
type Books struct{}
func (b Books) Show() {}
func routes(a, b Books) {
    http.HandleFunc("/a", a.Show)
    http.HandleFunc("/b", b.Show)
    http.HandleFunc("/c", dynamic())
    http.HandleFunc("/d", func(){}); http.HandleFunc("/e", func(){})
}
"#,
    )]);
    let list = sidebar(&host, serde_json::json!({"op":"list","token":1}));
    let rows = list["routes"].as_array().unwrap();
    assert_ne!(rows[0]["handler"], rows[1]["handler"]);
    assert_eq!(rows[0]["handlerAt"], "routes.go:4:16");
    assert_eq!(rows[0]["handlerAt"], rows[1]["handlerAt"]);
    assert!(rows[2]["handlerAt"].is_null());
    assert_ne!(rows[3]["handlerAt"], rows[4]["handlerAt"]);
    assert!(!list.to_string().contains("/project/"));
}

#[test]
fn gorilla_method_map_links_the_shared_loop_and_405_without_changing_handlers() {
    use openidea_plugin::language_features::{Document, HoverActions};
    use serde_json::{Value, json};
    let helper = r#"package books
import ("github.com/gorilla/mux"; "net/http")
func bind(r *mux.Router, path string, handlers map[string]http.HandlerFunc) {
    for method, h := range handlers {
        r.HandleFunc(path, h).
            Methods(method)
    }
    r.HandleFunc(path, reject)
}
"#;
    let response = r#"package books
import "net/http"
func reject(w http.ResponseWriter, _ *http.Request) {
    w.WriteHeader(http.StatusMethodNotAllowed)
}
"#;
    let host = MockHost::install().with_capabilities(&["project.read", "editor.read"]);
    host.add_file("register.go", helper);
    host.add_file("response.go", response);
    host.add_file(
        "routes.go",
        r#"package books
import ("github.com/gorilla/mux"; "net/http")
func routes(r *mux.Router) {
    bind(r, "/books", map[string]http.HandlerFunc{"GET": list, "POST": create})
    r.HandleFunc("/status", status)
}
func list() {}
func create() {}
func status() {}
"#,
    );
    let check = |result: &Value| {
        assert_eq!(result["partial"], false);
        let rows = result["routes"].as_array().unwrap();
        assert_eq!(rows.len(), 2, "{result}");
        for (row, name) in rows.iter().zip(["list", "create"]) {
            assert_eq!(row["handler"], name);
            assert_eq!(row["viaKey"], "fallback");
            assert_eq!(row["via"], "405 fallback · reject");
        }
    };
    let results = sidebar(&host, json!({"op":"code","token":1,"value":"reject"}));
    check(&results);
    check(&sidebar(
        &host,
        json!({"op":"code","token":2,"value":"response.go"}),
    ));
    for (file, text, cmd) in [
        ("response.go", response, "related"),
        ("response.go", response, "selection"),
        ("register.go", helper, "selection"),
    ] {
        let pos = openidea_plugin::text::position(text, text.find("reject").unwrap());
        let end = pos.character + if cmd == "selection" { 6 } else { 0 };
        host.open_editor(
            &format!("/project/{file}"),
            "go",
            text,
            &[(pos.line, pos.character, pos.line, end)],
        );
        run(&host, cmd, &[]);
        let report: Value = serde_json::from_str(&host.view_messages().pop().unwrap().1).unwrap();
        assert!(report.get("byName").is_none());
        check(&report);
    }
    let mut plugin = GoEndpoints::default();
    plugin
        .activate(&host.context("norosaroyan.go-endpoints"))
        .unwrap();
    let doc = Document {
        language: "go".into(),
        path: "/project/register.go".into(),
        text: helper.into(),
        version: 1,
    };
    let actions = plugin.hover_actions(&doc);
    assert_eq!(actions.iter().map(|a| a.line).collect::<Vec<_>>(), [4, 5]);
    for action in actions {
        plugin
            .run_command("inspect", &host.invocation(), action.argument.as_deref())
            .unwrap();
        let report: Value = serde_json::from_str(&host.view_messages().pop().unwrap().1).unwrap();
        assert_eq!(report["routes"].as_array().unwrap().len(), 2);
    }
    assert!(host.opened_locations().is_empty());
}

#[test]
fn gorilla_method_map_actions_recognize_typed_handlers_in_a_caller_only_file() {
    let text = r#"package books
import (m "github.com/gorilla/mux"; web "net/http"; "example.test/routes")
func register(api *m.Router, h web.Handler) {
    routes.Bind(api, "/books", map[string]web.Handler{
        "GET": h,
    })
}
"#;
    let file = source::File::editing("books/routes.go", text).unwrap();
    assert_eq!(
        analyze::registration_lines(&file)
            .into_iter()
            .collect::<Vec<_>>(),
        [3, 4]
    );
}

#[test]
fn gorilla_method_map_inline_fallback_is_navigable_both_ways() {
    use serde_json::{Value, json};
    let text = include_str!("../tests/routers/routes.go");
    let host = MockHost::install().with_capabilities(&["project.read", "editor.read"]);
    host.add_file("routes.go", text);
    let report = sidebar(
        &host,
        json!({"op":"request","token":1,"value":"GET /mux/checked"}),
    );
    assert_eq!(report["routes"].as_array().unwrap().len(), 1);
    let row = &report["routes"][0];
    let result = sidebar(
        &host,
        json!({"op":"open","token":2,"index":row["index"],"key":"fallback","revision":report["revision"]}),
    );
    assert_eq!(result["opened"], true);
    let at = openidea_plugin::text::position(
        text,
        text.find("func(w http.ResponseWriter, _ *http.Request) {\n\t\tw.WriteHeader")
            .unwrap(),
    );
    assert_eq!(
        host.opened_locations(),
        [("/project/routes.go".into(), at.line, at.character)]
    );
    host.open_editor(
        "/project/routes.go",
        "go",
        text,
        &[(at.line + 1, 3, at.line + 1, 3)],
    );
    run(&host, "related", &[]);
    let reply: Value = serde_json::from_str(&host.view_messages().pop().unwrap().1).unwrap();
    assert_eq!(reply["reverse"], true);
    let rows = reply["routes"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert!(
        rows.iter()
            .all(|r| r["path"] == "/mux/checked" && r["viaKey"] == "fallback")
    );
}

#[test]
fn gorilla_method_map_keeps_wrappers_and_expression_ranges_at_the_caller() {
    use serde_json::json;
    let text = r#"package books
import ("github.com/gorilla/mux"; "net/http")
type page struct{}
func (*page) ServeHTTP(w http.ResponseWriter, r *http.Request) {}
func guard(next http.Handler) http.Handler { return next }
func show[T any](w http.ResponseWriter, r *http.Request) {}
func mount(r *mux.Router) {
    bind(r, "/pages", map[string]http.Handler{
        "GET": guard(http.HandlerFunc(show[string])),
        "POST": &page{},
    })
}
func bind(r *mux.Router, path string, handlers map[string]http.Handler) {
    for method, h := range handlers { r.Handle(path, h).Methods(method) }
}
"#;
    let host = MockHost::install().with_capabilities(&["project.read", "editor.read"]);
    host.add_file("routes.go", text);
    assert_eq!(
        names(&host),
        [
            "Gorilla Mux GET /pages → show",
            "Gorilla Mux POST /pages → page.ServeHTTP",
        ]
    );
    let calls = sidebar(&host, json!({"op":"code","token":1,"value":"guard"}));
    assert_eq!(calls["routes"].as_array().unwrap().len(), 1);
    assert_eq!(calls["routes"][0]["viaKey"], "middleware:0");
    for (needle, line) in [("show[string]", 5), ("page{}", 3)] {
        let pos = openidea_plugin::text::position(text, text.find(needle).unwrap() + 2);
        host.open_editor(
            "/project/routes.go",
            "go",
            text,
            &[(pos.line, pos.character, pos.line, pos.character)],
        );
        let count = host.opened_locations().len();
        run(&host, "related", &[]);
        assert_eq!(host.opened_locations().len(), count + 1, "{needle}");
        assert_eq!(host.opened_locations().pop().unwrap().1, line);
    }
}

#[test]
fn gorilla_method_map_does_not_hide_unrelated_catchalls_or_replay_mutated_entries() {
    let text = r#"package main
import ("net/http"; "github.com/gorilla/mux")
func mount(r *mux.Router) {
    resource(r, "/files", map[string]http.HandlerFunc{"get": list})
    mutated(r, "/changed", map[string]http.HandlerFunc{"POST": save})
    r.HandleFunc("/plain", MethodNotAllowed)
}
func resource(r *mux.Router, path string, methods map[string]http.HandlerFunc) {
    for key, h := range methods { r.HandleFunc(path,h).Methods(key) }
    r.HandleFunc(path, MethodNotAllowed)
    r.HandleFunc("/other", deny)
}
func mutated(r *mux.Router, path string, methods map[string]http.HandlerFunc) {
    delete(methods, "POST")
    for key,h := range methods { r.HandleFunc(path,h).Methods(key) }
}
func list() {}
func save() {}
func MethodNotAllowed(w http.ResponseWriter, r *http.Request){ w.WriteHeader(200) }
func deny(w http.ResponseWriter, r *http.Request){ w.WriteHeader(405) }
"#;
    let host = project(&[("routes.go", text)]);
    assert_eq!(
        names(&host),
        [
            "Gorilla Mux * /files → MethodNotAllowed",
            "Gorilla Mux GET /files → list",
            "Gorilla Mux * /other → deny",
            "Gorilla Mux * /plain → MethodNotAllowed",
        ]
    );
}

#[test]
fn gorilla_method_maps_only_bind_the_immediate_range_and_report_unknown_entries() {
    let text = r#"package api
import ("net/http"; "github.com/gorilla/mux")
func mount(r *mux.Router, dynamic map[string]http.HandlerFunc) {
    bind(r, "/books", map[string]http.HandlerFunc{"GET": list})
    bind(r, "/dynamic", dynamic)
    bind(r, "/mixed", map[string]http.HandlerFunc{"POST": save, method(): list})
}
func bind(r *mux.Router, path string, methods map[string]http.HandlerFunc) {
    for k,h := range methods { r.HandleFunc(path,h).Methods(k) }
    r.HandleFunc(path, deny)
    delete(methods, "GET")
    for k,h := range methods { r.HandleFunc(path+"/later",h).Methods(k) }
}
func list() {}
func save() {}
func deny(w http.ResponseWriter, r *http.Request){ w.WriteHeader(http.StatusMethodNotAllowed) }
"#;
    let host = project(&[("routes.go", text)]);
    assert_eq!(
        names(&host),
        [
            "Gorilla Mux GET /books → list",
            "Gorilla Mux POST /mixed → save"
        ]
    );
    for op in ["list", "conflicts"] {
        let report = sidebar(&host, serde_json::json!({"op":op,"token":1}));
        assert_eq!(report["partial"], true);
        assert!(
            report["issues"]
                .as_array()
                .unwrap()
                .iter()
                .any(|s| s.as_str().unwrap().contains("method map"))
        );
    }
}

#[test]
fn gorilla_method_map_handles_typed_handlers_and_preserves_a_conditional_fallback() {
    let text = r#"package docs
import ("net/http"; "github.com/gorilla/mux")
type page struct{}
func (page) ServeHTTP(w http.ResponseWriter, r *http.Request) {}
func show(w http.ResponseWriter, r *http.Request) {}
func conditional(w http.ResponseWriter, r *http.Request) {
    if r.Method == "HEAD" { w.WriteHeader(200); return }
    w.WriteHeader(405)
}
func routes(r *mux.Router) {
    for method, handler := range map[string]http.Handler{
        http.MethodGet: page{},
        "POST": http.HandlerFunc(show),
    } {
        r.Handle("/pages", handler).Methods(method)
    }
    r.HandleFunc("/pages", conditional)
}
"#;
    let host = project(&[("pages.go", text)]);
    assert_eq!(
        names(&host),
        [
            "Gorilla Mux * /pages → conditional",
            "Gorilla Mux GET /pages → page.ServeHTTP",
            "Gorilla Mux POST /pages → show"
        ]
    );
    let rows = sidebar(&host, serde_json::json!({"op":"list","token":1}));
    assert_eq!(rows["partial"], false);
    for (i, line) in [(1, 12), (2, 13)] {
        assert_eq!(rows["routes"][i]["source"], format!("pages.go:{line}"));
        assert_eq!(rows["routes"][i]["resolved"], true);
    }
}

#[test]
fn gorilla_method_map_limits_entries_and_marks_case_collisions_ambiguous() {
    let source = r#"package api
import ("net/http"; "github.com/gorilla/mux")
func routes(r *mux.Router) {
    bind(r, "/changes", map[string]http.HandlerFunc{ITEMS})
}
func bind(r *mux.Router, path string, methods map[string]http.HandlerFunc) {
    for method,h := range methods { r.HandleFunc(path,h).Methods(method) }
    r.HandleFunc(path, deny)
}
func list() {}
func save() {}
func deny(w http.ResponseWriter, r *http.Request) { http.Error(w, "unsupported", 405) }
"#;
    let many = (0..33)
        .map(|i| {
            format!(
                "\"X{}\":list",
                "A".repeat(i / 2 + 1) + if i % 2 == 0 { "B" } else { "C" }
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    for (items, count) in [("\"GET\":list,\"get\":save", 2), (&many, 32)] {
        let host = project(&[("routes.go", &source.replace("ITEMS", items))]);
        let rows = sidebar(&host, serde_json::json!({"op":"list","token":1}));
        assert_eq!(rows["partial"], true);
        assert_eq!(rows["total"], count);
        assert!(
            rows["routes"]
                .as_array()
                .unwrap()
                .iter()
                .all(|r| r["method"].is_string())
        );
    }
}

#[test]
fn gorilla_route_builders_keep_their_own_constraints_and_source_locations() {
    let text = r#"package api
import (web "github.com/gorilla/mux"; "net/http")
func routes(r *web.Router) {
    r.Use(audit)
    v := r.PathPrefix("/v1").
        Subrouter()
    a := v.HandleFunc("/users/{id:[0-9]+}", show)
    b := v.Handle("/books", trace(http.HandlerFunc(list)))
    b.Methods("post", "get", "GET")
    a.Methods(http.MethodGet)
    c := v.NewRoute().Methods("GET")
    c.Path("/users/{user:[0-9]+}").HandlerFunc(other)
}
func show(w http.ResponseWriter, r *http.Request) {}
func list(w http.ResponseWriter, r *http.Request) {}
func other(w http.ResponseWriter, r *http.Request) {}
func audit(next http.Handler) http.Handler { return next }
func trace(next http.Handler) http.Handler { return next }
"#;
    let host = project(&[("routes.go", text)]);
    assert_eq!(
        names(&host),
        [
            "Gorilla Mux GET /v1/books → list",
            "Gorilla Mux POST /v1/books → list",
            "Gorilla Mux GET /v1/users/{id} → show",
            "Gorilla Mux GET /v1/users/{user} → other"
        ]
    );
    for (key, declaration) in [
        ("handler", "func list"),
        ("registration", "b := v.Handle"),
        ("setup:0", "b.Methods"),
        ("setup:1", "Subrouter"),
        ("setup:2", "v := r.PathPrefix"),
        ("middleware:0", "func audit"),
        ("middleware:1", "func trace"),
    ] {
        assert_eq!(run(&host, "find", &["POST /v1/books", key]), None);
        let line = host.opened_locations().last().unwrap().1 as usize;
        assert!(
            text.lines().nth(line).unwrap().contains(declaration),
            "{key} at {line}"
        );
    }
    let report = sidebar(&host, serde_json::json!({"op":"conflicts","token":1}));
    assert_eq!(report["pairs"].as_array().unwrap().len(), 1);
    assert_eq!(report["pairs"][0]["entries"][0]["source"], "routes.go:7");
    assert_eq!(report["pairs"][0]["entries"][1]["source"], "routes.go:12");
}

#[test]
fn gorilla_avoids_guessing_dynamic_matchers_build_only_and_unrelated_routers() {
    let host = project(&[(
        "routes.go",
        r#"package p
import ("github.com/gorilla/mux"; fake "example.test/mux")
func setup(r *mux.Router, v *fake.Router, method string, path string) {
    v.HandleFunc("/unrelated", show).Methods("GET")
    r.HandleFunc("/unknown", show).Methods(method)
    r.HandleFunc("/mixed", show).Methods("GET", method)
    r.PathPrefix(path).Subrouter().HandleFunc("/missing", show)
    r.Host(path).Subrouter().HandleFunc("/host", show)
    r.Methods("POST").Subrouter().HandleFunc("/no", show).Methods("GET")
    r.HandleFunc("/nomethod", show).Methods()
    r.HandleFunc("/build", show).BuildOnly()
    r.HandleFunc("/query", show).Queries("a", "1")
    r.Host("api.test").Subrouter().HandleFunc("/bad", show).Host("other.test")
    r.Path("/empty")
    r.Methods("GET").Path("/ok").HandlerFunc(show)
    {
        mux := fake.NewRouter()
        mux.HandleFunc("/shadowed", show)
    }
}
"#,
    )]);
    assert_eq!(names(&host), ["Gorilla Mux GET /ok → show"]);
}

#[test]
fn bookshop_example_exposes_actual_mux_routes_and_navigation() {
    let host = project(&[
        ("go.mod", include_str!("../examples/bookshop/go.mod")),
        ("routes.go", include_str!("../examples/bookshop/routes.go")),
        (
            "books/routes.go",
            include_str!("../examples/bookshop/books/routes.go"),
        ),
        (
            "books/handler.go",
            include_str!("../examples/bookshop/books/handler.go"),
        ),
        (
            "books/catalog.go",
            include_str!("../examples/bookshop/books/catalog.go"),
        ),
    ]);
    assert_eq!(
        names(&host),
        [
            "net/http GET /health/ → inline function",
            "net/http GET /v1/books/featured → h.Featured",
            "net/http GET /v1/books/{id} → h.Show",
        ]
    );
    for action in ["handler", "middleware:0", "call:0", "call:1"] {
        run(
            &host,
            "find",
            &["GET http://localhost:8080/v1/books/42?q=1", action],
        );
    }
    run(&host, "find", &["GET /v1/books/featured", "0", "handler"]);
    run(&host, "find", &["GET /v1/books/42", "setup:1"]);
    assert_eq!(
        host.opened_locations(),
        [
            ("/project/books/handler.go".into(), 9, 18),
            ("/project/books/routes.go".into(), 12, 5),
            ("/project/books/catalog.go".into(), 4, 17),
            ("/project/books/catalog.go".into(), 10, 18),
            ("/project/books/handler.go".into(), 18, 18),
            ("/project/routes.go".into(), 11, 5),
        ]
    );
}

#[test]
fn unstripped_mux_preserves_path_and_rejects_unreachable_children() {
    let host = project(&[(
        "routes.go",
        r#"package api
import "net/http"
func setup() {
    root := http.NewServeMux()
    sub := new(http.ServeMux)
    root.Handle("/api/", sub)
    sub.HandleFunc("GET /api/v2/{user}", show)
    sub.Handle("/api/files/", &Files{})
    sub.HandleFunc("GET /v2/{user}", unreachable)
    sub.HandleFunc("GET /api/{id}/{id}", invalid)
    sub.HandleFunc("GET /api/{1st}", invalid)
    hidden := http.NewServeMux()
    root.Handle(dynamic(), hidden)
    hidden.HandleFunc("/hidden", unknown)
}
type Files struct{}
func (f *Files) ServeHTTP(w http.ResponseWriter, r *http.Request) {}
"#,
    )]);
    assert_eq!(
        names(&host),
        [
            "net/http * /api/files/ → Files.ServeHTTP",
            "net/http GET /api/v2/{user} → show"
        ]
    );
    run(&host, "find", &["/api/files/demo", "handler"]);
    assert_eq!(
        host.opened_locations(),
        [("/project/routes.go".into(), 16, 16)]
    );
}

#[test]
fn conditional_groups_and_middleware_stay_scoped() {
    let host = project(&[(
        "routes.go",
        r#"package api
import "github.com/gin-gonic/gin"
func setup(r *gin.Engine) {
    r.Use(trace)
    if private {
        r.Use(privateOnly)
        r.GET("/admin", admin)
    }
    bind(r.Group("/one"))
    bind(r.Group("/two", auth))
    bind(r.Group(dynamic()))
    r.Use(late)
    if g := r.Group("/test"); enabled {
        g.GET("/ping", ping)
    }
}
func bind(group *gin.RouterGroup) {
    const local = "/list"
    group.GET(local, list)
}
"#,
    )]);
    let sources = Sources::read(&host.invocation().project().unwrap()).unwrap();
    let code = Code::new(&sources.files);
    let routes = analyze(&code);
    let found: Vec<_> = routes
        .list
        .iter()
        .map(|r| {
            (
                r.endpoint.path.as_str(),
                r.middleware
                    .iter()
                    .map(|m| m.label.as_str())
                    .collect::<Vec<_>>(),
            )
        })
        .collect();
    assert_eq!(
        found,
        [
            ("/admin", vec!["trace", "privateOnly"]),
            ("/one/list", vec!["trace"]),
            ("/test/ping", vec!["trace", "late"]),
            ("/two/list", vec!["trace", "auth"]),
        ]
    );
}

#[test]
fn follows_inline_handler_calls_in_context_without_following_shadowed_names() {
    let host = project(&[(
        "routes.go",
        r#"package books
import "net/http"
type Service struct {}
func (s *Service) Find() string { return lookup() }
func lookup() string { return "" }
func forbidden() {}
func permit(r *http.Request) bool { return true }
func done() {}
func setup(m *http.ServeMux, s *Service) {
    forbidden := func() {}
    m.HandleFunc("GET /books", func(w http.ResponseWriter, r *http.Request) {
        defer done()
        if ok := permit(r); ok {
            http.Error(w, s.Find(), 404)
            forbidden()
        }
        unrelated := func() { lookup() }
        _ = unrelated
    })
}
"#,
    )]);
    let sources = Sources::read(&host.invocation().project().unwrap()).unwrap();
    let code = Code::new(&sources.files);
    let routes = analyze(&code);
    let calls = routes.list[0].handler.calls_at(&code, None).list;
    assert_eq!(
        calls
            .iter()
            .map(|(name, loc)| (name.as_str(), loc.range.start.line))
            .collect::<Vec<_>>(),
        [
            ("done", 7),
            ("permit", 6),
            ("s.Find", 3),
            ("s.Find → lookup", 4)
        ]
    );
}

#[test]
fn resolves_method_values_instantiations_and_concrete_locals_only() {
    let host = project(&[(
        "routes.go",
        r#"package books
import "net/http"
type Store[T any] struct {}
func (s *Store[T]) Read() T { panic("example") }
func NewStore() *Store[int] { return &Store[int]{} }
type API struct {}
func (a *API) Show(w http.ResponseWriter, r *http.Request) {
    store := NewStore()
    value := store.Read()
    if value > 0 {
        shadow := unknown()
        shadow.Read()
    }
}
func render[T any](w http.ResponseWriter, r *http.Request) {}
func setup(m *http.ServeMux, a *API) {
    serve := a.Show
    m.HandleFunc("/alias", serve)
    m.HandleFunc("/generic", render[int])
    serve = dynamic()
    m.HandleFunc("/unknown", serve)
}
"#,
    )]);
    let sources = Sources::read(&host.invocation().project().unwrap()).unwrap();
    let code = Code::new(&sources.files);
    let routes = analyze(&code);
    assert_eq!(routes.list.len(), 3);
    let lines = routes
        .list
        .iter()
        .map(|r| r.handler.location.as_ref().map(|l| l.range.start.line))
        .collect::<Vec<_>>();
    assert_eq!(lines, [Some(6), Some(14), None]);
    let calls = routes.list[0].handler.calls_at(&code, None).list;
    assert_eq!(
        calls.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(),
        ["NewStore", "store.Read"]
    );
}

#[test]
fn can_search_from_a_downstream_symbol_back_to_routes() {
    let host = project(&[
        ("go.mod", include_str!("../examples/bookshop/go.mod")),
        ("routes.go", include_str!("../examples/bookshop/routes.go")),
        (
            "books/routes.go",
            include_str!("../examples/bookshop/books/routes.go"),
        ),
        (
            "books/handler.go",
            include_str!("../examples/bookshop/books/handler.go"),
        ),
        (
            "books/catalog.go",
            include_str!("../examples/bookshop/books/catalog.go"),
        ),
    ]);
    assert!(
        run(&host, "code", &["DoesNotExist"])
            .unwrap()
            .contains("No routes")
    );
    for query in ["lookup", "h.Show", "books/catalog.go", "withVersion"] {
        run(&host, "code", &[query, "registration"]);
    }
    assert_eq!(
        host.opened_locations(),
        vec![("/project/books/routes.go".into(), 8, 5); 4]
    );
    run(&host, "code", &["handler.go", "0", "handler"]);
    assert_eq!(
        host.opened_locations().last(),
        Some(&("/project/books/handler.go".into(), 18, 18))
    );
}

#[test]
fn unknown_receiver_and_interface_calls_do_not_guess_by_name() {
    let host = project(&[(
        "routes.go",
        r#"package api
import "net/http"
type Store interface { Lookup() }
type API struct { data Store }
type Concrete struct {}
func (c Concrete) Lookup() {}
func (a *API) Show() { a.data.Lookup() }
func setup(a *API) {
    http.HandleFunc("/resolved", a.Show)
    http.HandleFunc("/unknown", dynamic().Show)
}
"#,
    )]);
    let sources = Sources::read(&host.invocation().project().unwrap()).unwrap();
    let code = Code::new(&sources.files);
    let routes = analyze(&code);
    let keys = |r: &Route| {
        destinations(&code, r, &mut false)
            .into_iter()
            .map(|(key, _, _)| key)
            .collect::<Vec<_>>()
    };
    assert_eq!(keys(&routes.list[0]), ["handler", "registration"]);
    assert_eq!(keys(&routes.list[1]), ["registration"]);
}

#[test]
fn navigation_checks_intermediate_calls_and_middleware_while_the_picker_is_open() {
    let host = project(&[
        (
            "main.go",
            r#"package p
import "net/http"
func setup(m *http.ServeMux) { m.Handle("/account", guard(http.HandlerFunc(show))) }
func show() { load() }
"#,
        ),
        (
            "guard.go",
            "package p\nimport \"net/http\"\nfunc guard(h http.Handler) http.Handler { return h }",
        ),
        ("middle.go", "package p\nfunc load() { lookup() }"),
        ("repo.go", "package p\nfunc lookup() {}"),
    ]);
    let project = host.invocation().project().unwrap();
    let sources = Sources::read(&project).unwrap();
    let code = Code::new(&sources.files);
    let routes = analyze(&code);
    let route = &routes.list[0];
    let actions = destinations(&code, route, &mut false);
    let target = &actions.iter().find(|(k, _, _)| k == "call:1").unwrap().2;
    for path in ["middle.go", "guard.go"] {
        let file = sources
            .files
            .iter()
            .find(|file| file.path.ends_with(path))
            .unwrap();
        host.add_file(path, "package p\n");
        assert!(
            open_checked(&project, &sources, actions.iter().map(|a| &a.2), target).is_err(),
            "{path}"
        );
        host.add_file(path, &file.text);
    }
    assert!(host.opened_locations().is_empty());
}

#[test]
fn generated_api_docs_do_not_hide_routes_or_disable_direct_jumps() {
    let host = project(&[(
        "routes.go",
        "package api\nimport \"net/http\"\nfunc init() { http.HandleFunc(\"GET /books\", list) }\nfunc list(){}",
    )]);
    for (name, kb) in [("v1", 190), ("v2", 380)] {
        host.add_file(&format!("docs/{name}/{name}_docs.go"),&format!("// Package {name} Code generated by swaggo/swag. DO NOT EDIT\npackage {name}\nconst docs=`{}`","a".repeat(kb*1024)));
    }
    for n in 0..10 {
        host.add_file(
            &format!("catalog{n}.go"),
            &format!("package api\n// {}\n", "x".repeat(184 * 1024)),
        );
    }
    let sources = Sources::read(&host.invocation().project().unwrap()).unwrap();
    assert!(!sources.partial(), "{:?}", sources.issues);
    assert_eq!(sources.files.len(), 11);
    assert_eq!(names(&host), ["net/http GET /books → list"]);
    assert!(
        sources
            .omission("/project/docs/v2/v2_docs.go", "docs/v2/v2_docs.go")
            .contains("generated")
    );
}

#[test]
fn large_packages_do_not_crowd_out_route_files() {
    let host = project(&[
        (
            "start.go",
            "package api\nimport \"net/http\"\nvar router = http.NewServeMux()",
        ),
        (
            "z.go",
            "package api\nfunc init() { router.HandleFunc(\"GET /after\", show) }",
        ),
        (
            "zshow.go",
            "package api\nimport \"net/http\"\nfunc show(w http.ResponseWriter, r *http.Request) {}",
        ),
    ]);
    let filler = format!(
        "package api\n// {}\n",
        "a".repeat(192 * 1024 - "package api\n// \n".len())
    );
    for i in 0..13 {
        host.add_file(&format!("catalog{i}.go"), &filler);
    }
    let sources = Sources::read(&host.invocation().project().unwrap()).unwrap();
    assert!(sources.partial());
    assert!(sources.files.iter().map(|f| f.text.len()).sum::<usize>() <= 2 * 1024 * 1024);
    assert_eq!(names(&host), ["net/http GET /after → show"]);
    run(&host, "find", &["GET /after", "handler"]);
    assert_eq!(
        host.opened_locations(),
        [("/project/zshow.go".into(), 2, 5)]
    );
}

#[test]
fn conflict_search_finds_late_duplicates_among_unrelated_paths() {
    let mut source =
        String::from("package api\nimport \"net/http\"\nfunc setup(m *http.ServeMux) {\n");
    for i in 0..1500 {
        source.push_str(&format!("m.HandleFunc(\"GET /shops/{i}\", shop)\n"));
    }
    source.push_str("m.HandleFunc(\"GET /z\", first)\nm.HandleFunc(\"GET /z\", second)\n}");
    let host = project(&[("routes.go", &source)]);
    let sources = Sources::read(&host.invocation().project().unwrap()).unwrap();
    let code = Code::new(&sources.files);
    let routes = analyze(&code);
    let (pairs, limited) = conflict::find(&routes.list);
    assert_eq!(routes.list.len(), 1502);
    assert_eq!(pairs.len(), 1);
    assert_eq!(pairs[0].example.as_deref(), Some("GET /z"));
    assert!(!limited);
}

#[test]
fn open_buffers_and_partial_results() {
    let host = project(&[
        (
            "main.go",
            "package api\nimport \"net/http\"\nfunc init(){http.HandleFunc(\"/old\", h)}",
        ),
        ("broken.go", "package api\nfunc incomplete("),
    ]);
    host.open_editor(
        "/project/main.go",
        "go",
        "package api\nimport \"net/http\"\nfunc init(){http.HandleFunc(\"/new\", h)}",
        &[],
    );
    assert_eq!(names(&host), ["net/http * /new → h"]);
    for mode in ["list", "conflicts"] {
        let response = sidebar(&host, serde_json::json!({"op":mode,"token":1}));
        assert_eq!(response["partial"], true);
        assert!(
            response["issues"][0]
                .as_str()
                .unwrap()
                .contains("broken.go")
        );
        assert!(!response.to_string().contains("/project"));
    }
    let response = run(&host, "find", &["GET /old?secret=hidden"]).unwrap();
    assert!(response.contains("skipped"));
    assert!(!response.contains("hidden"));
    assert!(host.opened_locations().is_empty());
}

#[test]
fn file_search_explains_omissions_and_recovers_after_a_fix() {
    let host = project(&[
        ("bad.go", "package api\nfunc incomplete("),
        ("fixture_test.go", "package api"),
        (
            "large.go",
            &format!("package api\n// {}", "x".repeat(256 << 10)),
        ),
        (
            "gen.go",
            "// Code generated by test. DO NOT EDIT.\npackage api",
        ),
        (
            "other.go",
            "package api\nimport \"net/http\"\nfunc init() { http.HandleFunc(\"/ok\", show) }",
        ),
    ]);
    for (name, reason) in [
        ("bad.go", "parse"),
        ("fixture_test.go", "test"),
        ("large.go", "256 KiB"),
        ("gen.go", "generated"),
    ] {
        host.select_paths(&[&format!("/project/{name}")]);
        assert_eq!(run(&host, "file", &[]), None);
        let msg = &host.view_messages().pop().unwrap().1;
        let response: serde_json::Value = serde_json::from_str(msg).unwrap();
        assert_eq!(response["selection"], "file");
        assert_eq!(response["file"], name);
        assert!(
            response["empty"].as_str().unwrap().contains(reason),
            "{msg}"
        );
        assert_eq!(response["total"], 1);
        assert_eq!(response["routes"], serde_json::json!([]));
    }
    let mut plugin = GoEndpoints::default();
    let project = host.invocation().project().unwrap();
    assert!(plugin.sources.refresh(&project).unwrap().partial());
    host.add_file("bad.go", "package api\nfunc show() {}");
    host.add_file("large.go", "package api");
    assert!(!plugin.sources.refresh(&project).unwrap().partial());
    assert_eq!(
        sidebar(&host, serde_json::json!({"op":"list","token":1}))["partial"],
        false
    );
}

#[test]
fn mismatches_explain_the_method_host_or_trailing_slash_without_repeating_input() {
    let host = project(&[(
        "routes.go",
        r#"package books
import "net/http"
func setup(m *http.ServeMux) {
    m.HandleFunc("GET /items/{id}", get)
    m.HandleFunc("GET inventory.test/books", list)
    m.HandleFunc("POST /jobs/{$}", create)
}
"#,
    )]);
    for (input, message) in [
        ("POST /items/abc?secret=hidden", "GET, HEAD"),
        ("GET https://hidden@other.test/books", "different host"),
        ("POST /jobs?hidden", "Add a trailing slash"),
        ("GET /items/abc/#hidden", "Remove the trailing slash"),
    ] {
        let response = run(&host, "find", &[input]).unwrap();
        assert!(response.contains(message), "{input}: {response}");
        assert!(!response.contains("hidden"));
    }
    assert!(host.opened_locations().is_empty());
}

#[test]
fn find_prioritizes_host_then_method_then_specific_path() {
    let host = project(&[(
        "routes.go",
        r#"package api
import "net/http"
func setup(m *http.ServeMux) {
    m.HandleFunc("HEAD /items/latest", anyHost)
    m.HandleFunc("GET api.example.test/items/{item}", hosted)
    m.HandleFunc("HEAD api.example.test/items/{item}", hostedHead)
    m.HandleFunc("HEAD api.example.test/items/latest", hostedLatest)
}
"#,
    )]);
    for i in ["0", "1", "2", "3"] {
        run(
            &host,
            "find",
            &[
                "HEAD http://api.example.test/items/latest",
                i,
                "registration",
            ],
        );
    }
    let lines: Vec<_> = host
        .opened_locations()
        .into_iter()
        .map(|(_, l, _)| l)
        .collect();
    assert_eq!(lines, [6, 5, 4, 3]);
}

#[test]
fn http_patterns_hosts_aliases_and_mux_mounts() {
    let host = project(&[(
        "routes.go",
        r#"package app
import web "net/http"
const version = "/v1"
func setup() {
    mux := web.NewServeMux()
    mux.HandleFunc(web.MethodGet + " example.test" + version + "/{id}", show)
    web.Handle("/health", web.HandlerFunc(health))
    web.DefaultServeMux.HandleFunc("POST /login/{$}", func(w web.ResponseWriter, r *web.Request) {})
    var child web.ServeMux
    mux.Handle("/admin/", web.StripPrefix("/admin", &child))
    child.HandleFunc(`DELETE /users/{path...}`, remove)
}
func show() {}
func health() {}
"#,
    )]);
    assert_eq!(
        names(&host),
        [
            "net/http DELETE /admin/users/{path} → remove",
            "net/http * /health → health",
            "net/http POST /login/ → inline function",
            "net/http GET /v1/{id} → show",
        ]
    );
    assert!(
        run(&host, "find", &["GET http://wrong.test/v1/12"])
            .unwrap()
            .starts_with("No route")
    );
    assert!(
        run(&host, "find", &["POST /v1/99"])
            .unwrap()
            .contains("GET")
    );
    run(
        &host,
        "find",
        &["HEAD https://example.test:443/v1/42?q=1", "handler"],
    );
    run(&host, "find", &["POST /login/", "handler"]);
    assert_eq!(
        host.opened_locations(),
        [
            ("/project/routes.go".into(), 12, 5),
            ("/project/routes.go".into(), 7, 54)
        ]
    );
}

#[test]
fn router_helpers_keep_each_calls_paths_handlers_and_middleware_together() {
    let host = project(&[
        (
            "api/setup.go",
            r#"package api
import ("github.com/gin-gonic/gin")
func Register(g *gin.RouterGroup, base, resource string, auth, show gin.HandlerFunc) {
    section := g.Group(base, auth)
    mount(section, resource, show)
}
func mount(g *gin.RouterGroup, name string, h gin.HandlerFunc) {
    g.GET("/"+name+"/:id", h)
}
"#,
        ),
        (
            "z.go",
            r#"package main
import ("example.test/api"; "github.com/gin-gonic/gin")
const version = "/v1"
type Books struct{}
func (b *Books) Read() { load() }
func load() {}
func private() {}
func public() {}
func review() {}
func setup() {
    app := gin.New()
    b := &Books{}
    api.Register(app.Group(version), "/internal", "draft", private, b.Read)
    api.Register(app.Group("/v2"), "/external", "review", public, func(c *gin.Context) { review() })
    api.Register(app.Group("/v3"), path(), "dynamic", public, b.Read)
}
"#,
        ),
    ]);
    assert_eq!(
        names(&host),
        [
            "Gin GET /v1/internal/draft/{id} → b.Read",
            "Gin GET /v2/external/review/{id} → inline function",
        ]
    );
    let sources = Sources::read(&host.invocation().project().unwrap()).unwrap();
    let code = Code::new(&sources.files);
    let routes = analyze(&code);
    assert!(!routes.partial);
    for (r, mw, line, call, outer) in [
        (&routes.list[0], "private", 4, "load", 12),
        (&routes.list[1], "public", 13, "review", 13),
    ] {
        assert_eq!(r.middleware.len(), 1);
        assert_eq!(r.middleware[0].label, mw);
        assert_eq!(r.handler.location.as_ref().unwrap().range.start.line, line);
        assert_eq!(r.handler.calls_at(&code, None).list[0].0, call);
        assert!(
            r.setup
                .iter()
                .any(|loc| loc.path.ends_with("/z.go") && loc.range.start.line == outer)
        );
        assert!(r.endpoint.location.path.ends_with("/api/setup.go"));
    }
    run(&host, "find", &["GET /v1/internal/draft/32", "handler"]);
    run(&host, "find", &["GET /v2/external/review/32", "call:0"]);
    assert_eq!(
        host.opened_locations()
            .iter()
            .map(|(_, l, _)| *l)
            .collect::<Vec<_>>(),
        [4, 8]
    );
}

#[test]
fn repeated_factory_calls_do_not_share_later_registrations() {
    let host = project(&[(
        "routes.go",
        r#"package api
import "net/http"
func build() *http.ServeMux {
    r := http.NewServeMux()
    r.HandleFunc("/status", ready)
    return r
}
func routes() {
    a := build()
    a.HandleFunc("/one", first)
    b := build()
    b.HandleFunc("/two", second)
    root := http.NewServeMux()
    root.Handle("/a/", http.StripPrefix("/a", a))
    root.Handle("/b/", http.StripPrefix("/b", b))
}
"#,
    )]);
    assert_eq!(
        names(&host),
        [
            "net/http * /a/one → first",
            "net/http * /a/status → ready",
            "net/http * /b/status → ready",
            "net/http * /b/two → second",
        ]
    );
}

#[test]
fn repeated_helper_calls_share_the_parent_only_for_conflicts() {
    let host = project(&[(
        "routes.go",
        r#"package p
import "net/http"
func register(m *http.ServeMux, path string, h http.HandlerFunc) {
    m.HandleFunc("GET "+path, h)
}
func first() {}
func second() {}
func other() {}
func setup() {
    main := http.NewServeMux()
    register(main,"/shops/{id}",first)
    register(main,"/{kind}/featured",second)
    register(http.NewServeMux(),"/shops/{id}",other)
}
"#,
    )]);
    let sources = Sources::read(&host.invocation().project().unwrap()).unwrap();
    let code = Code::new(&sources.files);
    let routes = analyze::registrations(&code);
    assert_eq!(routes.list.len(), 3);
    let (pairs, limited) = conflict::find(&routes.list);
    assert!(!limited);
    assert_eq!(pairs.len(), 1);
    assert_eq!(pairs[0].example.as_deref(), Some("GET /shops/featured"));
    // Both registrations point to the exact same HandleFunc line. Navigate to
    // the two calls that supplied different patterns instead.
    run(&host, "conflicts", &["0", "0"]);
    run(&host, "conflicts", &["0", "1"]);
    let mut lines: Vec<_> = host.opened_locations().iter().map(|(_, l, _)| *l).collect();
    lines.sort();
    assert_eq!(lines, [10, 11]);
}

#[test]
fn factory_conflicts_are_checked_inside_each_child_before_mount_filtering() {
    let host = project(&[(
        "routes.go",
        r#"package p
import "net/http"
func build(name string) *http.ServeMux {
    m := http.NewServeMux()
    m.HandleFunc("GET /"+name+"/{id}", show)
    m.HandleFunc("GET /{kind}/about", info)
    return m
}
func setup() {
    m := http.NewServeMux()
    m.Handle("POST /api/", http.StripPrefix("/api", build("book")))
    m.Handle("/private/", build("order"))
}
"#,
    )]);
    let sources = Sources::read(&host.invocation().project().unwrap()).unwrap();
    let code = Code::new(&sources.files);
    let routes = analyze::registrations(&code);
    let (pairs, limited) = conflict::find(&routes.list);
    assert!(!limited);
    let mut examples: Vec<_> = pairs
        .iter()
        .map(|p| p.example.as_deref().unwrap())
        .collect();
    examples.sort();
    assert_eq!(examples, ["GET /book/about", "GET /order/about"]);
    assert_eq!(routes.list.len(), 6);
}

#[test]
fn reverse_search_preserves_bound_callbacks_in_reused_inline_handlers() {
    let host = project(&[(
        "routes.go",
        r#"package p
import "net/http"
func setup() {
    m := http.NewServeMux()
    setupRoute(m,"/books",books)
    setupRoute(m,"/movies",movies)
}
func setupRoute(m *http.ServeMux, path string, work func()) {
    m.HandleFunc(path, func(w http.ResponseWriter, r *http.Request) { work() })
}
func books() { readBook() }
func movies() { readMovie() }
func readBook() {}
func readMovie() {}
"#,
    )]);
    let sources = Sources::read(&host.invocation().project().unwrap()).unwrap();
    let code = Code::new(&sources.files);
    let routes = analyze(&code);
    for (q, path) in [
        ("books", "/books"),
        ("movies", "/movies"),
        ("readmovie", "/movies"),
        ("readbook", "/books"),
    ] {
        let (found, _) = search::by_code(
            &code,
            &routes.list,
            "/project",
            search::CodeQuery::Text(q),
            &mut false,
        );
        assert_eq!(
            found
                .iter()
                .map(|&i| routes.list[i].endpoint.path.as_str())
                .collect::<Vec<_>>(),
            [path],
            "{q}"
        );
    }
}

#[test]
fn repeated_expansion_is_bounded_even_for_branching_helpers() {
    let mut source = String::from(
        "package p\nimport \"net/http\"\nfunc main(){ f0(http.NewServeMux(),\"/base\") }\n",
    );
    for i in 0..21 {
        let next = i + 1;
        source.push_str(&format!("func f{i}(r *http.ServeMux, base string) {{ f{next}(r,base+\"/a\"); f{next}(r,base+\"/b\") }}\n"));
    }
    source.push_str("func f21(r *http.ServeMux, base string) {r.HandleFunc(base,h)}");
    let host = project(&[("routes.go", &source)]);
    let sources = Sources::read(&host.invocation().project().unwrap()).unwrap();
    let code = Code::new(&sources.files);
    let routes = analyze(&code);
    assert!(routes.partial);
    assert!(!routes.list.is_empty() && routes.list.len() < 1024);
    assert!(
        routes
            .list
            .iter()
            .all(|r| r.endpoint.path.starts_with("/base/"))
    );
}

#[test]
fn router_arguments_are_the_same_mux_when_mounting_existing_children() {
    let host = project(&[(
        "routes.go",
        r#"package p
import "net/http"
func attach(root, child *http.ServeMux, base string) {
    root.Handle(base+"/", http.StripPrefix(base,child))
}
func setup() {
    root, child := http.NewServeMux(), http.NewServeMux()
    child.HandleFunc("/status", ready)
    attach(root,child,"/v1")
    attach(root,child,"/v2")
    child.HandleFunc("/ping", ping)
}
"#,
    )]);
    assert_eq!(
        names(&host),
        [
            "net/http * /v1/ping → ping",
            "net/http * /v1/status → ready",
            "net/http * /v2/ping → ping",
            "net/http * /v2/status → ready",
        ]
    );
    run(&host, "find", &["/v1/ping", "setup:1"]);
    run(&host, "find", &["/v2/ping", "setup:1"]);
    assert_eq!(
        host.opened_locations(),
        [
            ("/project/routes.go".into(), 8, 4),
            ("/project/routes.go".into(), 9, 4)
        ]
    );
}

#[test]
fn shared_mux_registrations_only_count_the_bound_calls() {
    let host = project(&[(
        "routes.go",
        r#"package p
import "net/http"
var shared = http.NewServeMux()
func inner(m *http.ServeMux, base string) {
    http.HandleFunc("/debug", debug)
    shared.HandleFunc("/health", health)
    m.HandleFunc(base+"/status", report)
}
func register(m *http.ServeMux, base string) { inner(m, base) }
func build() *http.ServeMux {
    m := http.NewServeMux()
    register(m,"/v1")
    return m
}
"#,
    )]);
    assert_eq!(
        names(&host),
        [
            "net/http * /debug → debug",
            "net/http * /health → health",
            "net/http * /v1/status → report",
        ]
    );
}

#[test]
fn default_mux_helpers_preserve_each_registration_and_call_site() {
    let host = project(&[(
        "api.go",
        r#"package p
import h "net/http"
func show() {}
func save() {}
func route(path string, handler h.HandlerFunc) {
    h.HandleFunc(path, handler)
}
func main() {
    route("GET /files/{name}", show)
    route("POST /files/{name}", save)
}
"#,
    )]);
    assert_eq!(
        names(&host),
        [
            "net/http GET /files/{name} → show",
            "net/http POST /files/{name} → save",
        ]
    );
    run(&host, "find", &["POST /files/x", "setup:0"]);
    assert_eq!(host.opened_locations(), [("/project/api.go".into(), 9, 4)]);
}

#[test]
fn unbound_helpers_keep_their_literal_routes_without_ghost_roots_or_recursive_expansion() {
    let host = project(&[(
        "routes.go",
        r#"package p
import "net/http"
func known(m *http.ServeMux, base string) {
    m.HandleFunc("/fixed", fixed)
    m.HandleFunc(base+"/detail", detail)
}
func unused(m *http.ServeMux, unknown string) {
    m.HandleFunc("/standalone", standalone)
    m.HandleFunc(unknown, ignored)
}
func cycle(m *http.ServeMux, path string) {
    m.HandleFunc(path, once)
    cycle(m, path+"/again")
}
func setup() {
    sub := http.NewServeMux()
    known(sub,"/users")
    root := http.NewServeMux()
    root.Handle("/api/",http.StripPrefix("/api",sub))
    cycle(root,"/recursive")
}
"#,
    )]);
    assert_eq!(
        names(&host),
        [
            "net/http * /api/fixed → fixed",
            "net/http * /api/users/detail → detail",
            "net/http * /recursive → once",
            "net/http * /standalone → standalone",
        ]
    );
    let sources = Sources::read(&host.invocation().project().unwrap()).unwrap();
    let code = Code::new(&sources.files);
    assert!(analyze(&code).partial);
}

#[test]
fn gin_groups_and_typed_helper_resolve_across_packages() {
    let host = project(&[
        (
            "main.go",
            r#"package main
import (
    g "github.com/gin-gonic/gin"
    "example.test/web"
)
func main() {
    r := g.Default()
    r.Use(trace)
    api := r.Group(web.Root, auth)
    web.Register(api)
    r.Group("/v2").GET("/info", info)
}
func trace() {}
func auth() {}
"#,
        ),
        (
            "web/routes.go",
            r#"package web
import "github.com/gin-gonic/gin"
func Register(g *gin.RouterGroup) {
    h := &Handler{}
    people := g.Group("/people")
    people.Use(audit)
    people.GET("/:id", validate, h.Show)
    people.Any("/actions/*path", h.Action)
}
func audit() {}
func validate() {}
"#,
        ),
        (
            "web/handler.go",
            r#"package web
const Root = version + "/api"
const version = "/v1"
type Handler struct { service *Service }
type Service struct { repo *Store }
type Store struct{}
func (h *Handler) Show() { h.service.Load() }
func (h *Handler) Action() {}
func (s *Service) Load() { return s.repo.Lookup() }
func (s *Store) Lookup() {}
func (s *Store) Show() {}
"#,
        ),
    ]);
    assert_eq!(
        names(&host),
        [
            "Gin * /v1/api/people/actions/{path} → h.Action",
            "Gin GET /v1/api/people/{id} → h.Show",
            "Gin GET /v2/info → info",
        ]
    );
    let url = "GET https://localhost/v1/api/people/391";
    for target in [
        "handler",
        "registration",
        "middleware:0",
        "middleware:1",
        "middleware:2",
        "middleware:3",
        "call:0",
        "call:1",
    ] {
        assert_eq!(run(&host, "find", &[url, target]), None);
    }
    let files: Vec<_> = host
        .opened_locations()
        .into_iter()
        .map(|(p, l, _)| (p, l))
        .collect();
    assert_eq!(
        files,
        [
            ("/project/web/handler.go".into(), 6),
            ("/project/web/routes.go".into(), 6),
            ("/project/main.go".into(), 12),
            ("/project/main.go".into(), 13),
            ("/project/web/routes.go".into(), 9),
            ("/project/web/routes.go".into(), 10),
            ("/project/web/handler.go".into(), 8),
            ("/project/web/handler.go".into(), 9),
        ]
    );
}

#[test]
fn chi_scopes_mounted_factory_and_regex_constraints() {
    let host = project(&[
        (
            "api/router.go",
            r#"package api
import (
    "github.com/go-chi/chi/v5"
    "net/http"
)
func Routes() http.Handler {
    r := chi.NewRouter()
    r.Use(auth)
    r.Route("/orgs/{orgID}", func(r chi.Router) {
        r.Group(func(g chi.Router) {
            g.With(validate).MethodFunc(http.MethodPut, "/{id:[0-9]{2,3}}", update)
        })
        r.Get("/stats", stats)
    })
    r.Handle("/*", fallback)
    return r
}
"#,
        ),
        (
            "main.go",
            r#"package main
import (
    c "github.com/go-chi/chi/v5"
    "example.test/api"
)
func main() {
    r := c.NewMux()
    r.Mount("/api/v1", api.Routes())
    r.Route("/public", Public)
}
func Public(r c.Router) { r.Get("/hello", hello) }
"#,
        ),
    ]);
    assert_eq!(
        names(&host),
        [
            "Chi GET /api/v1/orgs/{orgID}/stats → stats",
            "Chi PUT /api/v1/orgs/{orgID}/{id} → update",
            "Chi * /api/v1/{wildcard} → fallback",
            "Chi GET /public/hello → hello",
        ]
    );
    run(
        &host,
        "find",
        &["PUT /api/v1/orgs/joe/12", "0", "middleware:1"],
    );
    run(&host, "find", &["PUT /api/v1/orgs/joe/s", "registration"]);
    assert_eq!(host.opened_locations()[0].1, 10);
    assert_eq!(host.opened_locations()[1].1, 14);
}

#[test]
fn echo_and_fiber_preserve_handler_order_and_multiple_mounts() {
    let host = project(&[(
        "app.go",
        r#"package app
import (
    "github.com/labstack/echo/v4"
    "github.com/gofiber/fiber/v2"
    v3 "github.com/gofiber/fiber/v3"
    "net/http"
)
func setup() {
    e := echo.New()
    g := e.Group("/v1", auth).Group("/items")
    g.Match([]string{http.MethodGet, "PATCH"}, "/:id", show, audit)
    g.Add("POST", "", create)
    a := fiber.New()
    b := fiber.New()
    a.Mount("/one", b)
    a.Mount("/two", b)
    b.Group("/things").Get("/:id?", auth, find)
    a.Route("/people", func(r fiber.Router) { r.All("/*", fallback) })
    newer := v3.New()
    newer.Post("/upload", auth, upload)
}
"#,
    )]);
    assert_eq!(
        names(&host),
        [
            "Fiber GET /one/things/{id} → find",
            "Fiber * /people/{wildcard} → fallback",
            "Fiber GET /two/things/{id} → find",
            "Fiber POST /upload → upload",
            "Echo POST /v1/items → create",
            "Echo GET /v1/items/{id} → show",
            "Echo PATCH /v1/items/{id} → show",
        ]
    );
}

#[test]
fn skip_lookalikes_unknown_prefix_and_malformed_sources() {
    let host = project(&[
        (
            "api.go",
            r#"package api
import (
    "net/http"
    "github.com/gin-gonic/gin"
    "example.test/other"
)
func setup(client *http.Client, fake *other.Engine) {
    r := gin.New()
    // r.GET("/comment", show)
    _ = `r.GET("/quoted", show)`
    fake.GET("/fake", show)
    http.Get("/outbound")
    client.Get("/client")
    http.HandleFunc("GET bad path", show)
    r.GET(dynamic(), show)
    r.Group(prefix()).GET("/unknown", show)
    {
        r := other.New()
        r.GET("/shadow", show)
    }
    r.GET("/ok", show)
    r = other.Router()
    r.GET("/reassigned", show)
}
"#,
        ),
        (
            "api_test.go",
            "package api\nimport \"net/http\"\nfunc demo(){ http.HandleFunc(\"/test\", h) }",
        ),
        (
            "foo/vendor/x/server.go",
            "package x\nimport \"net/http\"\nfunc demo(){ http.HandleFunc(\"/vendor\", h) }",
        ),
        ("broken.go", "package api\nfunc setup("),
        (
            "gen.go",
            "// Code generated by tool. DO NOT EDIT.\npackage api\nimport \"net/http\"\nfunc gen(){http.HandleFunc(\"/gen\", h)}",
        ),
    ]);
    assert_eq!(names(&host), ["Gin GET /ok → show"]);
}

#[test]
fn concrete_conflict_examples_match_serve_mux_panics() {
    for line in include_str!("../tests/routers/conflicts.txt")
        .lines()
        .filter(|s| !s.starts_with('#'))
    {
        let fields: Vec<_> = line.split('|').collect();
        let [a, b, expected] = fields[..] else {
            panic!("{line}")
        };
        for (one, two) in [(a, b), (b, a)] {
            let src = format!(
                r#"package demo
import "net/http"
func build(m *http.ServeMux) {{
    m.HandleFunc("{one}", first)
    m.HandleFunc("{two}", second)
}}
"#
            );
            let host = project(&[("routes.go", &src)]);
            let sources = Sources::read(&host.invocation().project().unwrap()).unwrap();
            let code = Code::new(&sources.files);
            let routes = analyze(&code);
            assert_eq!(routes.list.len(), 2, "{line}");
            let (pairs, limited) = conflict::find(&routes.list);
            assert!(!limited);
            if expected == "-" {
                assert!(pairs.is_empty(), "{line}");
            } else {
                assert_eq!(pairs.len(), 1, "{line}");
                assert_eq!(pairs[0].example.as_deref(), Some(expected), "{line}");
                let req = Request::parse(expected).unwrap();
                for r in &routes.list {
                    assert!(
                        r.pattern
                            .matches(&req, r.endpoint.method.as_deref(), r.host.as_deref()),
                        "{line}"
                    );
                }
            }
        }
    }
}

#[test]
fn conflicts_use_registration_patterns_even_for_delegated_or_unreachable_routes() {
    let host = project(&[(
        "routes.go",
        r#"package books
import "net/http"
func setup() {
    shelf, books := http.NewServeMux(), http.NewServeMux()
    shelf.Handle("GET /shelf/", http.StripPrefix("/shelf", books))
    shelf.Handle("GET /shelf/", http.StripPrefix("/shelf", http.NewServeMux()))
    books.HandleFunc("/public", public)
    books.HandleFunc("GET /public", special)
    books.HandleFunc("POST /{author}/about", first)
    books.HandleFunc("POST /books/{id}", second)
}
"#,
    )]);
    for (a, b) in [("0", "0"), ("0", "1"), ("1", "0"), ("1", "1")] {
        run(&host, "conflicts", &[a, b]);
    }
    let mut lines: Vec<_> = host.opened_locations().iter().map(|(_, l, _)| *l).collect();
    lines.sort();
    assert_eq!(lines, [4, 5, 8, 9]);
}

#[test]
fn many_dynamic_paths_still_reveal_a_late_conflict() {
    let mut input =
        String::from("package api\nimport \"net/http\"\nfunc setup(m *http.ServeMux) {\n");
    for i in 0..1800 {
        input.push_str(&format!("m.HandleFunc(\"GET /shops/{i}/{{id}}\", shop)\n"));
    }
    input.push_str(
        "m.HandleFunc(\"GET /z/aa/{id}\", first)\nm.HandleFunc(\"GET /z/{name}/bb\", second)\n}",
    );
    let host = project(&[("routes.go", &input)]);
    let sources = Sources::read(&host.invocation().project().unwrap()).unwrap();
    let code = Code::new(&sources.files);
    let routes = analyze(&code);
    let (pairs, limited) = conflict::find(&routes.list);
    assert_eq!(routes.list.len(), 1802);
    assert_eq!(pairs.len(), 1);
    assert_eq!(pairs[0].example.as_deref(), Some("GET /z/aa/bb"));
    assert!(!limited);
}

#[test]
fn conflict_search_distinguishes_delegation_from_shared_registrations() {
    let host = project(&[(
        "main.go",
        r#"package demo
import "net/http"
func routes() {
    root, sub := http.NewServeMux(), http.NewServeMux()
    root.Handle("/api/", http.StripPrefix("/api", sub))
    root.HandleFunc("GET /api/{id}", outside)
    sub.HandleFunc("GET /{id}", inside)
    root.HandleFunc("GET /{kind}/about", first)
    more(root)
}
func more(m *http.ServeMux) {
    m.HandleFunc("GET /shops/{id}", second)
}
"#,
    )]);
    let sources = Sources::read(&host.invocation().project().unwrap()).unwrap();
    let code = Code::new(&sources.files);
    let routes = analyze(&code);
    let (pairs, limited) = conflict::find(&routes.list);
    assert!(!limited);
    assert_eq!(pairs.len(), 2);
    let mut examples: Vec<_> = pairs
        .iter()
        .map(|p| p.example.as_deref().unwrap())
        .collect();
    examples.sort();
    assert_eq!(examples, ["GET /api/about", "GET /shops/about"]);
    run(&host, "conflicts", &["0", "0"]);
    assert_eq!(host.opened_locations().len(), 1);
}

#[test]
fn repeated_patterns_are_scoped_to_the_same_router() {
    let host = project(&[(
        "routes.go",
        r#"package api
import "net/http"
func setup() {
    public, private := http.NewServeMux(), http.NewServeMux()
    public.HandleFunc("GET /users/{id}", show)
    public.HandleFunc("GET /users/{name}", another)
    private.HandleFunc("GET /users/{key}", internal)
    private.HandleFunc("POST /users/{key}", create)
}
"#,
    )]);
    let sources = Sources::read(&host.invocation().project().unwrap()).unwrap();
    let code = Code::new(&sources.files);
    let routes = analyze(&code);
    let picks = route_items(&routes.list.iter().collect::<Vec<_>>(), "/project");
    assert_eq!(picks.len(), 4);
    let repeated: Vec<_> = picks
        .iter()
        .filter(|item| {
            item.description
                .as_ref()
                .unwrap()
                .contains("2 with same pattern")
        })
        .map(|item| item.label.as_str())
        .collect();
    assert_eq!(repeated, ["GET /users/{id}", "GET /users/{name}"]);
}

#[test]
fn ambiguity_and_utf16_navigation_with_only_project_read() {
    let host = project(&[(
        "router.go",
        r#"package main
import "github.com/gin-gonic/gin"
func main() {
    r := gin.New()
    /*🌍*/ r.GET("/users/:id", show)
    r.GET("/users/:user", alternate)
    r.GET("/users/me", profile)
}
"#,
    )]);
    let sources = Sources::read(&host.invocation().project().unwrap()).unwrap();
    let code = Code::new(&sources.files);
    let routes = analyze(&code);
    let picks = route_items(&routes.list.iter().collect::<Vec<_>>(), "/project");
    assert!(
        picks[1]
            .description
            .as_ref()
            .unwrap()
            .contains("2 with same pattern")
    );
    assert_eq!(
        routes.list[1].endpoint.location.range.start,
        Position::new(4, 13)
    );
    assert_eq!(
        routes.list[1].endpoint.location.range.end,
        Position::new(4, 16)
    );
    run(&host, "find", &["GET /users/me", "0", "registration"]);
    run(&host, "browse", &["1", "registration"]);
    assert_eq!(
        host.opened_locations(),
        [
            ("/project/router.go".into(), 6, 6),
            ("/project/router.go".into(), 4, 13)
        ]
    );
    assert_eq!(run(&host, "find", &[]), None);
    assert!(
        run(&host, "find", &["bad input"])
            .unwrap()
            .contains("HTTP URL")
    );
    assert_eq!(host.opened_locations().len(), 2);
}
