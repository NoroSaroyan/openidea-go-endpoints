(() => {
  "use strict";
  const ide = window.openidea;
  const $ = id => document.getElementById(id);
  const query = $("query"), method = $("method"), results = $("results");
  const grouping = $("grouping"), groupBy = $("groupBy"), fold = $("fold");
  const main = document.querySelector("main");
  const modes = document.querySelectorAll("[data-mode]");
  // OpenIDEA redirects the first keystroke in a sandboxed tool window to
  // its autofocus field, including on WebKit where focus() can be ignored.
  query.autofocus = true;
  const fields = {
    list: ["Filter routes", "Filter paths or handlers"],
    request: ["HTTP request", "GET /users/42"],
    code: ["Go name or file", "Handler, call or Go file"],
  };
  let mode = "list", data, shown = [], groups = [], entries = [], rendered = 0;
  // Filtering temporarily opens matching groups. Clearing the search should
  // bring the user back to their previous choice of expanded packages, etc.
  const folds = new Map(), filteredFolds = new Map();
  const foldState = () => query.value.trim() || method.value ? filteredFolds : folds;
  const names = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });
  let rowNodes = new WeakMap();
  let token = Date.now(), pending, active;
  const count = (n, label) => `${n} ${label}${n === 1 ? "" : "s"}`;
  const routePath = row => (row.host || "") + row.path + (row.prefix ? " (prefix)" : "");
  const routeTitle = row => `${row.method || "ANY"} ${routePath(row)}`;
  const filename = source => source.replace(/:\d+$/, "");
  const shortNames = path => {
    const parts = path.split(/[/\\]/);
    return [parts.at(-1), parts.slice(-2).join("/")];
  };
  const locations = new Map();
  const node = (tag, text) => {
    const el = document.createElement(tag);
    el.textContent = text;
    return el;
  };
  function notice(text, error = false) {
    $("notice").textContent = text || "";
    $("notice").hidden = !text;
    $("notice").classList.toggle("error", error);
  }
  function clear() {
    data = active = undefined;
    shown = groups = entries = [];
    rowNodes = new WeakMap();
    grouping.hidden = true;
    locations.clear();
    results.replaceChildren();
    $("empty").hidden = $("more").hidden = $("selection").hidden = $("coverage").hidden = true;
    $("coverage").open = false;
    $("count").textContent = $("hint").textContent = "";
    main.scrollTop = 0;
    notice("");
  }
  function empty(title, help, label, action) {
    const box = $("empty");
    box.hidden = false;
    box.replaceChildren(node("strong", title), document.createTextNode(help));
    if (action) {
      const link = node("button", label);
      link.onclick = action;
      box.append(link);
    }
  }
  function send(op, values = {}, target) {
    pending = { op, target };
    main.setAttribute("aria-busy", "true");
    $("count").textContent = op === "open" || op === "site" ? "Opening source…" : "Reading routes…";
    ide.postMessage(JSON.stringify({ token: ++token, op, ...values }));
  }
  function choose(next, value = "") {
    token++;
    pending = undefined;
    mode = next;
    folds.clear();
    filteredFolds.clear();
    clear();
    main.setAttribute("aria-busy", "false");
    for (const button of modes) button.setAttribute("aria-pressed", String(button.dataset.mode === mode));
    $("search").hidden = mode === "conflicts";
    method.hidden = mode !== "list";
    method.value = "";
    $("find").hidden = mode === "list";
    query.value = value;
    if (fields[mode]) {
      query.setAttribute("aria-label", fields[mode][0]);
      query.placeholder = fields[mode][1];
      query.maxLength = mode === "request" ? 16384 : 256;
    }
    if (mode === "request") {
      empty("Match a request", "Enter a path or URL, with or without a method. Nothing is sent.");
    } else if (mode === "code") {
      empty("Find routes that use this code", "Enter a handler, middleware, called function or Go filename.");
    }
  }
  function change(next, value = "") {
    choose(next, value);
    if (mode !== "conflicts") query.focus();
    if (mode === "list" || mode === "conflicts" || value) submit();
  }
  function submit() {
    const value = query.value.trim();
    if (mode === "request" || mode === "code") {
      if (!value) {
        query.focus();
        return;
      }
      clear();
      send(mode, { value });
    } else {
      clear();
      send(mode);
    }
  }
  function refresh(changed = false) {
    if (data?.scope) send("refresh", { scope: data.scope });
    else submit();
    if (pending) pending.changed = changed;
  }
  function jump(label, source, onClick) {
    const button = node("button", label);
    button.className = "jump";
    button.append(node("span", source));
    button.onclick = onClick;
    return button;
  }
  function open(row, key, summary) {
    active?.classList.remove("current");
    active = summary;
    active.classList.add("current");
    send("open", { revision: data.revision, index: row.index, key });
  }
  function details(li, row, { items, callsLimited }) {
    const box = li.querySelector(".details");
    box.replaceChildren(node("p", `${row.framework} · ${routeTitle(row)}`));
    for (const { key, label, source } of items) {
      box.append(jump(label, source, () => open(row, key, li.firstElementChild)));
    }
    if (callsLimited) box.append(node("p", "Some calls were skipped. Open the handler to inspect the rest."));
    li.querySelector(".toggle").setAttribute("aria-expanded", "true");
    box.hidden = false;
  }
  function route(row) {
    const li = $("route").content.firstElementChild.cloneNode(true);
    const el = cls => li.querySelector("." + cls);
    const summary = el("summary"), toggle = el("toggle"), primary = el("primary");
    const title = routeTitle(row);
    const at = row.resolved && !data.reverse ? "handler" : "registration";
    const alternate = data.reverse && row.resolved ? "handler" : "registration";
    primary.title = `Open ${at} · ${title} · ${row.framework}` + (row.resolved ? ` · Shift+Enter: ${alternate}` : "");
    primary.setAttribute("aria-label", `Open ${at} for ${title} · ${row.handler}`);
    primary.onclick = () => open(row, at, summary);
    el("method").textContent = el("method").dataset.verb = row.method || "ANY";
    el("path").textContent = routePath(row);
    const handler = el("handler"), source = el("source");
    handler.textContent = row.viaKey === "handler" ? row.via : row.handler;
    handler.title = `Open ${row.resolved ? "handler" : "registration"} · ${row.handler}`;
    handler.setAttribute("aria-label", `${handler.title} · ${title}`);
    handler.onclick = () => open(row, row.resolved ? "handler" : "registration", summary);
    const path = filename(row.source);
    const short = shortNames(path).find(name => locations.get(name) === path);
    source.append(node("span", short || path), row.source.slice(path.length));
    source.title = `Open registration · ${row.source}`;
    source.setAttribute("aria-label", `${source.title} · ${title}`);
    source.onclick = () => open(row, "registration", summary);
    const other = alternate === "handler" ? handler : source;
    other.setAttribute("aria-keyshortcuts", "Shift+Enter");
    if (row.via && row.viaKey !== "handler") {
      const via = el("via");
      via.hidden = false;
      via.textContent = row.via;
      via.title = row.viaKey === "registration" ? `Open registration · ${row.source}` : `Open ${row.via}`;
      via.setAttribute("aria-label", `${via.title} · ${title}`);
      via.onclick = () => open(row, row.viaKey, summary);
    }
    toggle.title = "Show handler, registration, middleware and calls";
    toggle.setAttribute("aria-label", `Details for ${title}`);
    toggle.onclick = () => {
      const box = el("details");
      if (box.hidden && !box.children.length) {
        send("details", { revision: data.revision, index: row.index }, { li, row });
      } else {
        box.hidden = !box.hidden;
        toggle.setAttribute("aria-expanded", String(!box.hidden));
      }
    };
    if (row.details) details(li, row, row.details);
    return li;
  }
  function conflict(pair, index) {
    const li = node("li", "");
    li.className = "conflict";
    const label = node("p", pair.example ? "Both match " : "Repeated pattern");
    if (pair.example) label.append(node("strong", pair.example));
    li.append(label);
    pair.entries.forEach((entry, side) => {
      li.append(jump(entry.title, `${entry.handler} · ${entry.source}`, () => {
        send("site", { revision: data.revision, index, side });
      }));
    });
    return li;
  }
  function groupKey(row) {
    switch (groupBy.value) {
      case "version":
        return row.path.match(/\/(v\d+(?:\.\d+)*(?:-?(?:alpha|beta|rc)\d*)?)(?=\/|$)/i)?.[1].toLowerCase();
      case "handler": return row.handlerAt;
      case "package": return row.handlerAt?.split(/[/\\]/).slice(0, -1).join("/") || (row.handlerAt ? "." : null);
      case "path": return routePath(row);
      case "method": return row.method || "ANY";
      case "framework": return row.framework;
      case "file": return filename(row.source);
    }
  }
  function groupRows(rows) {
    const buckets = new Map();
    const sources = new Map();
    for (const row of rows) {
      const key = groupKey(row);
      if (!buckets.has(key)) {
        let label = key, source = "";
        if (!key) label = groupBy.value === "version" ? "Unversioned" : "Unresolved handlers";
        else if (groupBy.value === "handler") {
          label = row.handler;
          source = shortNames(key)[1].replace(/:\d+$/, "");
          // Retain full paths and columns when two declarations would look
          // identical, e.g. two inline functions on a single source line.
          const other = sources.get(source);
          if (other) { other.source = other.key; source = key; }
        } else if (groupBy.value === "package" && key === ".") label = "Project root";
        const group = { key, label, source, members: [] };
        if (source) sources.set(source, group);
        buckets.set(key, group);
      }
      buckets.get(key).members.push(row);
    }
    // Keep the search order inside each group. Unknowns come after named groups.
    const list = [...buckets.values()].sort((a, b) => Number(!a.key) - Number(!b.key)
      || names.compare(a.label, b.label) || names.compare(a.key, b.key));
    const state = foldState();
    const compact = list.length > 1 && state === folds && !data.selection;
    for (const group of list) group.closed = state.get(group.key) ?? compact;
    return list;
  }
  function heading(group) {
    const li = node("li", ""), heading = node("h2", ""), button = node("button", "");
    heading.className = "group-heading";
    button.className = "group";
    const title = group.source ? `${group.label} · ${group.key}` : group.label;
    button.title = title;
    button.append($("route").content.querySelector(".toggle svg").cloneNode(true));
    for (const [part, text] of [["name", group.label], ["source", group.source], ["count", group.members.length]]) {
      if (!text) continue;
      const span = node("span", text);
      span.className = `group-${part}`;
      button.append(" ", span);
    }
    const unit = node("span", group.members.length === 1 ? " route" : " routes");
    unit.className = "visually-hidden";
    button.append(unit);
    button.onclick = () => {
      group.closed = !group.closed;
      foldState().set(group.key, group.closed);
      layout(entries.indexOf(group));
    };
    heading.append(button);
    li.append(heading);
    return li;
  }
  // Only page through visible entries. A folded group costs one list item,
  // regardless of the number of routes it contains.
  function layout(anchor) {
    const scroll = main.scrollTop;
    entries = groups.length ? groups.flatMap(g => g.closed ? [g] : [g, ...g.members]) : shown;
    fold.hidden = !groups.length;
    fold.textContent = groups.some(g => !g.closed) ? "Collapse all" : "Expand all";
    rendered = 0;
    results.replaceChildren();
    more((anchor ?? 0) + 100);
    if (anchor !== undefined) results.children[anchor].querySelector(".group").focus({preventScroll:true});
    main.scrollTop = anchor === undefined ? 0 : scroll;
    status();
  }
  function more(size = 100) {
    $("more").textContent = mode === "conflicts" ? "Show more pairs" : groups.length ? "Show more" : "Show more routes";
    const fragment = document.createDocumentFragment();
    const end = Math.min(entries.length, rendered + size);
    for (; rendered < end; rendered++) {
      const entry = entries[rendered];
      let row = rowNodes.get(entry);
      if (!row) {
        row = entry.members ? heading(entry) : mode === "conflicts" ? conflict(entry, rendered) : route(entry);
        if (groups.length) rowNodes.set(entry, row);
      }
      if (entry.members) row.querySelector(".group").setAttribute("aria-expanded", String(!entry.closed));
      row.setAttribute("aria-posinset", rendered + 1);
      row.setAttribute("aria-setsize", entries.length);
      fragment.append(row);
    }
    results.append(fragment);
    $("more").hidden = end === entries.length;
  }
  function status() {
    if (!data) return;
    const filtered = mode === "list" && (method.value || query.value.trim() || data.selection);
    $("count").textContent = mode === "conflicts" ? count(shown.length, "pair")
      : filtered ? `${shown.length} of ${count(data.total, "route")}` : count(shown.length, "route");
    $("hint").textContent = !shown.length ? "" : mode === "conflicts" ? "Open either registration"
      : groups.length ? count(groups.length, "group")
      : data.reverse ? "Enter: registration" : "Enter to open";
  }
  function render() {
    if (!data) return;
    const text = query.value.trim();
    const terms = text.toLowerCase().split(/\s+/);
    shown = mode === "conflicts" ? data.pairs : mode !== "list" ? data.routes : data.routes.filter(row => {
      if (method.value && (row.method || "ANY") !== method.value) return false;
      if (!text) return true;
      const haystack = [routeTitle(row), row.normalized, row.handler, row.handlerAt, row.framework, row.source, row.via].join(" ").toLowerCase();
      return terms.every(t => haystack.includes(t));
    });
    grouping.hidden = mode === "conflicts" || data.routes.length < 2;
    groups = !grouping.hidden && groupBy.value ? groupRows(shown) : [];
    rowNodes = new WeakMap();
    $("empty").hidden = true;
    layout();
    if (shown.length) return;
    if (mode === "conflicts" && data.total) {
      empty(data.partial ? "No conflicts in the results checked" : "No conflicts found",
        data.partial ? "Some registrations or comparisons were skipped."
          : `Checked ${count(data.total, "registration")} for repeated patterns and ServeMux conflicts.`);
    } else if (data.file && !data.routes.length) {
      empty(data.selection === "folder" ? "No routes in this folder" : "No routes for this file",
        data.empty, "Show all routes", () => change("list"));
    } else if (!data.total && data.selection !== "related" && data.selection !== "line") {
      empty("No Go routes found", "Open a project with net/http, Gin, Chi, Gorilla Mux, Echo or Fiber routes. Test and generated files are skipped.", "Refresh", submit);
    } else if (mode !== "list" || !data.routes.length) {
      empty("No matching routes", data.empty || "Check the path or Go name.", "Show all routes", () => change("list"));
    } else if (text) {
      const isRequest = /^(?:[a-z-]+\s+)?(?:\/|https?:\/\/)/i.test(text);
      empty("No matching routes", "Try fewer words or change the method.", isRequest ? "Match this request" : "Search calls and middleware",
        () => change(isRequest ? "request" : "code", text));
    } else {
      empty("No matching methods", "Choose another method.", "Clear filter", () => { method.value = ""; render(); });
    }
  }
  function receive(message) {
    if (message.show) {
      if (pending?.op !== "list") change("list");
      else { query.value = method.value = ""; query.focus(); }
      if (message.notice) notice(message.notice);
      return;
    }
    const fromMenu = message.selection && message.token === undefined;
    if (fromMenu) {
      choose("list");
    } else if (message.token !== token || !pending) return;
    // A changed source invalidates every old index. Repeat the search, never
    // the jump. A normal list response can reuse the local text filter.
    if (message.stale && (mode !== "list" || data?.scope)) {
      refresh(true);
      return;
    }
    const { target, changed, op } = pending || {};
    pending = undefined;
    main.setAttribute("aria-busy", "false");
    if (message.error) {
      $("count").textContent = "";
      notice(message.error, true);
      status();
      return;
    }
    if (message.opened || message.items) {
      if (target?.li.isConnected && message.revision === data?.revision && message.index === target.row.index) {
        details(target.li, target.row, message);
      }
      status();
      return;
    }
    if (message.reset) choose("list");
    else if (op === "refresh" || message.stale) clear();
    data = message;
    const notes = [];
    if (data.reset) notes.push(data.reset);
    else if (data.stale || changed) notes.push("Routes changed. Choose a destination from the refreshed list.");
    else if (data.selection === "related" && !data.reverse && data.routes.length === 1 && !data.routes[0].resolved) {
      notes.push("Couldn’t locate this handler. Open the registration to inspect it.");
    }
    if (data.issues?.length) {
      $("coverage").querySelector("div").replaceChildren(...data.issues.map(issue => node("p", issue)));
      $("coverage").hidden = false;
    } else if (data.partial) notes.push("Partial results. Some files, routes or checks were skipped.");
    if (notes.length) notice(notes.join(" "));
    if (mode === "list") {
      const previous = method.value;
      const verbs = [...new Set(data.routes.map(r => r.method || "ANY"))].sort();
      if (previous && !verbs.includes(previous)) verbs.push(previous);
      method.replaceChildren(new Option("All methods", ""), ...verbs.map(v => new Option(v, v)));
      method.hidden = verbs.length < 2 && !previous;
      method.value = previous;
      if (data.selection) {
        $("selection").hidden = false;
        const label = $("selection").firstElementChild;
        label.textContent = data.file || (data.byName ? "Text matches"
          : data.selection === "line" ? "Endpoint details"
          : data.selection === "related" ? data.reverse ? "Related registrations" : "Related routes"
          : data.selection === "code" ? "Selected Go code" : "Selected request");
        label.title = label.textContent;
      }
    }
    // Resolve filenames once for the whole list. Keep the parent package
    // when several files share a name, even after filtering down to one row.
    for (const row of data.routes || []) {
      const path = filename(row.source);
      for (const name of shortNames(path)) {
        if (!locations.has(name)) locations.set(name, path);
        else if (locations.get(name) !== path) locations.set(name, null);
      }
    }
    render();
    if (fromMenu || changed || data.stale) (results.querySelector(".primary, .jump") || results.querySelector(".group") || query).focus();
  }

  for (const button of modes) button.onclick = () => change(button.dataset.mode);
  $("refresh").onclick = () => refresh();
  $("find").onclick = submit;
  $("reset").onclick = () => change("list");
  groupBy.onchange = () => { folds.clear(); filteredFolds.clear(); render(); };
  method.onchange = () => { filteredFolds.clear(); render(); };
  fold.onclick = () => {
    const close = groups.some(g => !g.closed);
    const state = foldState();
    for (const g of groups) { g.closed = close; state.set(g.key, close); }
    layout();
  };
  query.oninput = () => {
    if (mode === "list") { filteredFolds.clear(); render(); }
    else if (data || pending || !$("notice").hidden) choose(mode, query.value);
  };
  $("more").onclick = () => {
    const last = results.lastElementChild;
    more();
    last?.nextElementSibling?.querySelector(".group, .primary, .jump").focus();
  };
  new IntersectionObserver(entries => {
    if (entries[0].isIntersecting && !$("more").hidden) more();
  }, { root: main, rootMargin: "300px" }).observe($("more"));
  document.addEventListener("keydown", e => {
    if (e.isComposing || e.defaultPrevented) return;
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "f" && mode !== "conflicts") {
      e.preventDefault();
      query.focus();
      query.select();
      return;
    }
    if (e.metaKey || e.altKey || e.ctrlKey) return;
    const li = e.target.closest("li");
    const inQuery = e.target === query || document.activeElement === query;
    if (e.shiftKey) {
      if (e.key === "Enter" && (inQuery || e.target.matches(".primary"))) {
        const other = (li || results).querySelector('[aria-keyshortcuts="Shift+Enter"]');
        if (other) { e.preventDefault(); other.click(); }
      }
      return;
    }
    if (e.key === "Escape" && (query.value || method.value || data?.selection || mode !== "list")) {
      if (mode !== "list" || data?.selection) change("list");
      else { query.value = method.value = ""; filteredFolds.clear(); render(); query.focus(); }
    } else if (inQuery && e.key === "Enter") {
      if (results.firstElementChild) (results.querySelector(".primary") || results.querySelector(".group")).click();
      else if (mode !== "list") submit();
      else if (!$("empty").hidden) $("empty").querySelector("button")?.click();
    } else if ((inQuery || li) && (e.key === "ArrowDown" || e.key === "ArrowUp")) {
      const down = e.key === "ArrowDown";
      const jump = e.target.closest(".jump");
      const adjacent = down ? jump?.nextElementSibling : jump?.previousElementSibling;
      if (adjacent?.matches(".jump")) adjacent.focus();
      else if (jump && !down && mode !== "conflicts") li.querySelector(".primary").focus();
      else {
        if (down && li && !li.nextElementSibling && !$("more").hidden) more();
        const next = !li ? results.firstElementChild : down ? li.nextElementSibling : li.previousElementSibling;
        if (next) next.querySelector(!down && mode === "conflicts" ? ".jump:last-child" : ".group, .primary, .jump").focus();
        else if (!down && mode !== "conflicts") query.focus();
      }
    } else if (li && mode !== "conflicts" && (e.key === "ArrowRight" || e.key === "ArrowLeft")) {
      const right = e.key === "ArrowRight";
      const group = li.querySelector(".group");
      if (group) {
        if (group.getAttribute("aria-expanded") !== String(right)) group.click();
        else if (right) {
          if (!li.nextElementSibling) more();
          li.nextElementSibling?.querySelector(".primary")?.focus();
        }
      } else if (li.querySelector(".details").hidden === right) {
        li.querySelector(".toggle").click();
        if (!right) li.querySelector(".primary").focus();
      } else if (right) li.querySelector(".jump")?.focus();
      else if (groups.length) {
        let prev = li.previousElementSibling;
        while (prev && !prev.querySelector(".group")) prev = prev.previousElementSibling;
        prev?.querySelector(".group").focus();
      } else li.querySelector(".primary").focus();
    } else return;
    e.preventDefault();
  });
  ide.onMessage(text => receive(JSON.parse(text)));
  submit();
})();
