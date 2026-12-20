# 0.1.4

First signed release for OpenIDEA. Upgrade from the local 0.1.3 build to receive the signed package. Route matching and permissions are unchanged.

- Browse Go routes on the right sidebar, group them by API version or handler and jump between registrations and Go code.
- Find matching routes from a request, a selection in the editor, a file or a folder. Search runs locally and sends no HTTP requests.
- Inspect Gorilla Mux method maps with separate links to each handler and its 405 fallback.

## 0.1.3

- Group the sidebar by API version, handler, package, path, method, framework or registration file. Group counts follow the current filters. Handlers with the same name in different packages stay separate.
- Expand or collapse all groups, browse by keyboard and clear a search to return to the groups you had open.
- Use **Show Endpoint Details** from a shared Gorilla Mux registration loop and **Go to Related Endpoint** from its 405 fallback. Handler maps also preserve per-method middleware, typed handlers and inline 405 destinations.

## 0.1.2

- Fix Gorilla Mux helpers that register a map of methods and handlers. A route opens its own handler and links to the method in the caller's map. A verified 405 fallback appears in the details instead of an extra `ANY` row.
- Right-click a registration or hover at the left edge of its line and choose **Show Endpoint Details**. A single match opens with its destinations expanded. Requires optional editor read access.
- Filter by `/books/{id}` even when the router declares `/books/{id:[0-9]+}`. Filenames include the package folder when needed, and line numbers stay visible in narrow sidebars.
- Find more calls in longer handlers.
- Allow extra space for comments in heavily documented projects and recognize generated Swag documentation so it doesn't crowd out application code.

## 0.1.1

- Open Go Endpoints on the right sidebar, from Tools, the toolbar or the Go editor's right-click menu. Use ⌃⌘E on macOS or Ctrl+Alt+G on Windows and Linux.
- Filter routes as you type and open handlers, registrations, middleware and calls directly from the list.
- Search selected request patterns, concrete URLs and Go names from the editor with optional editor read access.
- Use **Go to Related Endpoint** to jump between a registration and its handler without selecting text. Choose from the sidebar when more than one route matches.
- Navigate from Gorilla Mux builder calls and local handler variables. Call searches prioritize direct calls and flag incomplete results.
- Right-click a Go editor tab, file or folder to find its registrations, router setup, handlers, middleware and calls.
- Select a handler or middleware reference to find that registration. Select a method declaration to find all its routes, even if other types have a method with the same name.
- Browse Gorilla Mux routes, including chained method and host restrictions, subrouters, middleware and encoded paths.
- Expand **Partial results** to see skipped files and scan limits. Ambiguous module paths no longer link to unrelated Go packages.
- Keep your filters when refreshing a search. After a source edit, choose from fresh results before opening a destination.
- Match requests, search code and compare conflicting routes in the sidebar. A stale selection refreshes the list before navigation.

## 0.1.0

- Browse Go HTTP routes in Search Everywhere and the HTTP Client.
- Find matching registrations by URL, method and concrete parameter values.
- Navigate to handlers, router setup, middleware and calls. Search in reverse from a function or file.
- Find repeated patterns and inspect concrete requests that demonstrate `ServeMux` conflicts.
- Match framework-specific escaping, HEAD handling, case, trailing slashes, mounts and middleware.
- Follow paths, handlers and middleware through repeated registration helpers and router factories.
