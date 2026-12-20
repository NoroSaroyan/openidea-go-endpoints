const ENDPOINTS_ID: &str = "norosaroyan.go-endpoints";

fn endpoints_fixture() -> Fixture {
    let f = fixture(Limits::default());
    let archive = PathBuf::from(std::env::var("GO_ENDPOINTS_ARCHIVE").unwrap());
    let dir = f.host.unpack_package(&archive).unwrap();
    let info = f.install(&dir);
    f.host.release_package_preview(&dir);
    assert!(info.error.is_none(), "{:?}", info.error);
    f
}

fn sidebar_reply(f: &Fixture) -> serde_json::Value {
    f.take_events()
        .into_iter()
        .find_map(|(_, e)| match e {
            PluginEvent::ViewMessage {
                plugin_id,
                view,
                message,
            } if plugin_id == ENDPOINTS_ID && view == "routes" => {
                Some(serde_json::from_str(&message).unwrap())
            }
            _ => None,
        })
        .expect("sidebar reply")
}

fn sidebar_event(f: &Fixture, body: serde_json::Value) {
    f.host
        .view_event(
            ENDPOINTS_ID,
            "routes",
            ide_plugin::ViewEvent::Message {
                text: body.to_string(),
            },
            f.inv(),
        )
        .unwrap();
}

