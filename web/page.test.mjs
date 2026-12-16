// A page whose mount throws, against fakes that copy the two rules of
// ljos-web's that make it matter: `dispose` takes a root out of what can be
// reloaded, and `mount` rethrows what a component throws while being made. No
// QML reaches that throw through a compile, so a scenario cannot. Run by
// `mise run web:serve:test`.

import assert from "node:assert/strict";
import { test } from "node:test";

import { TAG, VERSION } from "./preview.js";
import { servePreview } from "./page.js";

function page({ throwing, inspecting = true, compiled = { component: {}, base: "/p/" }, picked = null, placed }) {
  const mounted = new Set();
  const counts = { mounted: 0, remade: 0, told: 0 };
  const listeners = [];
  const parent = { postMessage: (m) => answers.get(m.id)?.(m.answer) };
  const answers = new Map();
  let id = 0;
  servePreview({
    element: { replaceChildren() {}, style: {} },
    mount(Component) {
      if (throwing()) throw new Error("made threw");
      counts.mounted += 1;
      const root = { object: Component, dispose: () => mounted.delete(root) };
      mounted.add(root);
      return root;
    },
    reload(root) {
      if (!mounted.has(root)) throw new Error("only a root mounted with { reloadable: true } can be reloaded");
      counts.remade += 1;
    },
    inspect: inspecting
      ? () => ({ outline: () => ({ text: "the root" }), pick: () => (picked ? { source: picked } : null), ...(placed ? { placed } : {}) })
      : undefined,
    tell: () => (counts.told += 1),
    compile: async () => compiled,
    window: { console, addEventListener: (_, f) => listeners.push(f), location: { href: "http://page/" } },
    parent,
  });
  const ask = (request) =>
    new Promise((resolve) => {
      id += 1;
      answers.set(id, resolve);
      for (const f of listeners) f({ source: parent, data: { [TAG]: VERSION, id, request } });
    });
  return { ask, counts };
}

const opened = { call: "open", files: {}, entry: "Main.qml", aliases: [], size: { width: 10, height: 10 } };

test("a save after a mount that threw mounts again", async () => {
  let throwing = false;
  const { ask, counts } = page({ throwing: () => throwing });
  await ask(opened);
  throwing = true;
  // With the aliases as they were, so only the cleared root says to mount.
  assert.equal((await ask(opened)).answer, "not_started");
  throwing = false;
  const saved = await ask({ call: "reload", changed: { "Main.qml": "fixed" } });
  assert.equal(saved.outcome, "applied");
  assert.equal(counts.mounted, 2);
  assert.equal(counts.remade, 0);
});

test("a data save after a mount that threw is not told to nothing", async () => {
  let throwing = false;
  const { ask, counts } = page({ throwing: () => throwing });
  await ask(opened);
  throwing = true;
  await ask({ call: "alias", module: "App", dir: "mocks/App", changed: {} });
  throwing = false;
  const saved = await ask({ call: "reload", changed: { "a.json": "{}" } });
  assert.equal(saved.outcome, "applied");
  assert.equal(counts.told, 0);
});

test("the inspector does not answer for a root that is gone", async () => {
  let throwing = false;
  const { ask } = page({ throwing: () => throwing });
  await ask(opened);
  assert.equal((await ask({ call: "outline" })).answer, "outline");
  throwing = true;
  await ask(opened);
  const answer = await ask({ call: "outline" });
  assert.equal(answer.answer, "refused");
  assert.equal(answer.code, "not_running");
});

const inspecting = [
  { call: "screenshot", max_side: 10 },
  { call: "outline" },
  { call: "read", id: "a", names: ["x"] },
  { call: "write", id: "a", name: "x", value: 1 },
  { call: "click", id: "a" },
  { call: "pick", x: 1, y: 1 },
];

test("an app that failed on a switch is not_running to all that ask of it, until a save mends it", async () => {
  let throwing = false;
  const { ask } = page({ throwing: () => throwing });
  await ask(opened);
  throwing = true;
  await ask({ call: "alias", module: "App", dir: "mocks/App", changed: {} });
  for (const request of inspecting) {
    const answer = await ask(request);
    assert.deepEqual([request.call, answer.answer, answer.code], [request.call, "refused", "not_running"]);
    assert.match(answer.message, /failed to start/);
    assert.equal(answer.ljos_web_request, undefined);
  }
  throwing = false;
  assert.equal((await ask({ call: "reload", changed: {} })).outcome, "applied");
  assert.equal((await ask({ call: "outline" })).answer, "outline");
});

