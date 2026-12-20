// Render the archived sidebar with the pinned IDE's sandbox and message bridge.
const assert = require("node:assert/strict");
const { execFileSync } = require("node:child_process");
const { readFileSync } = require("node:fs");
const { join } = require("node:path");
const { chromium } = require("playwright-core");
const fixture = require("../dist/window-fixture.json");
const conflicts = require("../dist/conflicts-fixture.json");
const table = require("../dist/methods-fixture.json");

async function exercise(browser) {
  const bridge = readFileSync(join(process.env.OPENIDEA_SOURCE, "src/features/plugins/views/frame-bridge.js"), "utf8")
    .trim().replace(/;$/, "");
  const root = "http://openidea-plugin.localhost";
  const page = await browser.newPage({ viewport: { width: 325, height: 535 } });
  if (process.env.GO_ENDPOINTS_AXE) await page.addInitScript({ path: require.resolve("axe-core/axe.min.js") });
  page.setDefaultTimeout(4000);
  const errors = [];
  page.on("pageerror", e => errors.push(e.message));
  page.on("console", msg => { if (msg.type() === "error") errors.push(msg.text()); });
  await page.route("**/*", route => {
    const url = new URL(route.request().url());
    assert.equal(url.origin, root);
    const file = url.pathname.substring(1);
    assert.ok(["index.html", "sidebar.js", "style.css"].includes(file));
    const content = execFileSync("unzip", ["-p", process.env.GO_ENDPOINTS_ARCHIVE, `web/${file}`], { encoding: "utf8" });
    if (file !== "index.html") {
      return route.fulfill({ contentType: file.endsWith(".js") ? "text/javascript" : "text/css", body: content });
    }
    return route.fulfill({ contentType: "text/html",
      headers: { "Content-Security-Policy": `sandbox allow-scripts; default-src 'none'; script-src ${root} 'unsafe-inline'; style-src ${root}` },
      body: content.replace("<head>", () => `<head><script>(${bridge})(null)</script>`) });
  });
  await page.setContent(`<style>body{margin:0}iframe{width:100%;height:100%;border:0;display:block}</style>`);
  await page.evaluate(({ fixture, root }) => {
    const frame = document.createElement("iframe");
    frame.sandbox = "allow-scripts";
    frame.src = `${root}/index.html`;
    const send = msg => frame.contentWindow.postMessage({ tag: "openidea-view", ...msg }, "*");
    window.reply = body => send({ text: JSON.stringify(body) });
    window.theme = (dark, size = 13) => send({ theme: { dark, vars: { "--openidea-font-size": size + "px" } } });
    window.actions = [];
    window.rows = fixture.first;
    window.addEventListener("message", e => {
      if (e.source !== frame.contentWindow || !e.data.text) return;
      const request = JSON.parse(e.data.text);
      actions.push(request);
      const replies = { list: rows, refresh: window.refreshed || fixture.byFile, details: window.expanded || fixture.expanded, request: fixture.request, code: fixture.code,
        conflicts: window.pairs || fixture.conflicts, open: { opened: true }, site: { opened: true } };
      if (window.hold) return;
      reply({ ...replies[request.op], token: request.token });
    });
    document.body.append(frame);
  }, { fixture, root });
  const frame = page.frameLocator("iframe");
  const el = selector => frame.locator(selector);
  const button = name => frame.getByRole("button", { name, exact: true });
  const visible = text => frame.getByText(text, { exact: true }).first().waitFor({ state: "visible" });
  const last = () => page.evaluate(() => actions.at(-1));
  const shot = async name => {
    if (process.env.PREVIEW) {
      await el("body").evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
      await page.screenshot({ path: `${process.env.PREVIEW}-${name}.png` });
    }
  };
  const fit = async () => {
    const overflow = await el("body").evaluate(node => [node, ...node.querySelectorAll("nav, #search, #grouping, main, .group, .summary, .details, footer")]
      .filter(el => el.scrollWidth > el.clientWidth + 1).map(el => el.id || el.className || el.tagName));
    assert.deepEqual(overflow, []);
  };
  const audit = async () => {
    if (!process.env.GO_ENDPOINTS_AXE) return;
    const violations = await el("body").evaluate(async () => {
      const { violations } = await axe.run(document, {
        // The sandbox blocks fetch. Audit the rendered page without asking
        // axe to fetch the external stylesheet again for CSSOM inspection.
        preload: false,
        runOnly: { type:"tag", values:["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"] },
        resultTypes:["violations"],
      });
      return violations.map(v => [v.id, v.nodes.slice(0, 3).map(n => [n.target, n.failureSummary])]);
    });
    assert.deepEqual(violations, []);
  };

  await visible("2 routes");
  await fit();
  await audit();
  assert.match(await el("main").ariaSnapshot(), /button "Open handler for GET \/users\/\{id\} · show"/);
  await page.locator("iframe").focus();
  await page.keyboard.type("users");
  await visible("1 of 2 routes");
  assert.equal(await el("#query").inputValue(), "users");
  await page.keyboard.press("Escape");
  await visible("2 routes");
  await page.evaluate(() => theme(true));
  await el("html[data-theme=dark]").waitFor();
  await el("#query").fill("get users");
  await visible("1 of 2 routes");
  assert.equal((await last()).op, "list", "filtering stays in the frame");
  await el("#query").press("Shift+Enter");
  await page.waitForFunction(() => actions.at(-1).op === "open" && actions.at(-1).key === "registration");
  assert.equal((await last()).index, 1);
  await el("#query").press("ArrowDown");
  await el(".primary:focus").waitFor();
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => actions.at(-1).key === "handler");
  assert.equal((await last()).index, 1);
  await page.keyboard.press("ArrowRight");
  await el(".toggle[aria-expanded=true]").waitFor();
  await frame.getByRole("button", { name: /Open handler · show.*routes\.go:9/ }).waitFor();
  await fit();
  await audit();
  await shot("details");
  await page.keyboard.press("ArrowRight");
  await el(".jump:focus").filter({hasText:"Open handler"}).waitFor();
  await page.keyboard.press("ArrowDown");
  await el(".jump:focus").filter({hasText:"Open registration"}).waitFor();
  await page.keyboard.press("ArrowDown");
  await el(".jump:focus").filter({hasText:"Called"}).waitFor();
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => actions.at(-1).key === "call:0");
  await page.keyboard.press("ArrowLeft");
  await el(".primary:focus").waitFor();
  await el(".toggle[aria-expanded=false]").waitFor();
  await el(".source").click();
  await page.waitForFunction(() => actions.at(-1).key === "registration");
  await el("#query").press("Escape");
  await visible("2 routes");
  await el("#method").selectOption("POST");
  await visible("1 of 2 routes");
  assert.equal(await el(".path").textContent(), "/accounts");
  await page.evaluate(first => { window.rows = {...first, routes:first.routes.slice(1), total:1}; }, fixture.first);
  await button("Refresh endpoints").click();
  await visible("No matching methods");
  assert.equal(await el("#method").inputValue(), "POST");
  assert.equal(await el(".primary").count(), 0, "a refresh never opens up a removed method filter");
  await button("Clear filter").click();
  await visible("1 route");
  await page.evaluate(first => { window.rows = first; }, fixture.first);
  await button("Refresh endpoints").click();
  await visible("2 routes");
  await el("#query").fill("GET /users/42");
  await button("Match this request").click();
  await visible("1 route");
  assert.equal((await last()).value, "GET /users/42");
  await el("#query").press("Enter");
  await page.waitForFunction(() => actions.at(-1).op === "open" && actions.at(-1).key === "handler");
  await button("Code").click();
  await el("#query").fill("load");
  await el("#query").press("Enter");
  await visible("Called · load");
  await el("#query").press("Enter");
  await page.waitForFunction(() => actions.at(-1).op === "open" && actions.at(-1).key === "handler");
  await el(".via").click();
  await page.waitForFunction(() => actions.at(-1).key === "call:0");
  await el(".handler").filter({hasText:"show"}).click();
  await page.waitForFunction(() => actions.at(-1).key === "handler");
  await button("Conflicts").click();
  await visible("No conflicts found");
  await page.evaluate(report => { window.pairs = report; }, conflicts);
  await button("Refresh endpoints").click();
  await visible("GET /users/me");
  await fit();
  await audit();
  await shot("conflicts");
  await el(".jump").first().focus();
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => actions.at(-1).op === "site" && actions.at(-1).side === 1);
  await page.evaluate(() => { window.hold = true; });
  await button("Routes").click();
  await page.waitForFunction(() => actions.at(-1).op === "list");
  await page.evaluate(({ first, selection }) => {
    reply(selection);
    reply({ ...first, token: actions.at(-1).token });
    window.hold = false;
  }, fixture);
  await visible("Selected request");
  assert.equal(await el(".path").count(), 1);
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => actions.at(-1).op === "open" && actions.at(-1).key === "handler");
  await button("Show all").click();
  await visible("2 routes");
  const before = (await last()).token;
  await page.evaluate(message => reply(message), fixture.inspected);
  await visible("Endpoint details");
  await el(".primary:focus").waitFor();
  await frame.getByRole("button", { name: /Called · load.*routes\.go:10/ }).waitFor();
  assert.equal(await button("Details for GET /users/{id}").getAttribute("aria-expanded"), "true");
  assert.equal((await last()).token, before, "line details arrive in the first response");
  await page.keyboard.press("ArrowRight");
  await el(".jump:focus").filter({hasText:"Open handler"}).waitFor();
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => actions.at(-1).op === "open" && actions.at(-1).key === "handler");
  await audit();
  await shot("inspect");
  await page.evaluate(message => reply(message), table.inspected);
  const fallback = frame.getByRole("button", {name:/405 · Method not allowed.*routes\.go:/});
  await fallback.waitFor();
  await fallback.click();
  await page.waitForFunction(() => actions.at(-1).key === "fallback");
  assert.equal((await last()).index, table.inspected.routes[0].index);
  await fit();
  await audit();
  await shot("method");
  await page.evaluate(message => reply({...message, selection:"line", token:undefined}), table.methods);
  await el("#query").fill("PATCH /mux/editions/{id}");
  await el(".handler").filter({hasText:"muxChange"}).waitFor();
  assert.equal(await el(".primary").count(), 1);
  assert.equal(await el(".path").textContent(), "/mux/editions/{id:[0-9]+}");
  await el("#query").press("Enter");
  await page.waitForFunction(() => actions.at(-1).key === "handler");
  assert.equal((await last()).index, table.inspected.routes[0].index);
  await page.evaluate(message => reply(message), table.fallback);
  await visible("Related registrations");
  await el(".via").first().waitFor();
  assert.equal(await el(".via").count(), 5);
  assert.equal(await el(".via").first().textContent(), "405 fallback · rejectVerb");
  await el(".via").first().click();
  await page.waitForFunction(() => actions.at(-1).key === "fallback");
  assert.equal((await last()).index, table.fallback.routes[0].index);
  await fit();
  await audit();
  await page.evaluate(symbol => reply(symbol), fixture.symbol);
  await visible("Selected Go code");
  await visible("Called · load");
  await page.evaluate(symbol => reply({ ...symbol, byName:true }), fixture.symbol);
  await visible("Text matches");
  await page.evaluate(related => reply(related), fixture.related);
  await visible("Related registrations");
  await visible("Enter: registration");
  await frame.getByRole("button", {name:/Open registration for GET \/people · show/}).waitFor();
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => actions.at(-1).op === "open" && actions.at(-1).key === "registration");
  await page.keyboard.press("Shift+Enter");
  await page.waitForFunction(() => actions.at(-1).op === "open" && actions.at(-1).key === "handler");
  await el(".via").first().click();
  await page.waitForFunction(() => actions.at(-1).op === "open" && actions.at(-1).key === "call:0");
  await fit();
  await audit();
  await shot("related");
  await page.evaluate(({partial,largeHandler,limited}) => {
    reply(partial);
    window.rows = largeHandler;
    window.expanded = limited;
  }, fixture);
  await el("#coverage summary").click();
  assert.match(await el("#coverage").textContent(), /Some calls were skipped/);
  await button("Show all").click();
  await visible("3 routes");
  await button("Details for GET /more").click();
  await visible("Some calls were skipped. Open the handler to inspect the rest.");
  await fit();
  await page.evaluate(first => { window.rows = first; window.expanded = null; }, fixture.first);
  await page.evaluate(selection => reply({...selection, selection:"related", routes:[{...selection.routes[0], resolved:false}]}), fixture.selection);
  await visible("Related routes");
  await visible("Couldn’t locate this handler. Open the registration to inspect it.");
  await page.evaluate(file => reply(file), fixture.byFile);
  await visible("src/routes.go");
  await visible("2 of 2 routes");
  await el("#query").fill("accounts");
  await el("#method").selectOption("POST");
  await button("Refresh endpoints").click();
  await page.waitForFunction(() => actions.at(-1).op === "refresh");
  assert.deepEqual(Object.keys(await last()).sort(), ["op", "scope", "token"]);
  assert.equal((await last()).scope, fixture.byFile.scope);
  await el('main[aria-busy=false]').waitFor();
  assert.equal(await el("#query").inputValue(), "accounts");
  assert.equal(await el("#method").inputValue(), "POST");
  await visible("src/routes.go");
  await visible("1 of 2 routes");
  await page.evaluate(() => { window.hold = true; });
  await el(".primary").click();
  await page.waitForFunction(() => actions.at(-1).op === "open");
  await page.evaluate(first => {
    window.hold = false;
    reply({ ...first, stale:true, token:actions.at(-1).token });
  }, fixture.first);
  await page.waitForFunction(() => actions.at(-1).op === "refresh");
  await el('main[aria-busy=false]').waitFor();
  assert.match(await el("#notice").textContent(), /Routes changed/);
  await visible("src/routes.go");
  await visible("1 of 2 routes");
  await page.keyboard.press("Escape");
  await visible("2 routes");
  assert.equal(await button("Show all").count(),0);
  await page.evaluate(file => reply({...file, token:actions.at(-1).token - 1}), fixture.byFile);
  await el("#query").fill("users");
  await visible("1 of 2 routes");
  assert.equal(await button("Show all").count(),0, "a late refresh cannot reinstate a closed search");
  await page.evaluate(({symbol,first}) => {
    reply(symbol);
    window.refreshed = {...first, reset:"The selected file changed. Select the text again."};
  }, fixture);
  await visible("Selected Go code");
  await button("Refresh endpoints").click();
  await visible("The selected file changed. Select the text again.");
  await visible("2 routes");
  assert.equal(await button("Show all").count(),0);
  await page.evaluate(() => reply({ selection:"file", file:"broken.go", total:0, routes:[], partial:true,
    issues:["broken.go: Couldn’t parse the Go source."], empty:"Check for incomplete edits." }));
  await visible("No routes for this file");
  assert.match(await el("#empty").textContent(), /Check for incomplete edits\./);
  await button("Show all routes").click();
  await visible("2 routes");
  assert.equal(await el("#coverage").isHidden(), true);
  await page.evaluate(() => reply({ show: true }));
  await visible("2 routes");
  await page.evaluate(payload => reply(payload), fixture.denied);
  await visible(fixture.denied.notice);
  await visible("2 routes");

  const demo = fixture.first.routes[1];
  const grouped = [
    { path:"/api/v10/books", handler:"h.get", handlerAt:"internal/books/handler.go:12:8" },
    { path:"/api/v2/books", handler:"h.get", handlerAt:"internal/books/handler.go:12:8" },
    { path:"/api/v1/books", handler:"h.get", handlerAt:"internal/books/handler.go:12:8" },
    { path:"/api/v1/books", method:"POST", handler:"h.create", handlerAt:"internal/books/handler.go:15:8" },
    { path:"/api/v1/users", handler:"h.get", handlerAt:"internal/users/handler.go:12:8" },
    { path:"/api/v2beta1/users", handler:"h.get", handlerAt:"internal/users/handler.go:12:8" },
    { path:"/debug/v1-usage", method:null, handler:"unknown", handlerAt:null, resolved:false },
    { path:"/things/{v3}", handler:"inline function", handlerAt:"health.go:12:8" },
    { path:"/things/{v4}", handler:"inline function", handlerAt:"health.go:12:55" },
  ].map((row, index) => ({...demo,index,source:`routes.go:${index+1}`,framework:"Gorilla Mux",...row}));
  const groupBy = frame.getByRole("combobox", {name:"Group by"});
  const groupLabels = () => el(".group-name").allTextContents();
  const groupCounts = () => el(".group-count").allTextContents();
  await page.evaluate(routes => {window.rows={routes,total:routes.length,revision:"grouped"};},grouped);
  await button("Refresh endpoints").click();
  await visible("9 routes");
  assert.equal(await groupBy.inputValue(), "");
  const listToken = (await last()).token;
  await groupBy.selectOption("version");
  assert.deepEqual(await groupLabels(), ["v1","v2","v2beta1","v10","Unversioned"]);
  assert.deepEqual(await groupCounts(), ["3","1","1","1","3"]);
  assert.match(await el("main").ariaSnapshot(), /button "v1 3 routes"/);
  assert.equal(await el(".primary").count(),0);
  await shot("versions");
  await fit();
  await audit();
  await el("#query").press("ArrowDown");
  await el(".group:focus").filter({hasText:"v1"}).waitFor();
  await page.keyboard.press("ArrowRight");
  assert.equal(await el(".primary").count(),3);
  assert.equal((await last()).token, listToken, "grouping and expanding never rescan the project");
  await page.keyboard.press("ArrowRight");
  await el(".primary:focus").waitFor();
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => actions.at(-1).revision === "grouped" && actions.at(-1).index === 2);
  assert.equal((await last()).key,"handler");
  await el("#query").fill("users");
  assert.deepEqual(await groupLabels(),["v1","v2beta1"]);
  assert.deepEqual(await el(".handler").allTextContents(),["h.get","h.get"]);
  await el("#query").press("Escape");
  assert.equal(await el(".primary").count(),3,"clearing a temporary search restores the open groups");
  await el(".primary").first().focus();
  await page.keyboard.press("ArrowLeft");
  await el(".group:focus").waitFor();
  await page.keyboard.press("ArrowLeft");
  assert.equal(await el(".primary").count(),0);
  await button("Expand all").click();
  assert.equal(await el(".primary").count(),9);
  await el("#query").press("Shift+Enter");
  await page.waitForFunction(() => actions.at(-1).key==="registration" && actions.at(-1).index===2);
  await button("Collapse all").click();
  await el("#query").fill("books");
  assert.deepEqual(await groupCounts(),["2","1","1"]);
  assert.equal(await el(".primary").count(),4);
  await el("#method").selectOption("GET");
  assert.deepEqual(await groupCounts(),["1","1","1"]);
  await el(".group").nth(1).click();
  await button("Refresh endpoints").click();
  await el('main[aria-busy=false]').waitFor();
  assert.equal(await groupBy.inputValue(),"version");
  assert.equal(await el(".group").nth(1).getAttribute("aria-expanded"),"false");
  assert.equal(await el(".primary").count(),2);
  await el("#query").press("Escape");
  await groupBy.selectOption("handler");
  assert.equal(await el(".group").count(),6);
  assert.deepEqual(await el(".group").filter({hasText:"h.get"}).locator(".group-count").allTextContents(), ["3","2"]);
  assert.match(await el(".group").filter({hasText:"h.get"}).first().textContent(),/books\/handler.go:12/);
  assert.deepEqual(await el(".group").filter({hasText:"inline function"}).locator(".group-source").allTextContents(),
    ["health.go:12:8","health.go:12:55"],"same-line inline handlers have distinct visible labels");
  assert.equal(await el(".group").last().locator(".group-name").textContent(),"Unresolved handlers");
  await el(".group").filter({hasText:"users/handler.go"}).click();
  await el(".primary").first().click();
  await page.waitForFunction(() => actions.at(-1).index===4 && actions.at(-1).key==="handler");
  await shot("handlers");
  await fit();
  await audit();
  await groupBy.selectOption("package");
  assert.equal(await el(".group").count(),4);
  assert.equal(await el(".group").filter({hasText:"internal/books"}).locator(".group-count").textContent(),"4");
  await groupBy.selectOption("path");
  assert.equal(await el(".group").count(),8);
  assert.equal(await el(".group").filter({hasText:"/api/v1/books"}).locator(".group-count").textContent(),"2");
  await groupBy.selectOption("method");
  assert.equal(await el(".group").count(),3);
  assert.equal(await el(".group").filter({hasText:"GET"}).locator(".group-count").textContent(),"7");
  await groupBy.selectOption("framework");
  assert.deepEqual(await groupLabels(),["Gorilla Mux"]);
  assert.equal(await el(".primary").count(),9);
  await groupBy.selectOption("file");
  assert.deepEqual(await groupLabels(),["routes.go"]);
  await groupBy.selectOption("version");
  await el(".group").first().press("Space");
  await el('.group[aria-expanded=true]:focus').waitFor();
  await el(".group").nth(1).press("Enter");
  assert.equal(await el(".primary").count(),4);
  await el(".group").nth(1).press("ArrowDown");
  await el(".primary:focus").waitFor();
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => actions.at(-1).index===1 && actions.at(-1).key==="handler");
  await button("Conflicts").click();
  await visible("GET /users/me");
  assert.equal(await groupBy.count(),0);
  await button("Routes").click();
  await visible("9 routes");
  assert.equal(await groupBy.inputValue(),"version");
  await groupBy.selectOption("");
  assert.equal(await el(".group").count(),0);
  assert.deepEqual(await el(".path").allTextContents(),grouped.map(row=>row.path));

  const rows = Array.from({ length: 10000 }, (_, index) => ({
    ...demo, index, path: `/v1/books/${index}/reviews/{id}`, method: ["GET", "POST", "DELETE", "PATCH"][index % 4],
    handler: ["reviews.List", "reviews.Create", "reviews.Remove", "reviews.Update"][index % 4],
    source: `api/routes.go:${index + 7}`,
  }));
  rows[4].path = "/v1/overlong-name/" + "a".repeat(90);
  rows[5].handler = "<img onerror=alert(1)>";
  rows[6].resolved = false;
  rows[7].source = "admin/routes.go:7";
  rows[8].source = "internal/catalog/routes.go:23";
  rows[9].source = "internal/orders/routes.go:24";
  rows[10].source = "internal/very_long_package_for_a_small_sidebar/routes.go:818";
  await page.evaluate(routes => { window.rows = { routes, total: routes.length, revision: "example", partial: true,
    issues:["api/broken.go: Couldn’t parse the Go source.", "The scan reached its file limit."] }; }, rows);
  await button("Refresh endpoints").click();
  await visible("10000 routes");
  assert.equal(await el("li").count(), 100);
  assert.equal(await el("img").count(), 0);
  assert.equal(await el(".source").nth(0).textContent(), "api/routes.go:7");
  assert.equal(await el(".source").nth(7).textContent(), "admin/routes.go:7");
  assert.equal(await el(".source").nth(8).textContent(), "catalog/routes.go:23");
  assert.equal(await el(".source").nth(9).textContent(), "orders/routes.go:24");
  assert.equal(await el(".source").nth(8).getAttribute("title"), "Open registration · internal/catalog/routes.go:23");
  assert.equal(await el(".source").nth(10).evaluate(el => el.scrollWidth <= el.clientWidth + 1), true,
    "long package names should leave the registration line visible");
  await fit();
  await shot("dark");
  await el("#coverage summary").click();
  await visible("api/broken.go: Couldn’t parse the Go source.");
  await fit();
  await el("#coverage summary").click();
  await el(".primary").nth(6).click();
  await page.waitForFunction(() => actions.at(-1).index === 6 && actions.at(-1).key === "registration");
  await el(".primary").nth(6).press("Shift+Enter");
  assert.equal((await last()).key, "registration");
  await el(".primary").nth(99).focus();
  await page.keyboard.press("ArrowDown");
  await el("li[aria-posinset='101'] .primary:focus").waitFor();
  await el("main").evaluate(main => main.scrollTop = main.scrollHeight);
  await el("li").nth(202).waitFor();
  await groupBy.selectOption("path");
  assert.equal(await el(".group").count(),100);
  assert.equal(await el(".primary").count(),0);
  await el(".group").nth(99).focus();
  await page.keyboard.press("ArrowDown");
  await el("li[aria-posinset='101'] .group:focus").waitFor();
  const at101 = await el(".group:focus .group-name").textContent();
  await page.keyboard.press("ArrowRight");
  await page.keyboard.press("ArrowRight");
  assert.equal(await el(".primary:focus .path").textContent(),at101);
  await page.keyboard.press("ArrowLeft");
  await page.keyboard.press("ArrowLeft");
  assert.equal(await el(".group:focus .group-name").textContent(),at101);
  await button("Expand all").click();
  assert.equal(await el("li").count(),100,"expanding all still pages the list");
  await el("#query").fill("/9999/");
  await visible("1 of 10000 routes");
  assert.deepEqual(await groupLabels(),["/v1/books/9999/reviews/{id}"]);
  assert.equal(await el(".primary").count(),1);
  await groupBy.selectOption("");
  await visible("1 of 10000 routes");
  await el("#query").press("Enter");
  await page.waitForFunction(() => actions.at(-1).index === 9999);
  await page.evaluate(() => theme(false, 15));
  await el("html[data-theme=light]").waitFor();
  for (const width of [400, 290, 230, 180]) {
    await page.setViewportSize({ width, height: 460 });
    await fit();
    if (width === 290) await shot("light");
  }
  await page.setViewportSize({ width:325, height:535 });
  await page.evaluate(() => theme(false, 26));
  await el('html[style*="26px"]').waitFor();
  await fit();
  await audit();
  await page.evaluate(() => theme(false));
  await page.evaluate(() => { window.hold = true; });
  await el(".primary").click();
  await page.waitForFunction(() => actions.at(-1).op === "open");
  await page.evaluate(first => {
    reply({ ...first, stale: true, token: actions.at(-1).token });
    window.hold = false;
    window.rows = { routes: [], total: 0 };
  }, fixture.first);
  await visible("0 of 2 routes");
  assert.equal(await el("#query").inputValue(), "/9999/");
  assert.match(await el("#notice").textContent(), /Routes changed/);
  await el("#query").press("Escape");
  await visible("2 routes");
  await button("Refresh endpoints").click();
  await visible("No Go routes found");
  assert.deepEqual(errors, []);
  console.log("Passed sandboxed sidebar: all seven groupings, filters, request and code search, keyboard navigation, selection on cold open, stale replies, 10,000 rows and groups, compact and large text layouts.");
}

(async () => {
  const browser = await chromium.launch({ channel: "chrome" });
  try { await exercise(browser); } finally { await browser.close(); }
})().catch(err => { console.error(err); process.exitCode = 1; });