#[test]
fn go_endpoints_package_tool_window() {
    use serde_json::json;
    let f = endpoints_fixture();
    let id = ENDPOINTS_ID;
    let views = f.host.ui_items("views");
    let panel = views
        .iter()
        .find(|item| item.plugin_id == id && item.key == "routes")
        .expect("Go Endpoints needs a visible tool window before its first command");
    assert_eq!(panel.decl["title"], "Go Endpoints");
    assert_eq!(panel.decl["location"], "right");
    assert_eq!(panel.decl["web"], "web/index.html");
    assert!(panel.decl.get("when").is_none_or(|v| v.is_null()));
    let menus = f.host.ui_items("menus");
    for menu in ["tools", "mainToolbar", "editor.context"] {
        assert!(
            menus.iter().any(|m| m.plugin_id == id
                && m.decl["menu"] == menu
                && m.decl["command"] == "show"),
            "{menu}"
        );
    }
    assert!(menus.iter().any(|m| m.plugin_id == id
        && m.decl["menu"] == "editor.context"
        && m.decl["command"] == "selection"));
    assert!(menus.iter().any(|m| m.plugin_id == id
        && m.decl["menu"] == "editor.context"
        && m.decl["command"] == "related"));
    for menu in ["editor.context", "projectView.context", "editorTab.context"] {
        assert!(
            menus.iter().any(|m| m.plugin_id == id
                && m.decl["menu"] == menu
                && m.decl["command"] == "file"),
            "{menu}"
        );
    }
    let file = f.project.join("src/routes.go");
    let sample = r#"package books
import ("net/http")
func routes() *http.ServeMux {
    m := http.NewServeMux()
    m.HandleFunc("GET /users/{id}", show)
    m.HandleFunc("POST /accounts", save)
    return m
}
func show(w http.ResponseWriter, r *http.Request) { load() }
func load() {}
func save(w http.ResponseWriter, r *http.Request) {}
"#;
    std::fs::write(&file, sample).unwrap();
    assert_eq!(f.run(id, "show", None).unwrap(), None);
    assert!(f.take_events().iter().any(|(_,e)|matches!(e,PluginEvent::RevealView {plugin_id,view} if plugin_id==id && view=="routes")));
    sidebar_event(&f, json!({"op":"list","token":1}));
    let first = sidebar_reply(&f);
    assert_eq!(first["token"], 1);
    assert_eq!(first["routes"].as_array().unwrap().len(), 2);
    let row = &first["routes"][1];
    assert_eq!(row["path"], "/users/{id}");
    assert_eq!(row["method"], "GET");
    assert_eq!(row["handler"], "show");
    assert_eq!(row["source"], "src/routes.go:5");
    assert_eq!(row["handlerAt"], "src/routes.go:9:6");
    assert!(row["resolved"].as_bool().unwrap());
    let revision = &first["revision"];
    sidebar_event(
        &f,
        json!({"op":"details","token":2,"revision":revision,"index":row["index"]}),
    );
    let expanded = sidebar_reply(&f);
    assert_eq!(expanded["items"].as_array().unwrap().len(), 3);
    for (action, line) in [("handler", 8), ("registration", 4), ("call:0", 9)] {
        assert!(
            expanded["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|i| i["key"] == action)
        );
        sidebar_event(
            &f,
            json!({"op":"open","token":3,"index":row["index"],"revision":revision,"key":action}),
        );
        assert!(f.take_events().iter().any(|(_,e)| matches!(e,PluginEvent::OpenLocation {path,line:l,..} if path.0==file && *l==line)));
    }
    sidebar_event(
        &f,
        json!({"op":"request","token":4,"value":"GET https://user:secret@example.net/users/42?token=private"}),
    );
    let request = sidebar_reply(&f);
    assert_eq!(request["routes"], json!([row]));
    assert!(!request.to_string().contains("secret") && !request.to_string().contains("private"));
    sidebar_event(&f, json!({"op":"code","token":5,"value":"load"}));
    let code = sidebar_reply(&f);
    assert_eq!(code["routes"][0]["via"], "Called · load");
    assert_eq!(code["routes"][0]["viaKey"], "call:0");
    sidebar_event(&f, json!({"op":"conflicts","token":6}));
    let conflicts = sidebar_reply(&f);
    assert_eq!(conflicts["pairs"], json!([]));
    std::fs::write(&file, sample.replace("/users/", "/orders/")).unwrap();
    sidebar_event(
        &f,
        json!({"op":"open","token":7,"index":row["index"],"revision":revision,"key":"handler"}),
    );
    let events = f.take_events();
    assert!(
        !events
            .iter()
            .any(|(_, e)| matches!(e, PluginEvent::OpenLocation { .. }))
    );
    assert!(events.iter().any(|(_,e)|matches!(e,PluginEvent::ViewMessage{message,..} if message.contains("stale") && message.contains("/orders/"))));
    std::fs::write(&file, sample).unwrap();
    let mut editor = f.workspace.open("src/routes.go", &[(4, 18, 4, 33)]);
    editor.language = "go".into();
    let doc = ide_plugin::ProviderDocument {
        path: file.clone(),
        language: "go".into(),
        version: 1,
        text: sample.into(),
    };
    let hover = f.host.language_hover_actions(&doc, Some(&f.project));
    assert_eq!(
        hover.len(),
        2,
        "expected actions on both route registrations"
    );
    let (owner, action) = &hover[0];
    assert_eq!(owner, id);
    assert_eq!(action.label, "Show Endpoint Details");
    assert_eq!(action.icon.as_deref(), Some("routes.svg"));
    assert_eq!((action.start_line, action.line, action.end_line), (4, 4, 4));
    let target_editor = EditorContext {
        selections: vec![],
        ..editor.clone()
    };
    let inspect = || {
        f.host.run_command(
            id,
            &action.command,
            action.argument.as_deref(),
            Invocation {
                editor: Some(target_editor.clone()),
                selected_paths: vec![file.clone()],
                ..f.inv()
            },
        )
    };
    inspect().unwrap();
    let inspected = sidebar_reply(&f);
    assert_eq!(inspected["selection"], "line");
    assert_eq!(inspected["routes"][0]["path"], "/users/{id}");
    assert_eq!(
        inspected["routes"][0]["details"]["items"],
        expanded["items"]
    );
    assert_eq!(inspected["routes"].as_array().unwrap().len(), 1);
    f.run_in(&editor, id, "related").unwrap();
    assert!(
        f.take_events()
            .iter()
            .any(|(_, e)| matches!(e,PluginEvent::OpenLocation {path,line:8,..} if path.0==file))
    );
    f.run_in(&editor, id, "selection").unwrap();
    let selection = sidebar_reply(&f);
    assert_eq!(selection["routes"], json!([row]));
    assert_eq!(selection["selection"], "request");
    sidebar_event(
        &f,
        json!({"op":"refresh","token":70,"scope":selection["scope"]}),
    );
    let updated = sidebar_reply(&f);
    assert_eq!(updated["selection"], "request");
    assert_eq!(updated["routes"], selection["routes"]);
    for (line, col, target) in [(4, 26, 8), (8, 52, 4), (9, 8, 4)] {
        let pos = ide_core::Pos::new(line, col);
        editor.selections = vec![ide_core::Range::new(pos, pos)];
        f.run_in(&editor, id, "related").unwrap();
        let events = f.take_events();
        assert!(events.iter().any(|(_,e)|matches!(e,PluginEvent::OpenLocation{path,line,..} if path.0==file && *line==target)));
        assert!(
            !events
                .iter()
                .any(|(_, e)| matches!(e, PluginEvent::RevealView { .. }))
        );
    }
    sidebar_event(
        &f,
        json!({"op":"refresh","token":71,"scope":selection["scope"]}),
    );
    assert_eq!(sidebar_reply(&f)["routes"], selection["routes"]);
    let another = f.project.join("src/extra.go");
    std::fs::write(&another, "package books\nimport \"net/http\"\nfunc init() { http.HandleFunc(\"GET /people\", show) }\n").unwrap();
    f.run_in(&editor, id, "related").unwrap();
    let related = sidebar_reply(&f);
    assert_eq!(related["reverse"], true);
    assert_eq!(related["routes"].as_array().unwrap().len(), 2);
    assert_eq!(related["routes"][0]["viaKey"], "call:0");
    assert_eq!(related["routes"][0]["source"], "src/extra.go:3");
    std::fs::remove_file(another).unwrap();
    sidebar_event(
        &f,
        json!({"op":"refresh","token":72,"scope":related["scope"]}),
    );
    let refreshed = sidebar_reply(&f);
    assert_eq!(refreshed["routes"].as_array().unwrap().len(), 1);
    assert_eq!(refreshed["reverse"], true);
    // A second caller beyond the per-handler budget must prevent a direct jump.
    let extra = f.project.join("src/other.go");
    let long = format!(
        "package books\nimport \"net/http\"\nfunc init() {{ http.HandleFunc(\"GET /more\", more) }}\nfunc more(w http.ResponseWriter, r *http.Request) {{ {} load() }}\n",
        "println(1); ".repeat(520)
    );
    std::fs::write(&extra, long).unwrap();
    f.run_in(&editor, id, "related").unwrap();
    let partial = sidebar_reply(&f);
    assert_eq!(partial["partial"], true);
    assert_eq!(partial["reverse"], true);
    assert_eq!(partial["routes"].as_array().unwrap().len(), 1);
    sidebar_event(&f, json!({"op":"list","token":73}));
    let list = sidebar_reply(&f);
    let route = list["routes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["path"] == "/more")
        .unwrap();
    sidebar_event(
        &f,
        json!({"op":"details","token":74,"index":route["index"],"revision":list["revision"]}),
    );
    let limited = sidebar_reply(&f);
    assert_eq!(limited["callsLimited"], true);
    std::fs::remove_file(extra).unwrap();
    editor.selections = vec![ide_core::Range::new(
        ide_core::Pos::new(8, 52),
        ide_core::Pos::new(8, 56),
    )];
    f.run_in(&editor, id, "selection").unwrap();
    let symbol = sidebar_reply(&f);
    assert_eq!(symbol["selection"], "code");
    assert_eq!(symbol["routes"][0]["via"], "Called · load");
    assert!(symbol.get("byName").is_none());
    let start = sample.lines().nth(4).unwrap().find("show").unwrap() as u32;
    editor.selections = vec![ide_core::Range::new(
        ide_core::Pos::new(4, start),
        ide_core::Pos::new(4, start + 4),
    )];
    f.run_in(&editor, id, "selection").unwrap();
    let reference = sidebar_reply(&f);
    assert_eq!(reference["routes"][0]["viaKey"], "handler");
    assert_eq!(reference["routes"][0]["path"], "/users/{id}");
    let moved = ide_plugin::ProviderDocument {
        text: format!("\n{sample}"),
        ..doc.clone()
    };
    let before_edit = f.host.language_hover_actions(&moved, Some(&f.project));
    assert_eq!(before_edit[0].1.line, 5);
    assert!(
        f.host
            .run_command(
                id,
                "inspect",
                before_edit[0].1.argument.as_deref(),
                Invocation {
                    editor: Some(target_editor.clone()),
                    ..f.inv()
                }
            )
            .is_err()
    );
    assert!(!f.take_events().iter().any(|(_, e)| matches!(
        e,
        PluginEvent::OpenLocation { .. } | PluginEvent::ViewMessage { .. }
    )));
    assert!(reference.get("byName").is_none());
    let updated = f.host.set_capability(id, "editor.read", false).unwrap();
    assert!(
        f.host
            .language_hover_actions(&doc, Some(&f.project))
            .is_empty()
    );
    assert_eq!(
        updated
            .capabilities
            .iter()
            .filter(|c| c.granted)
            .map(|c| c.id.as_str())
            .collect::<Vec<_>>(),
        ["project.read"]
    );
    f.run_in(&editor, id, "selection").unwrap();
    let denied = sidebar_reply(&f);
    assert_eq!(denied["show"], true);
    assert!(denied["notice"].as_str().unwrap().contains("editor access"));
    f.run_in(&editor, id, "related").unwrap();
    assert_eq!(sidebar_reply(&f)["show"], true);
    editor.selections.clear();
    f.run_in(&editor, id, "file").unwrap();
    let by_file = sidebar_reply(&f);
    assert_eq!(by_file["selection"], "file");
    assert_eq!(by_file["file"], "src/routes.go");
    assert_eq!(by_file["routes"].as_array().unwrap().len(), 2);
    f.host
        .run_command(
            id,
            "file",
            Some(&to_ipc(&file)),
            Invocation {
                selected_paths: vec![file.clone()],
                ..f.inv()
            },
        )
        .unwrap();
    assert_eq!(sidebar_reply(&f), by_file);
    let dir = f.project.join("src");
    f.host
        .run_command(
            id,
            "folder",
            Some(&to_ipc(&dir)),
            Invocation {
                selected_paths: vec![dir.clone()],
                ..f.inv()
            },
        )
        .unwrap();
    let folder = sidebar_reply(&f);
    assert_eq!(folder["selection"], "folder");
    assert_eq!(folder["file"], "src/");
    assert_eq!(folder["routes"], by_file["routes"]);
    sidebar_event(&f, json!({"op":"list","token":8}));
    assert_eq!(sidebar_reply(&f)["routes"], first["routes"]);
    // An unsaved edit changes only the editor buffer. No editor.read grant
    // is needed for project.read to return that buffer.
    f.workspace.type_text("src/routes.go", "// edited\n");
    assert!(
        inspect().is_err(),
        "a revoked editor permission must invalidate line actions"
    );
    assert!(!f.take_events().iter().any(|(_, e)| matches!(
        e,
        PluginEvent::OpenLocation { .. } | PluginEvent::ViewMessage { .. }
    )));
    sidebar_event(
        &f,
        json!({"op":"open","token":9,"index":1,"key":"handler","revision":revision}),
    );
    let events = f.take_events();
    assert!(
        events
            .iter()
            .all(|(_, e)| !matches!(e, PluginEvent::OpenLocation { .. }))
    );
    assert!(
        events
            .iter()
            .any(|(_, e)| matches!(e,PluginEvent::ViewMessage{message,..}
        if message.contains("\"stale\":true") && message.contains("src/routes.go:6")))
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), sample);
    sidebar_event(
        &f,
        json!({"op":"refresh","scope":folder["scope"],"token":10}),
    );
    let updated = sidebar_reply(&f);
    assert_eq!(updated["file"], "src/");
    assert_eq!(updated["routes"][1]["source"], "src/routes.go:6");
    sidebar_event(
        &f,
        json!({"op":"refresh","scope":selection["scope"],"token":11}),
    );
    assert!(sidebar_reply(&f)["reset"].is_string());
    if std::env::var_os("GO_ENDPOINTS_UI").is_some() {
        let output = PathBuf::from(std::env::var("GO_ENDPOINTS_ROOT").unwrap())
            .join("dist/window-fixture.json");
        let ui = json!({
            "id":id, "views":views, "menus":menus, "commands":f.host.ui_items("commands"),
            "hover":hover, "sample":sample, "inspected":inspected,
            "keymaps":f.host.ui_items("keymaps"), "first":first, "expanded":expanded,
            "selection":selection, "related":related, "symbol":symbol, "request":request, "code":code, "byFile":by_file,
            "conflicts":conflicts, "denied":denied, "partial":partial, "limited":limited, "largeHandler":list
        });
        std::fs::write(output, ui.to_string()).unwrap();
    }
    f.host.set_enabled(id, false).unwrap();
    for point in ["views", "menus", "commands"] {
        assert!(f.host.ui_items(point).iter().all(|i| i.plugin_id != id));
    }
    println!(
        "Passed right sidebar, editor selections, request and code search, source navigation, stale refresh and disable."
    );
}

#[test]
fn go_endpoints_package_sidebar_without_editor() {
    use serde_json::json;
    let f = fixture(Limits::default());
    let id = ENDPOINTS_ID;
    let replaced = std::env::var_os("GO_ENDPOINTS_UPGRADE_FROM").map(|old| {
        let dir = f.host.unpack_package(Path::new(&old)).unwrap();
        let initial = f.install(&dir);
        f.host.release_package_preview(&dir);
        assert!(matches!(
            initial.version.as_str(),
            "0.1.0" | "0.1.1" | "0.1.2" | "0.1.3"
        ));
        assert_eq!(
            f.host.ui_items("views").is_empty(),
            initial.version == "0.1.0"
        );
        initial.version
    });
    let archive = PathBuf::from(std::env::var("GO_ENDPOINTS_ARCHIVE").unwrap());
    let dir = f.host.unpack_package(&archive).unwrap();
    let preview = f.host.preview_install(&dir).unwrap();
    assert_eq!(preview.replaces, replaced);
    let info = f.host.install_from_dir(&dir, &Consent::default()).unwrap();
    f.host.release_package_preview(&dir);
    assert_eq!(info.version, "0.1.4");
    if let Some(old) = replaced {
        println!(
            "Upgraded Go Endpoints {old} to {} in the disposable host.",
            info.version
        );
    }
    assert_eq!(info.status, PluginStatus::Inactive);
    assert!(
        info.capabilities
            .iter()
            .all(|c| c.granted == (c.id == "project.read"))
    );
    assert_eq!(f.host.ui_items("views").len(), 1);
    assert_eq!(f.host.ui_items("menus").len(), 9);
    // Click the right-hand stripe itself before any command or endpoint lookup.
    let file = f.project.join("main.go");
    let code = r#"package main
import "net/http"
func main() {
    http.HandleFunc("GET /users/{id}", get)
    http.HandleFunc("GET /{group}/me", mine)
}
"#;
    std::fs::write(&file, code).unwrap();
    sidebar_event(&f, json!({"op":"list","token":1}));
    let rows = sidebar_reply(&f);
    assert_eq!(rows["total"], 2);
    assert_eq!(rows["routes"][0]["resolved"], false);
    let doc = ide_plugin::ProviderDocument {
        path: file.clone(),
        language: "go".into(),
        version: 1,
        text: code.into(),
    };
    assert!(
        f.host
            .language_hover_actions(&doc, Some(&f.project))
            .is_empty()
    );
    sidebar_event(&f, json!({"op":"conflicts","token":2}));
    let conflicts = sidebar_reply(&f);
    assert_eq!(conflicts["pairs"][0]["example"], "GET /users/me");
    let mut lines = vec![];
    for side in 0..2 {
        sidebar_event(
            &f,
            json!({"op":"site","token":3,"index":0,"side":side,"revision":conflicts["revision"]}),
        );
        lines.push(
            f.take_events()
                .into_iter()
                .find_map(|(_, e)| match e {
                    PluginEvent::OpenLocation { path, line, .. } if path.0 == file => Some(line),
                    _ => None,
                })
                .unwrap(),
        );
    }
    lines.sort();
    assert_eq!(lines, [3, 4]);
    std::fs::write(&file, code.replace("/users", "/posts")).unwrap();
    sidebar_event(
        &f,
        json!({"op":"site","token":4,"index":0,"side":0,"revision":conflicts["revision"]}),
    );
    assert!(
        !f.take_events()
            .iter()
            .any(|(_, e)| matches!(e, PluginEvent::OpenLocation { .. }))
    );
    assert_eq!(f.host.endpoints(id, &f.project).unwrap().len(), 2);
    if std::env::var_os("GO_ENDPOINTS_UI").is_some() {
        let output = PathBuf::from(std::env::var("GO_ENDPOINTS_ROOT").unwrap())
            .join("dist/conflicts-fixture.json");
        std::fs::write(output, conflicts.to_string()).unwrap();
    }
    println!(
        "Passed right stripe cold start, project.read alone, conflict links and stale-site refusal."
    );
}

#[test]
fn go_endpoints_package_native() {
    let f = endpoints_fixture();
    let file = f.project.join("src/api.go");
    let source = r#"package api
import (
    "net/http"
    "github.com/gin-gonic/gin"
    "github.com/go-chi/chi/v5"
    "github.com/labstack/echo/v4"
    "github.com/gofiber/fiber/v2"
)

func setup() {
    mux := http.NewServeMux()
    mux.HandleFunc("GET /items/{sku}", item)
    g := gin.New()
    v1 := g.Group("/api/v1")
    v1.POST("/orders/:id", auth, update)
    r := chi.NewRouter()
    r.Route("/users", func(r chi.Router) {
        r.Delete("/{id}", remove)
    })
    e := echo.New()
    e.PUT("/invoices/:id", replace)
    app := fiber.New()
    app.Patch("/tickets/:id", edit)
    // g.DELETE("/trap", fake)
}
"#;
    std::fs::write(&file, source).unwrap();
    let get = || f.host.endpoints(ENDPOINTS_ID, &f.project).unwrap();
    let items = get();
    assert_eq!(items.len(), 5);
    for (method, path, line) in [
        ("GET", "/items/{sku}", 11),
        ("POST", "/api/v1/orders/{id}", 14),
        ("DELETE", "/users/{id}", 17),
        ("PUT", "/invoices/{id}", 20),
        ("PATCH", "/tickets/{id}", 22),
    ] {
        let endpoint = items
            .iter()
            .find(|e| e.method.as_deref() == Some(method) && e.path == path)
            .unwrap_or_else(|| panic!("missing {method} {path}"));
        assert_eq!(endpoint.location.path.0, file);
        assert_eq!(endpoint.location.range.start.line, line);
    }
    std::fs::write(&file, source.replace("orders", "purchases")).unwrap();
    f.host
        .invalidate_endpoints(&f.project, std::slice::from_ref(&file));
    let updated = get();
    assert!(updated.iter().any(|e| e.path == "/api/v1/purchases/{id}"));
    assert!(updated.iter().all(|e| !e.path.contains("orders")));
    f.host.set_enabled(ENDPOINTS_ID, false).unwrap();
    assert!(get().is_empty());
    println!("Passed native discovery for five routers, cache invalidation and disable.");
}

#[test]
fn go_endpoints_package_large_sidebar() {
    use serde_json::json;
    let f = endpoints_fixture();
    for file in 0..6 {
        let mut source = String::from("package api\nimport \"net/http\"\nfunc init() {\n");
        for n in 0..1000 {
            source.push_str(&format!(
                "http.HandleFunc(\"GET /catalog/{file}{n:03}\", item)\n"
            ));
        }
        source.push_str("}\n");
        std::fs::write(f.project.join(format!("catalog{file}.go")), source).unwrap();
    }
    std::fs::write(f.project.join("items.go"), "package api\nfunc item() {}\n").unwrap();
    let start = Instant::now();
    sidebar_event(&f, json!({"op":"list","token":1}));
    let rows = sidebar_reply(&f);
    let list = start.elapsed();
    assert_eq!(rows["partial"], false);
    assert_eq!(rows["routes"].as_array().unwrap().len(), 6000);
    assert_eq!(rows["routes"][5999]["path"], "/catalog/5999");
    let start = Instant::now();
    sidebar_event(
        &f,
        json!({"op":"open","token":2,"index":5999,"key":"handler","revision":rows["revision"]}),
    );
    let open = start.elapsed();
    assert!(f.take_events().iter().any(|(_,e)|matches!(e,PluginEvent::OpenLocation{path,line,..} if path.0==f.project.join("items.go") && *line==1)));
    println!(
        "Right sidebar listed 6,000 registrations in {list:?}; opened the final handler in {open:?}."
    );
}

#[test]
fn go_endpoints_package_bounds_reverse_search_across_many_long_handlers() {
    use serde_json::json;
    let f = endpoints_fixture();
    let mut unit = format!(
        "package api\nimport \"net/http\"\nfunc shared() {{ {} }}\n\
         func sought(w http.ResponseWriter, r *http.Request) {{}}\n\
         func first(w http.ResponseWriter, r *http.Request) {{ sought(w, r) }}\n",
        "println(1); ".repeat(310)
    );
    for i in 0..180 {
        unit.push_str(&format!(
            "func handler{i}(w http.ResponseWriter, r *http.Request) {{ shared() }}\n"
        ));
    }
    unit.push_str("func init() {\nhttp.HandleFunc(\"GET /first\", first)\n");
    for i in 0..180 {
        unit.push_str(&format!("http.HandleFunc(\"GET /item/{i}\", handler{i})\n"));
    }
    // Both a cached caller and an exact target remain visible after truncation.
    unit.push_str(
        "http.HandleFunc(\"GET /repeat\", first)\nhttp.HandleFunc(\"GET /target\", sought)\n}\n",
    );
    std::fs::write(f.project.join("routes.go"), unit).unwrap();
    let start = Instant::now();
    sidebar_event(&f, json!({"op":"code","token":1,"value":"sought"}));
    let report = sidebar_reply(&f);
    assert_eq!(report["total"], 183);
    assert_eq!(report["partial"], true);
    assert!(report["issues"].to_string().contains("150,000"));
    let routes = report["routes"].as_array().unwrap();
    assert_eq!(routes.len(), 3);
    assert_eq!(routes[0]["viaKey"], "call:0");
    assert_eq!(routes[1]["viaKey"], "call:0");
    assert_eq!(routes[2]["viaKey"], "handler");
    println!(
        "Passed aggregate reverse-search limit in {:?}.",
        start.elapsed()
    );
}

#[test]
fn go_endpoints_package_scale() {
    use serde_json::json;
    let f = endpoints_fixture();
    let dir = f.project.join("src");
    // An ordinary source file with no routing-related words in its name
    // must still be found among larger packages in the same project.
    let mut bytes = 0;
    for i in 0..850 {
        let mut unit = String::from("package api\n");
        for n in 0..26 {
            unit.push_str(&format!(
                "func score{i}_{n}(items []int) int {{\n\ttotal := 0\n\tfor _, n := range items {{ if n > 0 {{ total += n }} }}\n\treturn total\n}}\n"
            ));
        }
        bytes += unit.len();
        std::fs::write(dir.join(format!("catalog{i}.go")), unit).unwrap();
    }
    let api = dir.join("z.go");
    std::fs::write(&api, "package api\nimport (\"net/http\")\nfunc init() { http.HandleFunc(\"GET /after\", show) }\n").unwrap();
    std::fs::write(dir.join("routes.go"), "package api\nimport \"net/http\"\nfunc init() { http.HandleFunc(\"GET /before\", show) }\n").unwrap();
    let start = Instant::now();
    let routes = f.host.endpoints(ENDPOINTS_ID, &f.project).unwrap();
    println!(
        "Scanned {bytes} bytes in 852 Go files in {:?}: {} routes.",
        start.elapsed(),
        routes.len()
    );
    let info = f.host.info_of(ENDPOINTS_ID).unwrap();
    assert_eq!(
        info.stats.crashes, 0,
        "native scan failed: {:?}",
        info.error
    );
    assert_eq!(
        routes.iter().map(|r| r.path.as_str()).collect::<Vec<_>>(),
        ["/after", "/before"]
    );
    let start = Instant::now();
    sidebar_event(&f, json!({"op":"list","token":1}));
    let response = sidebar_reply(&f);
    let list = start.elapsed();
    let revision = &response["revision"];
    assert_eq!(response["routes"].as_array().unwrap().len(), 2);
    let start = Instant::now();
    sidebar_event(
        &f,
        json!({"op":"details","token":2,"index":0,"revision":revision}),
    );
    assert_eq!(sidebar_reply(&f)["items"][0]["key"], "registration");
    let details = start.elapsed();
    let start = Instant::now();
    sidebar_event(
        &f,
        json!({"op":"open","token":3,"index":0,"revision":revision,"key":"registration"}),
    );
    let open = start.elapsed();
    assert!(
        f.take_events()
            .iter()
            .any(|(_, e)| matches!(e,PluginEvent::OpenLocation {path,..} if path.0==api))
    );
    println!("852 files: sidebar list {list:?}; details {details:?}; open {open:?}.");
    // Same-size edits to a different registration still invalidate old indices.
    std::fs::write(dir.join("routes.go"),"package api\nimport \"net/http\"\nfunc init() { http.HandleFunc(\"GET /aaaaaa\", show) }\n").unwrap();
    sidebar_event(
        &f,
        json!({"op":"open","token":4,"index":0,"revision":revision,"key":"registration"}),
    );
    assert_eq!(sidebar_reply(&f)["stale"], true);
}

#[test]
fn go_endpoints_package_real_declarations() {
    use serde_json::json;
    let f = endpoints_fixture();
    let fixtures = PathBuf::from(std::env::var("GO_ENDPOINTS_ROOT").unwrap()).join("tests/routers");
    for file in ["go.mod", "routes.go"] {
        std::fs::copy(fixtures.join(file), f.project.join(file)).unwrap();
    }
    let routes = f.host.endpoints(ENDPOINTS_ID, &f.project).unwrap();
    for (method, path, handler) in [
        ("GET", "/standard/{id}", "standardItem"),
        ("GET", "/versions/public/{id}", "standardItem"),
        ("POST", "/versions/staff/{id}", "standardLiteral"),
        ("GET", "/first/editions/{id}", "standardItem"),
        ("GET", "/second/copies/{id}", "standardLiteral"),
        ("GET", "/gin/drafts/{id}", "ginDraft"),
        ("GET", "/gin/published/{id}", "ginItem"),
        ("GET", "/blobs/a%2Fb", "standardLiteral"),
        ("GET", "/chi/{id}", "chiItem"),
        ("GET", "/mux/v1/items/{id}", "muxItem"),
        ("DELETE", "/mux/v1/items/{id}", "muxItem"),
        ("GET", "/mux/v1/editions/{id}", "muxItem"),
        ("PATCH", "/mux/editions/{id}", "muxChange"),
        ("DELETE", "/mux/editions/{id}", "muxRemove"),
        ("GET", "/mux/checked", "muxItem"),
        ("POST", "/mux/checked", "muxChange"),
        ("POST", "/mux/deferred", "muxItem"),
        ("PUT", "/mux/files/{name}", "muxItem"),
        ("PATCH", "/gin/items/{id}", "ginItem"),
        ("GET", "/echo/{id}", "echoItem"),
        ("PUT", "/echo5/{id}", "echo5Item"),
        ("GET", "/f2/items/{id}", "fiberItem"),
        ("GET", "/f3/items/{id}", "fiber3Item"),
        ("PUT", "/updates/{id}", "fiber3Item"),
        ("POST", "/updates/{id}", "fiber3Item"),
        ("GET", "/strict/Items", "fiber3Item"),
    ] {
        assert!(
            routes.iter().any(|r| r.method.as_deref() == Some(method)
                && r.path == path
                && r.handler.as_deref() == Some(handler)),
            "missing {method} {path} → {handler}"
        );
    }
    assert!(routes.iter().all(|r| !r.path.starts_with("/items")));
    assert!(
        routes
            .iter()
            .all(|r| r.handler.as_deref() != Some("rejectVerb"))
    );
    assert!(routes.iter().all(|r| !matches!(
        r.path.as_str(),
        "/copies/{id}" | "/first/copies/{id}" | "/second/editions/{id}" | "/drafts/{id}"
    )));
    for (token, method, count) in [(1, "GET", 1), (2, "HEAD", 0), (3, "PATCH", 0)] {
        sidebar_event(
            &f,
            serde_json::json!({"op":"request","token":token,
            "value":format!("{method} https://mux.example.test/mux/v1/items/42")}),
        );
        let report = sidebar_reply(&f);
        assert_eq!(report["routes"].as_array().unwrap().len(), count);
        if count == 1 {
            assert_eq!(report["routes"][0]["framework"], "Gorilla Mux");
            assert_eq!(report["routes"][0]["path"], "/mux/v1/items/{id:[0-9]{2}}");
        }
    }
    let path = f.project.join("routes.go");
    let text = std::fs::read_to_string(&path).unwrap();
    let line = |needle: &str| text.lines().position(|l| l.contains(needle)).unwrap() as u32;
    let registration = line("\t\t\"PATCH\":");
    let doc = ide_plugin::ProviderDocument {
        language: "go".into(),
        path: path.clone(),
        version: 1,
        text: text.clone(),
    };
    let hover = f.host.language_hover_actions(&doc, Some(&f.project));
    let (_, action) = hover.iter().find(|(_, a)| a.line == registration).unwrap();
    let mut editor = f.workspace.open("routes.go", &[]);
    editor.language = "go".into();
    f.host
        .run_command(
            ENDPOINTS_ID,
            &action.command,
            action.argument.as_deref(),
            Invocation {
                editor: Some(editor),
                ..f.inv()
            },
        )
        .unwrap();
    let inspected = sidebar_reply(&f);
    assert_eq!(inspected["selection"], "line");
    assert_eq!(inspected["partial"], false);
    assert_eq!(inspected["routes"].as_array().unwrap().len(), 1);
    let row = &inspected["routes"][0];
    assert_eq!(row["handler"], "muxChange");
    assert_eq!(
        row["handlerAt"],
        format!("routes.go:{}:6", line("func muxChange(") + 1)
    );
    assert_eq!(row["method"], "PATCH");
    assert_eq!(row["normalized"], "/mux/editions/{id}");
    let items = row["details"]["items"].as_array().unwrap();
    for (key, target) in [
        ("handler", line("func muxChange(")),
        ("registration", registration),
        ("fallback", line("func rejectVerb(")),
        ("setup:0", line("r.HandleFunc(path, h).Methods(method)")),
    ] {
        let label = format!("routes.go:{}", target + 1);
        assert_eq!(
            items.iter().filter(|a| a["source"] == label).count(),
            1,
            "{items:?}"
        );
        assert!(
            items
                .iter()
                .any(|a| a["key"] == key && a["source"] == label)
        );
        sidebar_event(
            &f,
            json!({"op":"open","token":10,"index":row["index"],"revision":inspected["revision"],"key":key}),
        );
        assert!(f.take_events().iter().any(|(_,e)|matches!(e,PluginEvent::OpenLocation{path:p,line:l,..} if p.0==path && *l==target)));
    }
    sidebar_event(
        &f,
        json!({"op":"request","token":11,"value":"/mux/editions/42"}),
    );
    let methods = sidebar_reply(&f);
    assert_eq!(methods["routes"].as_array().unwrap().len(), 3);
    let reject = line("func rejectVerb(");
    let mut editor = f.workspace.open("routes.go", &[(reject, 6, reject, 6)]);
    editor.language = "go".into();
    f.run_in(&editor, ENDPOINTS_ID, "related").unwrap();
    let fallback = sidebar_reply(&f);
    assert_eq!(fallback["partial"], false);
    assert_eq!(fallback["reverse"], true);
    let users = fallback["routes"].as_array().unwrap();
    assert_eq!(users.len(), 5);
    assert!(
        users
            .iter()
            .all(|r| r["method"].is_string() && r["viaKey"] == "fallback")
    );
    assert!(
        users
            .iter()
            .all(|r| r["path"].as_str().unwrap().contains("/editions/"))
    );
    if std::env::var_os("GO_ENDPOINTS_UI").is_some() {
        let output = PathBuf::from(std::env::var("GO_ENDPOINTS_ROOT").unwrap())
            .join("dist/methods-fixture.json");
        std::fs::write(
            output,
            json!({"methods":methods,"inspected":inspected,"fallback":fallback}).to_string(),
        )
        .unwrap();
    }
    println!(
        "Passed method-map editor action and separate handler, registration, setup and 405 jumps."
    );
    println!("Passed real Go router declarations in the installed Wasm package.");
}

#[test]
fn go_endpoints_package_navigation() {
    let f = endpoints_fixture();
    let example =
        PathBuf::from(std::env::var("GO_ENDPOINTS_ROOT").unwrap()).join("examples/bookshop");
    std::fs::create_dir(f.project.join("books")).unwrap();
    for file in [
        "go.mod",
        "routes.go",
        "routes_test.go",
        "books/routes.go",
        "books/handler.go",
        "books/catalog.go",
    ] {
        std::fs::copy(example.join(file), f.project.join(file)).unwrap();
    }
    let routes = f.host.endpoints(ENDPOINTS_ID, &f.project).unwrap();
    assert_eq!(
        routes.iter().map(|r| r.path.as_str()).collect::<Vec<_>>(),
        ["/health/", "/v1/books/featured", "/v1/books/{id}"]
    );
    assert!(routes.iter().all(|r| r.method.as_deref() == Some("GET")));
    let request = "GET http://localhost:8080/v1/books/42?format=text";
    let choose = |command: &str, answers: &[&str], change: Option<&str>| {
        f.take_events();
        std::thread::scope(|scope| {
            let running = scope.spawn(|| f.run(ENDPOINTS_ID, command, None));
            let deadline = Instant::now() + Duration::from_secs(10);
            for &answer in answers {
                loop {
                    if let Some((id, prompt)) =
                        f.take_events().into_iter().find_map(|(_, e)| match e {
                            PluginEvent::PromptRequested {
                                prompt_id, prompt, ..
                            } => Some((prompt_id, prompt)),
                            _ => None,
                        })
                    {
                        let valid = match &prompt {
                            ide_plugin::Prompt::Input { .. } => {
                                command == "code"
                                    || answer.starts_with("GET ")
                                    || answer.starts_with("HEAD ")
                            }
                            ide_plugin::Prompt::QuickPick { items, .. } => {
                                items.iter().any(|item| item.key == answer)
                            }
                            _ => false,
                        };
                        if let Some(file) = change
                            && (answer == "handler"
                                || answer.starts_with("call:")
                                || (command == "conflicts" && answer == "1"))
                        {
                            std::fs::write(f.project.join(file), "package books\n").unwrap();
                        }
                        assert!(
                            f.host
                                .answer_prompt(&id, valid.then(|| vec![answer.into()]))
                        );
                        assert!(valid, "missing {answer} in {prompt:?}");
                        break;
                    }
                    assert!(
                        !running.is_finished() && Instant::now() < deadline,
                        "missing prompt for {answer}"
                    );
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
            running.join().unwrap()
        })
    };
    for (command, answers, file, line, col) in [
        ("find", vec![request, "handler"], "books/handler.go", 9, 18),
        (
            "find",
            vec![request, "registration"],
            "books/routes.go",
            8,
            5,
        ),
        (
            "find",
            vec![request, "middleware:0"],
            "books/routes.go",
            12,
            5,
        ),
        ("find", vec![request, "call:0"], "books/catalog.go", 4, 17),
        ("find", vec![request, "call:1"], "books/catalog.go", 10, 18),
        ("find", vec![request, "setup:1"], "routes.go", 11, 5),
        (
            "find",
            vec!["HEAD /v1/books/featured", "0", "handler"],
            "books/handler.go",
            18,
            18,
        ),
        ("browse", vec!["2", "handler"], "books/handler.go", 9, 18),
        (
            "code",
            vec!["Lookup", "registration"],
            "books/routes.go",
            8,
            5,
        ),
        (
            "code",
            vec!["withVersion", "handler"],
            "books/handler.go",
            9,
            18,
        ),
        (
            "code",
            vec!["catalog.go", "call:1"],
            "books/catalog.go",
            10,
            18,
        ),
    ] {
        assert_eq!(choose(command, &answers, None).unwrap(), None);
        assert!(
            f.take_events().into_iter().any(|(_, e)| matches!(
                e, PluginEvent::OpenLocation { path, line: l, column: c, .. }
                    if path.0 == f.project.join(file) && (l, c) == (line, col)
            )),
            "expected {file}:{line}:{col}"
        );
    }
    for file in ["books/routes.go", "books/handler.go", "routes.go"] {
        assert!(
            choose("find", &[request, "handler"], Some(file)).is_err(),
            "stale jump after editing {file}"
        );
        assert!(
            f.take_events()
                .iter()
                .all(|(_, e)| !matches!(e, PluginEvent::OpenLocation { .. }))
        );
        std::fs::copy(example.join(file), f.project.join(file)).unwrap();
    }
    let file = "books/handler.go";
    assert!(choose("code", &["Lookup", "call:1"], Some(file)).is_err());
    assert!(
        !f.take_events()
            .iter()
            .any(|(_, e)| matches!(e, PluginEvent::OpenLocation { .. }))
    );
    std::fs::copy(example.join(file), f.project.join(file)).unwrap();
    let conflict = f.project.join("conflict.go");
    std::fs::write(
        &conflict,
        r#"package bookshop
import ("net/http")
func other(m *http.ServeMux) {
    m.HandleFunc("GET /shops/{id}", show)
    m.HandleFunc("GET /{kind}/about", info)
}
"#,
    )
    .unwrap();
    assert_eq!(choose("conflicts", &["0", "1"], None).unwrap(), None);
    assert!(f.take_events().iter().any(|(_, e)| matches!(
        e, PluginEvent::OpenLocation { path, line: 4, .. } if path.0 == conflict
    )));
    assert!(choose("conflicts", &["0", "1"], Some("conflict.go")).is_err());
    assert!(
        !f.take_events()
            .iter()
            .any(|(_, e)| matches!(e, PluginEvent::OpenLocation { .. }))
    );
    std::fs::write(
        &conflict,
        r#"package bookshop
import ("net/http")
func register(m *http.ServeMux, path string, h http.HandlerFunc) {
    m.HandleFunc("GET "+path, h)
}
func show(w http.ResponseWriter, r *http.Request) {}
func info(w http.ResponseWriter, r *http.Request) {}
func other(m *http.ServeMux) {
    register(m,"/shops/{id}",show)
    register(m,"/{kind}/about",info)
}
"#,
    )
    .unwrap();
    for (command, answers, line) in [
        ("find", vec!["GET /shops/42", "handler"], 5),
        ("find", vec!["GET /shops/42", "setup:0"], 8),
        ("find", vec!["GET /orders/about", "handler"], 6),
        ("conflicts", vec!["0", "0"], 8),
        ("conflicts", vec!["0", "1"], 9),
    ] {
        assert_eq!(choose(command, &answers, None).unwrap(), None);
        assert!(f.take_events().iter().any(|(_, e)| matches!(
            e, PluginEvent::OpenLocation { path, line: l, .. } if path.0 == conflict && *l == line
        )), "expected {command} {answers:?} at conflict.go:{line}");
    }
    println!(
        "Passed request lookup, shared helpers, distinct conflict call sites, browse, handler, middleware, two call levels, reverse lookup and stale navigation refusal."
    );
}
