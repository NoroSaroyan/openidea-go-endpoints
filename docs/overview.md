# Go Endpoints

Click **Go Endpoints** on the right sidebar or right-click inside a Go file and choose **Go Endpoints**. The shortcut is **⌃⌘E** on macOS or **Ctrl+Alt+G** on Windows and Linux when available. You can also use **Tools → Go Endpoints**.

Filter by path, method, handler or file. Click a path for the handler, the filename for the registration, or the arrow for related code. From the filter box, press **Enter** for the first handler or **Shift+Enter** for its registration. Select `GET /users/{id}` or a Go name in the editor and right-click **Find Endpoints for Selection** to narrow the list.

Choose **Group by → API version** to compare `v1` and `v2`, or **Handler** to see which routes share an implementation. Groups also support package, path, method, framework and registration file. Filter the list to update the counts. **None** restores the original order.

Right-click a recognized registration or hover at the left edge of its line and choose **Show Endpoint Details**. One match opens with its destinations expanded. For a direct jump, choose **Go to Related Endpoint**. From inside a handler, middleware or called function, the same action returns to the registration. If several routes match, choose one in the sidebar.

For Gorilla Mux helpers that loop over a literal map of methods and handlers, open the registration to see the exact method in the caller's map. A verified **405 · Method not allowed** fallback has its own link in the route details. From the fallback, **Go to Related Endpoint** shows which routes use it.

With no text selected, right-click **Find Endpoints for File** to see routes that use the current file. You can also right-click a Go editor tab, a Go file or a folder in the project tree. File and folder searches work without editor read access. Expand **Partial results** to see which files or checks were skipped.

Paste `GET /v1/books/42` into **Go Endpoints: Find by Request…** to find the matching Go route. Open the handler, jump to the registration or mount, and inspect middleware and calls. If several routes match, choose by handler and source location.

Use **Find by Handler or Call…** with a name such as `Lookup` or a filename to find routes that depend on that code. **Browse Routes…** lists registrations. Routes also appear in Search Everywhere and the HTTP Client with normalized paths such as `/v1/books/{id}`. Type that path in **Routes** to find `/v1/books/{id:[0-9]+}`.

**Find Route Conflicts…** checks repeated registrations on the same router. For ambiguous `ServeMux` patterns it shows a request both would handle, with links to each registration.

Supports `net/http` including Go 1.22 patterns, Gin, Chi, Gorilla Mux, Echo and Fiber. Analysis follows known router types, literal paths, constants, nested groups and mounts. When a helper registers several routes, **Open router setup** shows which call supplied the path and handler. Dynamic routes may be missing. Results can span several applications or build configurations.

Browsing needs project read access. Optional editor read access enables registration actions while editing and lookups from the caret or selection. Analysis stays local. Finding a request does not send it.
