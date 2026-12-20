// Installed Wasm contributions projected by the pinned OpenIDEA workbench.
import { readFileSync } from "node:fs";
import { afterEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { _setActiveEditor } from "@/editor/api";
import { showEditorContextMenu } from "@/editor/core/contextMenus";
import { setHoverActions } from "@/platform/hoverActions";
import { registerAction } from "@/platform/actions";
import { commands as ipc } from "@/platform/ipc";
import { setContext, useContextKeys } from "@/platform/context";
import { bindingsFor, defaultPreset, installKeyboardDispatcher, useKeymap } from "@/platform/keymap";
import { usePlatform } from "@/platform/platformInfo";
import { ContextMenuHost, hideContextMenu, showContextMenu } from "@/ui";
import { ContributedToolbar } from "@/workbench/ContributedToolbar";
import { useContributions, useMenuSlotItems } from "@/workbench/contributions";
import { createMemoryPluginsBackend, setPluginsBackend } from "../backend";
import { defineBuiltinUiPoints } from "../points";
import { clearUiContributions, syncUiContributions } from "../projection";
import { usePlugins } from "../store";
import { pluginMenuItems, startViewUi } from "../uiPoints";
import { FRAME_TAG } from "../views/frame";
import { deliverViewMessage } from "../views/viewStore";

const root = process.env.GO_ENDPOINTS_ROOT;
const fixture = JSON.parse(readFileSync(`${root}/dist/window-fixture.json`, "utf8"));
const icon = readFileSync(`${root}/routes.svg`, "utf8");
const { id, commands, menus, keymaps, views } = fixture;
const items = [...commands, ...menus, ...keymaps, ...views];
const show = `plugin.${id}.show`;
const initialPlatform = usePlatform.getState();
const initialKeymap = useKeymap.getState();
let stop = () => {};
let view: EditorView | undefined;

async function setup(os: "macos" | "windows" | "linux" = "macos") {
  const runCommand = vi.fn(async () => null);
  const viewEvent = vi.fn(async () => {});
  const base = createMemoryPluginsBackend();
  const plugin = { ...(await base.list()).plugins[0]!, id, name: "Go Endpoints", hasCode: true,
    enabled: true, status: "inactive" as const, capabilities: [], version: "0.1.4" };
  usePlatform.setState({ os });
  useKeymap.setState({ preset: defaultPreset(), overrides: {} });
  useContextKeys.setState({}, true);
  setPluginsBackend({ ...base, runCommand, viewEvent, webPageUrl: async () => "about:blank",
    assets: async (_id, name) => [[name, icon]] });
  usePlugins.setState({ plugins: [plugin], ui: items });
  stop = defineBuiltinUiPoints();
  syncUiContributions(items, [plugin]);
  return { runCommand, viewEvent };
}

afterEach(() => {
  setHoverActions(7, []);
  vi.restoreAllMocks();
  hideContextMenu();
  cleanup();
  _setActiveEditor(null);
  view?.destroy();
  view = undefined;
  clearUiContributions();
  stop();
  usePlatform.setState(initialPlatform, true);
  useKeymap.setState(initialKeymap, true);
  usePlugins.setState({ plugins: [], ui: [] });
  setPluginsBackend(null);
});

it("offers endpoint details just below Show Context Actions on the clicked registration line", async ({ onTestFinished }) => {
  await setup();
  onTestFinished(startViewUi(vi.fn()));
  onTestFinished(registerAction({ id: "code.showIntentions", title: "Show Context Actions", run: vi.fn() }));
  const path = "/p/routes.go";
  const command = vi.spyOn(ipc, "lspExecuteCommand").mockResolvedValue({status:"ok",data:null});
  const {sample:doc, hover} = fixture;
  const anchor = doc.indexOf("GET /users/");
  view = new EditorView({state:EditorState.create({doc, selection:{anchor, head:anchor+"GET /users/{id}".length}}), parent:document.body});
  const model = {doc:7, path, language:"go", uiMode:null, readOnly:false, getMeta: () => ({ language:"go" })};
  _setActiveEditor({view, ctx:model});
  setContext("editorLangId", "go");
  setContext("editorHasSelection", true);
  setHoverActions(model.doc, hover.map(([plugin, action]) => ({plugin, action})));
  render(<ContextMenuHost />);
  const pos = vi.spyOn(view, "posAtCoords").mockReturnValue(anchor+2);
  const showMenu = () => act(() => showEditorContextMenu({view,model} as Parameters<typeof showEditorContextMenu>[0], new MouseEvent("contextmenu")));
  showMenu();
  const inspect = screen.getByRole("menuitem", {name:/Show Endpoint Details/});
  const items = screen.getAllByRole("menuitem");
  expect(items[0]).toHaveTextContent("Show Context Actions");
  expect(items[1]).toBe(inspect);
  expect(screen.getByRole("menuitem", {name:/Find Endpoints for Selection/})).toBeVisible();
  expect(screen.getByRole("menuitem", {name:/Go to Related Endpoint/})).toBeVisible();
  fireEvent.click(inspect);
  expect(command).toHaveBeenCalledWith(7, expect.objectContaining({
    command:`openidea.plugin-language:${id}:inspect`, arguments:[JSON.stringify(hover[0][1].argument)],
  }));
  pos.mockReturnValue(doc.indexOf("func show"));
  showMenu();
  expect(screen.queryByRole("menuitem", {name:/Show Endpoint Details/})).toBeNull();
});

it.each(["macos", "windows", "linux"] as const)("dispatches the shortcut on %s and respects existing bindings", async os => {
  const { runCommand } = await setup(os);
  const mac = os === "macos";
  const key = mac ? "e" : "g";
  const press = () => fireEvent.keyDown(document.body, {
    key, code: `Key${key.toUpperCase()}`, ctrlKey: true, metaKey: mac, altKey: !mac,
  });
  const uninstall = installKeyboardDispatcher(window);
  try {
    press();
    expect(runCommand).toHaveBeenCalledWith(id, "show", null, null, []);
    useKeymap.setState({ overrides: { "test.existing": bindingsFor(show) } });
    expect(bindingsFor(show)).toEqual([]);
    press();
    expect(runCommand).toHaveBeenCalledTimes(1);
  } finally {
    uninstall();
  }
});

it("shows a right stripe entry before activation, with no go.mod or editor", async () => {
  const { viewEvent } = await setup();
  const panel = useContributions.getState().toolWindows.get(`plugin.${id}.routes`)!;
  expect(panel).toMatchObject({ title: "Go Endpoints", anchor: "right" });
  expect(panel.icon).toBe(`ext:${id}/view-routes`);
  expect(useMenuSlotItems.getState().slots.pluginTools).toContainEqual(expect.objectContaining({ action: show }));
  expect(bindingsFor(show)).toEqual(["Ctrl+Meta+E"]);
  const selected = JSON.stringify(fixture.selection);
  deliverViewMessage(id, "routes", selected);
  const Panel = panel.component;
  const r = render(<Panel id={panel.id} />);
  const frame = await screen.findByTitle("Go Endpoints") as HTMLIFrameElement;
  expect(frame.getAttribute("sandbox")).toBe("allow-scripts");
  expect(frame.hasAttribute("allow")).toBe(false);
  const post = vi.spyOn(frame.contentWindow!, "postMessage").mockImplementation(() => {});
  fireEvent.load(frame);
  expect(post.mock.calls.some(([event]) => event.text === selected)).toBe(true);
  const text = JSON.stringify({ op: "list", token: 1 });
  window.dispatchEvent(new MessageEvent("message", { data: { tag: FRAME_TAG, text }, source: frame.contentWindow }));
  await waitFor(() => expect(viewEvent).toHaveBeenCalledWith(id, "routes", { kind: "message", text }, null, undefined));
  r.unmount();
  syncUiContributions([], []);
  expect(useContributions.getState().toolWindows.has(panel.id)).toBe(false);
  expect(bindingsFor(show)).toEqual([]);
});

it("offers the toolbar action for a Go workspace or a focused Go editor", async () => {
  const { runCommand } = await setup("windows");
  expect(bindingsFor(show)).toEqual(["Ctrl+Alt+G"]);
  render(<ContributedToolbar slot="mainToolbar" />);
  expect(screen.queryByRole("button", { name: /Go Endpoints/ })).toBeNull();
  act(() => setContext("workspaceContains:go.work", true));
  fireEvent.click(screen.getByRole("button", { name: /Go Endpoints/ }));
  expect(runCommand).toHaveBeenCalledWith(id, "show", null, null, []);
  act(() => {
    setContext("workspaceContains:go.work", false);
    setContext("editorLangId", "go");
  });
  expect(screen.getByRole("button", { name: /Go Endpoints/ })).toBeVisible();
});

it.each([true, false])("right-clicking the Go editor dispatches the real selection: %s", async (selected) => {
  const { runCommand } = await setup();
  const path = "/p/routes.go";
  const doc = `package api\nfunc setup(){ /* 📎 */ http.HandleFunc("GET /users/{id}", show) }`;
  const anchor = doc.indexOf("GET");
  const head = selected ? anchor + "GET /users/{id}".length : anchor;
  view = new EditorView({ state: EditorState.create({ doc, selection: { anchor, head } }), parent: document.body });
  _setActiveEditor({ view, ctx: { doc: 1, path, language: "go", uiMode: null, readOnly: false } });
  setContext("editorHasSelection", selected);
  setContext("editorLangId", "text");
  expect(pluginMenuItems("editor", [path])).toEqual([]);
  setContext("editorLangId", "go");
  render(<ContextMenuHost />);
  const menu = pluginMenuItems("editor", [path]);
  act(() => showContextMenu({ x: 10, y: 10 }, menu, { owner: view!.contentDOM }));
  const browse = screen.getByRole("menuitem", { name: /Go Endpoints/ });
  const related = screen.getByRole("menuitem", { name: /Go to Related Endpoint/ });
  const selection = screen.queryByRole("menuitem", { name: /Find Endpoints for Selection/ });
  const file = screen.queryByRole("menuitem", { name: /Find Endpoints for File/ });
  expect(!!selection).toBe(selected);
  expect(!!file).toBe(!selected);
  expect(browse).toBeVisible();
  expect(related).toBeVisible();
  fireEvent.click(selection ?? file!);
  const start = anchor - doc.indexOf("\n") - 1;
  expect(runCommand).toHaveBeenCalledWith(id, selected ? "selection" : "file", null, expect.objectContaining({
    path, language: "go", selections: [{ start: { line: 1, col: start }, end: { line: 1, col: start + head - anchor } }],
  }), []);
  act(() => showContextMenu({ x: 10, y: 10 }, menu, { owner: view!.contentDOM }));
  fireEvent.click(screen.getByRole("menuitem", { name: /Go to Related Endpoint/ }));
  expect(runCommand).toHaveBeenLastCalledWith(id, "related", null, expect.objectContaining({
    path, language: "go", selections: [{ start: { line: 1, col: start }, end: { line: 1, col: start + head - anchor } }],
  }), []);
});

it.each(["projectView", "editorTab"] as const)("runs a file search directly from one Go file in %s", async menu => {
  const { runCommand } = await setup();
  const path = "/p/routes.go";
  expect(pluginMenuItems(menu, [path, "/p/other.go"])).toEqual([]);
  expect(pluginMenuItems(menu, [path], undefined, [true])).toEqual([]);
  expect(pluginMenuItems(menu, ["/p/readme.md"])).toEqual([]);
  render(<ContextMenuHost />);
  act(() => showContextMenu({ x: 10, y: 10 }, pluginMenuItems(menu, [path])));
  fireEvent.click(screen.getByRole("menuitem", { name: /Find Endpoints for File/ }));
  expect(runCommand).toHaveBeenCalledWith(id, "file", path, null, [path]);
});

it("offers folder search only for one directory in a Go context", async () => {
  const { runCommand } = await setup();
  const path = "/p/users";
  const menu = () => pluginMenuItems("projectView", [path], undefined, [true]);
  expect(menu()).toEqual([]);
  setContext("workspaceContains:go.mod", true);
  expect(pluginMenuItems("projectView", [path, "/p/books"], undefined, [true,true])).toEqual([]);
  expect(pluginMenuItems("projectView", [path], undefined, [false])).toEqual([]);
  render(<ContextMenuHost />);
  act(() => showContextMenu({ x: 10, y: 10 }, menu()));
  fireEvent.click(screen.getByRole("menuitem", { name: /Find Endpoints in Folder/ }));
  expect(runCommand).toHaveBeenCalledWith(id, "folder", path, null, [path]);
});