test("a running page built without the inspector still waits on ljos-web", async () => {
  const { ask } = page({ throwing: () => false, inspecting: false });
  await ask(opened);
  for (const request of inspecting) {
    const answer = await ask(request);
    assert.deepEqual([request.call, answer.answer], [request.call, "not_supported"]);
    assert.equal(typeof answer.ljos_web_request, "number");
  }
});

// The dev server compiles Studio's stand-in (`.Card.preview.qml`) under a
// name qmlc takes; what is picked in it is in the project's file, not in one
// the project has never had.
test("what is picked in a file compiled under another name is named as the project names it", async () => {
  const { ask } = page({
    throwing: () => false,
    compiled: { component: {}, base: "/p/", renamed: { "Blocks/_Card_preview.qml": "Blocks/.Card.preview.qml" } },
    picked: { file: "projects/3/Blocks/_Card_preview.qml", line: 8, column: 5 },
  });
  await ask(opened);
  const answer = await ask({ call: "pick", x: 1, y: 1 });
  assert.deepEqual(answer.declared, { file: "Blocks/.Card.preview.qml", line: 8, column: 5 });
});

// An aliased module's files are compiled at the module's path; a stand-in
// there is also renamed. Its project file is the one in the alias's directory.
test("what is picked in a renamed file of an aliased module is named by the alias's directory", async () => {
  const { ask } = page({
    throwing: () => false,
    compiled: { component: {}, base: "/p/", renamed: { "App/Data/_Card_preview.qml": "App/Data/.Card.preview.qml" } },
    picked: { file: "projects/3/App/Data/_Card_preview.qml", line: 8, column: 5 },
  });
  await ask({ ...opened, aliases: [{ module: "App.Data", dir: "mocks/data" }] });
  const answer = await ask({ call: "pick", x: 1, y: 1 });
  assert.deepEqual(answer.declared, { file: "mocks/data/.Card.preview.qml", line: 8, column: 5 });
});

// Where the preview draws each object, so the page can pin comments on it;
// its file is named as the project names it, as a pick's is.
test("each object asked for is told with its boxes and where it is written", async () => {
  const asked = [];
  const { ask } = page({
    throwing: () => false,
    compiled: { component: {}, base: "/p/", renamed: { "Blocks/_Card_preview.qml": "Blocks/.Card.preview.qml" } },
    placed: (ids, types) => {
      asked.push([ids, types]);
      return [
        {
          local: { x: 0, y: 0, width: 30, height: 20 },
          window: { x: 10, y: 20, width: 30, height: 20 },
          declared: { file: "projects/3/Blocks/_Card_preview.qml", line: 4, column: 5 },
          types: ["Rectangle", "Item"],
        },
        { local: { x: 0, y: 0, width: 1, height: 1 }, window: { x: 0, y: 0, width: 1, height: 1 }, declared: null, types: ["Text"] },
      ];
    },
  });
  await ask(opened);
  const answer = await ask({ call: "placed", ids: ["card"], types: ["Text"] });
  assert.deepEqual(asked, [[["card"], ["Text"]]]);
  assert.equal(answer.answer, "placed");
  assert.deepEqual(answer.objects[0].window, { x: 10, y: 20, width: 30, height: 20 });
  assert.deepEqual(answer.objects[0].declared, { file: "Blocks/.Card.preview.qml", line: 4, column: 5 });
  assert.deepEqual(answer.objects[0].types, ["Rectangle", "Item"]);
  assert.equal(answer.objects[1].declared, null);
});

test("a page whose inspector cannot say where its objects are waits on ljos-web", async () => {
  const { ask } = page({ throwing: () => false });
  await ask(opened);
  const answer = await ask({ call: "placed", ids: ["card"], types: [] });
  assert.equal(answer.answer, "not_supported");
  assert.equal(answer.ljos_web_request, 26);
});
