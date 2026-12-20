# Go Endpoints for OpenIDEA

Open **Go Endpoints** on the right sidebar to see the project's HTTP routes. Click a path to open its handler, or the filename to open its registration. Expand the arrow to inspect router setup, middleware and calls. Unresolved handlers take you to the registration.

## Install

Use OpenIDEA 0.1.61 or a compatible build with plugin API 1.24. Download the signed `norosaroyan.go-endpoints-0.1.4.oiplugin` from [Releases](https://github.com/NoroSaroyan/openidea-go-endpoints/releases) and choose **Settings → Plugins → Install Plugin from Package File…**. Check the publisher **NoroSaroyan**. The first signed release upgrades local builds through 0.1.3.

Allow project read access to find routes. Optional editor read access adds registration actions and lookups from your caret or selection. You can still browse routes and run searches without it.

## Quick access

- **Right-click in a Go editor → Go Endpoints** opens the full list. With a route, request or Go name selected, choose **Find Endpoints for Selection** to see just its matches. For example, select `GET /users/{id}` inside a `HandleFunc` call, with or without the quotes. **Show all** clears the selection filter.
- **Show Endpoint Details** appears near the top of the right-click menu on recognized registrations and at the left edge of the line on hover. A single route opens with its destinations expanded. For a method map, try the line with the path for all methods, or the line with `"GET": h.read` for the GET handler. If several registrations share a line, choose from the list.
- **Go to Related Endpoint** works with or without a selection. Place the caret in a registration to open its handler. From inside a handler, middleware or a function it calls, jump back to the registration. If several routes match, the scan is partial or the handler is unresolved, choose in the sidebar. For **Related registrations**, press **Enter** to open the registration or click the matched name for its declaration.
- Select `Show` in `u.Show` at a registration to see that route. Select `Show` at the method declaration to see every route that uses that method. Middleware and calls work the same way. **Text matches** means Go Endpoints fell back to a name search.
- Right-click in a Go editor with no text selected, on a Go editor tab or on a Go file in the project tree. **Find Endpoints for File** shows registrations, router setup, handlers, middleware and calls in that file. In a Go workspace, right-click a folder and choose **Find Endpoints in Folder** to include its subfolders. Both work with project read access alone.
- Use **Tools → Go Endpoints**, **Find Action → Go Endpoints**, or **⌃⌘E** on macOS (**Ctrl+Alt+G** on Windows/Linux). OpenIDEA keeps existing bindings; change the shortcut under **Settings → Keymap**. The toolbar button appears for a root `go.mod` or `go.work`, or while editing Go. The right sidebar also works with nested modules.
- **Routes** filters the list as you type. Combine words such as `get books`, choose a method, or filter by handler, framework or registration file. You can type `/books/{id}` to find `/books/{id:[0-9]+}`. If several packages use `routes.go`, the list includes the package folder. Hover over the filename for the full project path.
- **Group by** organizes results by API version, handler, package, path, method, framework or registration file. Choose **None** for the original list. Group counts update as you filter. Click a heading or use **Expand all** and **Collapse all** to browse the matches.
- Use **↓** and **↑** to browse, **→** to expand and **→** again to move into the details. **←** collapses, **Enter** opens and **Esc** clears. Expand **Partial results** to see what was skipped. **Refresh** scans the project again.
- **Request** matches a real path or URL, including parameter values. **Code** searches handlers, middleware, functions they call and Go files. Press **Enter** to search and **Enter** again to open the first route. Click the matching name to open that specific source location. **Conflicts** checks registrations and links both sides of each possible conflict.
- **Shift+Enter** opens the registration from a route or the filter box. In **Related registrations**, **Enter** opens the registration and **Shift+Enter** opens the handler. Use **Ctrl+F** or **⌘F** in the sidebar to select the search text.

**Refresh** keeps your filters. If the source changes before you open a result, Go Endpoints refreshes the search and asks you to choose again. A text selection can be reused only while its file stays unchanged and available in the scan. If the plugin restarts, repeat the context menu action.

Search Everywhere and HTTP Client completions also use the native endpoints API. Selecting a native search result opens the registration.

### Compare API versions

Choose **Group by → API version**. A path such as `/api/v2/books` appears under `v2`. The first complete version segment wins, including forms like `v1.1` and `v2beta1`. Paths such as `/healthz` and `/debug/v1-usage` appear under **Unversioned**. If your documentation also has versioned URLs, filter by `/api/` to count just the API routes.

Switch to **Handler** to see which routes share an implementation. Two packages can both register `h.get`: each declaration gets its own group, and the same declaration can appear under different names at its call sites. **Package** uses the folder containing the handler. If Go Endpoints cannot resolve a handler, its route remains available under **Unresolved handlers**. **Registration file** groups by the file that binds each route.

## Try it

Open [examples/bookshop](examples/bookshop) as a project. No server, Go tools or package downloads are needed to explore it.

1. Run **Go Endpoints: Find by Request…** and enter `GET http://localhost:8080/v1/books/42?format=text`.
2. Choose **Open handler** for `h.Show`, **Open registration** for the `mux.Handle` call, or jump to the `withVersion` middleware. **Open router setup** traces the helper call and `/v1` mount. **Called** lists `h.catalog.Find` and the next call, `c.repo.Lookup`.
3. Try `GET /v1/books/featured`. The literal and parameter routes both match the path. Choose a registration to inspect. The example's Go test shows which handler `ServeMux` actually runs.
4. Run **Go Endpoints: Find by Handler or Call…** with `Lookup`, `books/catalog.go`, `h.Show` or `withVersion` to see which routes use that code. Matches use part of a name or project path, ignoring case.
5. Run **Go Endpoints: Browse Routes…** for the quick picker. **Possible conflict** flags repeated patterns on the same router.
6. Run **Go Endpoints: Find Route Conflicts…**. The bookshop's literal route is more specific, so it is allowed. In contrast, `GET /users/{id}` and `GET /{kind}/me` on one `ServeMux` both match `GET /users/me` and neither wins. The command shows an example request and links to both registrations. For other frameworks it checks repeated patterns only.

You can paste an HTTP(S) URL, a path or a request line such as `HEAD /v1/books/42 HTTP/1.1`. Omitting the method searches all methods. Query strings and fragments are ignored. A miss can suggest another method, host or trailing slash. Find by Request never sends the request or retains the input. Sending from the IDE's HTTP Client is a separate action. If a file in the list of destinations changes while you choose a result, run the search again.

## What is indexed

| Router | Recognized declarations |
| --- | --- |
| `net/http` | `Handle` and `HandleFunc` on the package, `DefaultServeMux` or a known `ServeMux`; Go 1.22 methods, hosts, `{id}`, `{tail...}`, `{$}`, subtrees and implicit HEAD for GET. Literal subtree delegation and matching `http.StripPrefix` mounts respect the outer method and host. |
| Gin | Engines and typed groups, `Group`, `Use`, verb methods, `Handle`, `Any` and `Match` with a literal method list. Recognizes literal `UseRawPath` and `UseEscapedPath` settings. |
| Chi | `Route`, `Group`, `With`, `Use`, `Mount`, verb methods, `Handle[Func]`, `Method[Func]` and `middleware.GetHead`. Recognizes single-segment regex parameters, including quantifiers. |
| Gorilla Mux | `Handle[Func]`, `NewRoute`, `Path`, `PathPrefix`, `Handler[Func]`, `Methods`, literal `Host`, `Subrouter`, `Use` and `UseEncodedPath`. Preserves method filters applied after the handler and restrictions inherited by subrouters. Recognizes single-segment parameters, bounded regexes and final `{path:.*}` or `{path:.+}`. |
| Echo | v4 and v5 `Group`, `Use`, `Pre`, verb methods, `Any`, `Add` and literal-list `Match`. Engine middleware includes later `Pre` and `Use` calls, in execution order. |
| Fiber | v2 and v3 `Group`, callback `Route`, `Mount`, literal `Use` prefixes, verb methods, `Add`, `All`, trailing optional parameters and wildcards. Includes v3 `Use` mounts and `RouteChain`, version-specific HEAD and prefix behavior, and literal case, slash and unescape options. |

Paths are normalized for the IDE: `:id` and `{id:[0-9]+}` become `{id}`; `*path` becomes `{path}`. Find by Request keeps the distinction between ordinary segments, constrained parameters, exact trailing slashes, subtrees and catch-alls. A host-specific `net/http` pattern is filtered by host when a URL is supplied. OpenIDEA's endpoint record has no host or constraint field.

The analyzer parses Go syntax and checks import paths, aliases and receiver types. It follows literal strings, named constants, concatenation, `http.Method…`, simple local bindings, typed router parameters, router factories and mount edges. A local `go.mod` connects imports to packages across the project. Named functions, methods on known types and inline handlers can be opened separately from the registration. Middleware links open a known declaration or the place it was applied. A single-argument `net/http` wrapper must have a known handler-to-handler signature.

For a shared registration helper, **Open router setup** takes you to the call that supplied the path and handler. For example, `register(m, "/books", listBooks)` and `register(m, "/authors", listAuthors)` can share one `m.HandleFunc` statement. Each route keeps its own handler. If two patterns supplied this way conflict, the conflict picker links to the two calls.

### Gorilla Mux method maps

```go
bind(api, "/books/{id:[0-9]+}", map[string]http.HandlerFunc{
    "GET":            h.read,
    http.MethodPatch: h.update,
})
```

For a helper that starts with `for method, h := range handlers { r.HandleFunc(path, h).Methods(method) }`, Go Endpoints lists GET and PATCH separately. The filename opens the method entry, and the handler link opens the receiver's implementation. Right-click the `HandleFunc` or `Methods` line in the shared loop and choose **Show Endpoint Details** to see all its registrations.

If the next registration on that router and path unconditionally sends 405, it appears under **405 · Method not allowed** in the details. From that function, **Go to Related Endpoint** shows the routes that use it as their fallback. An ordinary catch-all stays in the list.

Method maps must be supplied as literals or ranged over directly. The analyzer checks up to 32 entries with string keys and `http.HandlerFunc` or `http.Handler` values. It recognizes direct 405 responses and simple calls to a project helper that writes the supplied status. Dynamic maps, mutations and more complex loops are outside this check.

## Boundaries

- This is a static index. It does not evaluate build tags, general control flow, reflection, generated route tables, custom DSLs or arbitrary wrapper functions. Declarations can belong to different binaries or mutually exclusive branches. Inspect repeated patterns and overlapping matches in their application context before treating them as conflicts.
- Unbound typed router parameters are treated as standalone roots. A recognized mount or group with an unresolved prefix hides its subtree. Known helper calls carry string arguments, routers and concrete callbacks. A factory can produce separate routers on each call. Recursive calls, more than 24 nested functions and repeated expansion beyond the scan budget are skipped. For subrouters under `net/http`, prefer an explicit `http.StripPrefix` with the same mount path.
- Decoding follows the router. For example, `a%2Fb` is one `ServeMux` segment but normally two in Gin and Gorilla Mux. Fiber defaults to case-insensitive paths and relaxed trailing slashes. The picker lists candidates, including overlaps. Redirects, path cleanup, embedded parameters, Fiber constraints, dynamic middleware prefixes and arbitrary regex syntax aren't simulated. Chi and Gorilla Mux constraints use bounded `regex-lite` matching. Gorilla registrations with query, header, scheme, custom or dynamic matchers are skipped.
- **Called** and reverse search check direct calls first, then one more level. They follow up to 32 distinct declarations and 1,024 traversal steps per handler, including branches, arguments, inline handlers, locally assigned functions and known method values. Reverse search checks up to 1,500 distinct handler bodies and 150,000 steps in total. A limit warning keeps a partial search from jumping straight to a registration. Dynamic dispatch, interfaces and dependencies outside the project are not inferred. Unresolved handlers still have a registration.
- Conflict checks compare registrations on each router, including the parent mount and the child's own patterns separately. An example inside a mounted `ServeMux` uses that mux's local path. The command caps results at 200 pairs and bounds wildcard comparisons. Mutually exclusive registrations can still appear together.
- The only required capability is `project.read`. With optional `editor.read`, Go Endpoints examines the current Go document for line actions while editing (up to 64 KiB and 256 lines with actions). It resolves the project when you choose an action. Cross-file helpers may only be recognized during the full scan. The same permission enables caret and selection searches. The IDE caches native results and invalidates on matching Go or `go.mod` file changes. The sidebar filters locally, rescans on demand and checks for changed source before navigating. No project writes, shell commands, network access, clipboard access, telemetry or persistent plugin storage.
- The scan skips tests, `testdata`, `vendor`, hidden and underscore-prefixed paths, `node_modules`, conventional generated files, unreadable files and parse errors. It considers up to 10,000 Go paths and 128 module files, prioritizes common router filenames, and screens up to 1,500 candidates (256 KiB per file, 8 MiB total). Files ending in `docs.go` up to 512 KiB are checked for a generated header before reporting a size omission. Parsing allows 1.5 MiB of code plus full-line `//` comments, up to 2 MiB total. Routing calls and framework imports go first in larger projects. The native response is bounded at 10,000 endpoints / 4 MiB and the picker at 5,000 entries. Commands flag partial scans.

## Build and verify

Use Rust with the `wasm32-wasip2` target, the `openidea-plugin` CLI from [OpenIDEA v0.1.61](https://github.com/l0ng-ai/openidea/tree/v0.1.61) (API 1.24), and Go 1.22+ for the standalone example tests.

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
go -C examples/bookshop test ./...
go -C examples/bookshop vet ./...
RUSTFLAGS="--remap-path-prefix=$HOME=/home/builder" openidea-plugin build .
mkdir -p dist/unsigned
openidea-plugin pack . --out dist/unsigned/norosaroyan.go-endpoints-0.1.4.oiplugin
openidea-plugin check dist/unsigned/norosaroyan.go-endpoints-0.1.4.oiplugin
```

The Rust tests exercise the SDK mock with and without `editor.read`. The separate [router module](tests/routers) uses Go 1.26 and pinned framework versions. Its integration tests dispatch the same requests checked by Rust and verify `ServeMux` conflict examples against Go registration and dispatch. These dependencies are only for testing.

For the full local check, including the router tests, packaging and a disposable OpenIDEA host, use a separate checkout of the pinned SDK:

```sh
OPENIDEA_SOURCE=/absolute/path/to/openidea sh tests/verify.sh
```

Set `GO_ENDPOINTS_UI=1` for the OpenIDEA menu, toolbar, shortcut and sandboxed sidebar tests. These need the checkout's frontend dependencies, `playwright-core` on the Node module path, Chrome and `unzip`. For automated accessibility checks on the rendered sidebar, also set `GO_ENDPOINTS_AXE=1` and provide `axe-core` on the Node module path. Set `GO_ENDPOINTS_UPGRADE_FROM` to the absolute path of a local 0.1.0–0.1.3 archive to exercise an upgrade. The fixture uses a temporary project and leaves your regular IDE installation alone.
