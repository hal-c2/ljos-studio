// Studio for a person, on a page `mise run web:serve` serves: projects kept
// in the browser's storage, the shell over the session in wasm, and a preview
// of the project beside it, compiled by the server that served the page.
//
// DECISION: the preview here is the page's, not the session's `preview_*`
// tools. Those wait on a host answering synchronously from a worker, and the
// shell's `Workspace` reads the session synchronously on the page's thread;
// the two come together when ljos-web has a compiler in the page and a face
// over the worker (DESIGN.md S5, requests). The frame still speaks the preview
// protocol (`page.js`), so that is a change of who asks.
import "ljos-web/runtime.css";
import { mount } from "ljos-web/object";
import { openBackend } from "./store.js";
import { openStudio } from "./studio.js";
import { serve } from "./Workspace.js";
import { DRAWN, TAG, VERSION } from "./preview.js";
import { entriesOf, keptEntry } from "./entries.js";
import { pinnedTo } from "./pins.js";
import Window from "./qml/Window.qml";
import sample from "./sample.txt?raw";

const READY = "ljos-serve-ready";
const element = (id) => document.getElementById(id);

// --- Projects: their names in localStorage, as IndexedDB's cannot be listed
// the way OPFS's can, their files in the backend of that name. ------------
const KNOWN = "ljos-studio:projects";
const known = () => JSON.parse(localStorage.getItem(KNOWN) ?? "[]");
const remember = (name) => localStorage.setItem(KNOWN, JSON.stringify([...new Set([...known(), name])]));
const fresh = (wanted) => {
  let name = wanted;
  for (let i = 2; known().includes(name); i++) name = `${wanted}-${i}`;
  return name;
};
const go = (name) => {
  remember(name);
  location.search = `?project=${encodeURIComponent(name)}`;
};

const started = async (name) => {
  const backend = await openBackend(name);
  if (Object.keys(await backend.load()).length === 0) await backend.write("Main.qml", sample);
  remember(name);
  return backend;
};

const name = new URLSearchParams(location.search).get("project") ?? known()[0] ?? "hello";
const backend = await started(name);

for (const each of known()) element("projects").add(new Option(each, each, false, each === name));
element("projects").onchange = (e) => go(e.target.value);
element("place").textContent = backend.place;
element("new").onclick = async () => {
  const wanted = prompt("The new project's name", "project");
  if (!wanted) return;
  const made = fresh(wanted);
  await started(made);
  go(made);
};

// What a project is made of in storage: text. A folder's pictures and the
// like are left out, as the session has no way to hold them.
const TEXT = /(\.(qml|ljos|js|mjs|json|conf|txt|ts)|\/qmldir)$/;
const SKIPPED = /(^|\/)(\.git|node_modules|target|build-[^/]*)\//;
element("import").onchange = async (e) => {
  const chosen = [...e.target.files]
    .map((file) => ({ file, path: file.webkitRelativePath.split("/").slice(1).join("/") }))
    .filter(({ path }) => TEXT.test(`/${path}`) && !SKIPPED.test(path));
  if (chosen.length === 0) {
    element("problem").textContent = "That folder has no QML or other text files to import.";
    return;
  }
  const made = fresh(e.target.files[0].webkitRelativePath.split("/")[0]);
  const into = await openBackend(made);
  for (const { file, path } of chosen) await into.write(path, await file.text());
  go(made);
};

// --- The session and the shell --------------------------------------------
// The files as storage has them, for the preview: written through, so the
// preview is told only of what storage already keeps.
const files = new Map(Object.entries(await backend.load()));
// What the studio keeps for itself (`.studio/review.json`, say) is not in
// the preview: a comment filed is no reason to compile. Only that folder, as
// a stand-in such as `.Card.preview.qml` is an entry like any other.
const shown = (path) => !path.startsWith(".studio/");
// Whether the frame runs the files as they are now. A comment says where its
// object is written now, the frame where it was written when it compiled
// last: matched against an older compile, a pin would stand on whatever
// object is written there now, and a press select another. So no pins until
// the frame runs what the comments are read against.
let current = false;
// The shown files' changes begun, and those still on their way to storage. A
// compile that answers while one is on its way, or after one began, ran older
// files than the comments are read against, so it is not current: the write's
// own compile will say.
let changes = 0;
let storing = 0;
// A shown file is being written or compiled: the pins wait for what it gives.
const settling = () => !current && (busy || storing > 0);
// From when the files go on past the frame's compile until one runs them, the
// pins are out of date: they keep their buttons, so a focused one keeps the
// focus, but show nothing and do nothing (index.html `#pins.stale`).
function outOfDate() {
  current = false;
  const held = document.getElementById("pins");
  held.classList.add("stale");
  for (const button of held.children) button.setAttribute("aria-disabled", "true");
}
async function change(path, store) {
  if (!shown(path)) return store();
  outOfDate();
  changes += 1;
  storing += 1;
  try {
    await store();
  } finally {
    storing -= 1;
  }
  refresh();
}
const kept = {
  place: backend.place,
  load: backend.load,
  write: (path, text) =>
    change(path, async () => {
      await backend.write(path, text);
      files.set(path, text);
    }),
  remove: (path) =>
    change(path, async () => {
      await backend.remove(path);
      files.delete(path);
    }),
};

const studio = await openStudio({ backend: kept, caps: "inspect,mutate,run" });
serve(studio);
const { object } = mount(Window, element("app"));

// --- The preview: the frame given the whole project after each write. A
// write during a compile is shown by the next one, so the frame always ends
// on the last. ------------------------------------------------------------
const frame = element("frame");
let next = 0;
const waiting = new Map();
let frameReady;
const ready = new Promise((resolve) => (frameReady = resolve));
// The document the frame runs: one says it is ready on load and when asked,
// so a second word from it is no news, and a word from another is.
let framed = null;
function heard(which) {
  if (framed !== null && which !== framed) {
    // Loaded again (reloaded, say): what the last document was asked it never
    // answers, and this one holds no project. Whoever asked moves on, so the
    // pins do not wait behind a placing nobody does, and it is opened anew.
    for (const answer of waiting.values()) answer({ answer: "gone", message: "The preview was loaded again" });
    waiting.clear();
    refresh();
  }
  framed = which;
  frameReady();
}
addEventListener("message", ({ source, data }) => {
  if (source !== frame.contentWindow) return;
  if (data?.[READY]) return heard(data[READY]);
  // What the frame draws moved: the pins move with it, from the comments
  // already read, as it may say so every display frame.
  if (data?.[DRAWN] === VERSION) return pin(false);
  if (data?.[TAG] !== VERSION) return;
  waiting.get(data.id)?.(data.answer);
  waiting.delete(data.id);
});
// The frame may have loaded while the session started, its word unheard, or
// may load after this, its ear not yet open: each says so to the other.
frame.contentWindow.postMessage({ [READY]: true }, "*");
const ask = (request) =>
  new Promise((resolve) => {
    const id = ++next;
    waiting.set(id, resolve);
    frame.contentWindow.postMessage({ [TAG]: VERSION, id, request }, "*");
  });

// Only what the preview is shown can be its entry, so a write it is not
// shown never leaves the entry it runs out of date.
const entries = () => entriesOf([...files.keys()].filter(shown));
const fillEntries = () => {
  const select = element("entry");
  const all = entries();
  const was = keptEntry(all, select.value);
  select.replaceChildren(...all.map((path) => new Option(path, path, false, path === was)));
};

let busy = false;
let again = false;
let generation = 0;
async function refresh() {
  outOfDate();
  if (busy) {
    again = true;
    return;
  }
  busy = true;
  await ready;
  do {
    again = false;
    fillEntries();
    const entry = element("entry").value;
    if (!entry) {
      element("state").textContent = "";
      element("problem").textContent = "";
      break;
    }
    element("state").textContent = "Compiling…";
    const box = frame.getBoundingClientRect();
    const size = { width: Math.round(box.width), height: Math.round(box.height) };
    // An open lays the document out at this size, so it need not be asked again.
    told = wanted = JSON.stringify(size);
    const seen = changes;
    const answer = await ask({
      call: "open",
      files: Object.fromEntries([...files].filter(([path]) => shown(path))),
      entry,
      aliases: [],
      size,
    });
    // A failure leaves the last picture that worked on show, as a native
    // preview does when a reload fails.
    const failed = answer.answer !== "done";
    element("problem").textContent = failed ? (answer.message ?? JSON.stringify(answer)) : "";
    element("state").textContent = failed ? "Not updated" : `Up to date (${++generation})`;
    // A write while it compiled is not in it, nor one still on its way to
    // storage: the next round, or the write's own refresh, says.
    current = !failed && !again && seen === changes && storing === 0;
  } while (again);
  busy = false;
  pin();
  // The frame may have moved while it opened, when nothing was told a size:
  // the first open had no picture yet, and an open's size is the one it began with.
  place();
}
element("entry").onchange = refresh;
refresh();

// --- Where the preview is. DECISION: the frame is an element beside the
// shell's root, laid over the Canvas panel's box while the shell shows one
// (the column beside the shell otherwise). `PreviewPicture` has no face on
// the web: a native picture is a PNG the preview draws, and a page has none
// to give (ljos-web request 2) and needs none, as its frame draws itself.
// It follows the panel as the shell lays it out: observers, nothing polled.
const aside = element("preview");
// The shell's styles change far more often than the frame's size does, and a
// resize lays the document out again: only a new size is asked for, one at a
// time, and sizes that pass while one is asked for give way to the latest.
let wanted = null;
let told = null;
let telling = false;
const tellSize = async (size) => {
  wanted = JSON.stringify(size);
  if (telling) return;
  telling = true;
  while (wanted !== told) {
    told = wanted;
    await ask({ call: "resize", size: JSON.parse(told) });
  }
  telling = false;
};
let placing = false;
const place = () => {
  if (placing) return;
  placing = true;
  requestAnimationFrame(() => {
    placing = false;
    const canvas = element("app").querySelector('[aria-label="Canvas"]');
    const box = canvas?.getBoundingClientRect();
    const over = box !== undefined && box.width > 0 && box.height > 0;
    aside.classList.toggle("over", over);
    Object.assign(aside.style, over ? { left: `${box.left}px`, top: `${box.top}px`, width: `${box.width}px`, height: `${box.height}px` } : { left: "", top: "", width: "", height: "" });
    // The document is laid out at the size it now has.
    const frameBox = frame.getBoundingClientRect();
    if (generation > 0) tellSize({ width: Math.round(frameBox.width), height: Math.round(frameBox.height) });
    if (canvas !== watched) {
      if (watched) sized.unobserve(watched);
      if (canvas) sized.observe(canvas);
      watched = canvas;
    }
  });
};
let watched = null;
const sized = new ResizeObserver(place);
new MutationObserver(place).observe(element("app"), { childList: true, subtree: true, attributes: true, attributeFilter: ["style"] });
addEventListener("resize", place);
place();

// --- The comments' pins (#43). The shell draws them on its Canvas panel,
// which the frame lies over here, so the page draws them over the frame: each
// at its object's top right as the preview draws it, open ones in the accent,
// resolved ones with a check; a press selects the object. Read again when the
// comments change (the session's writes) and when the frame says what it
// draws may have moved, never otherwise. --------------------------------------
const pins = element("pins");
let pinning = false;
// What a call made while pins were being drawn asks for next: null, nothing;
// false, placing them again; true, reading the comments again first.
let pinAgain = null;
async function pin(relist = true) {
  if (pinning) {
    pinAgain = pinAgain || relist;
    return;
  }
  pinning = true;
  try {
    for (let list = relist; list !== null; list = pinAgain, pinAgain = null) await drawPins(list);
  } finally {
    pinning = false;
  }
}
// Where each comment's object is drawn, by comment id: the frame says where
// its objects are and where each is written, which is matched to where the
// comment's object is written now, as the session matches it natively.
async function placedOf(doc, comments) {
  const ids = [...new Set(comments.flatMap((c) => (c.anchor.id ? [c.anchor.id] : [])))];
  const types = [...new Set(comments.flatMap((c) => (c.anchor.id ? [] : [c.anchor.type.split(".").pop()])))];
  const answer = await ask({ call: "placed", ids, types });
  if (answer.answer !== "placed") return new Map();
  const found = new Map();
  for (const c of comments) {
    const one = pinnedTo(answer.objects, doc, c.source);
    if (one) found.set(c.id, one.window);
  }
  return found;
}
// The comments last read, and of which document.
let listed = [];
let listedOf = null;
// The pins on show, by comment id. A pin that only moves is the same button,
// so one a person has focused keeps the focus as the frame redraws.
const shownPins = new Map();
async function drawPins(relist) {
  // While a shown file is written or compiled, the pins stand as the last
  // current compile placed them, the same buttons, so one a person focused
  // keeps the focus through the edit; the compile's end draws them again.
  // Only a compile that failed, the files gone on without it, takes them away.
  if (settling()) return;
  const doc = element("entry").value;
  if (relist || doc !== listedOf) {
    listedOf = doc;
    listed = doc && generation > 0 ? (await studio.call("review", { action: "list", doc })).ok?.comments ?? [] : [];
    if (settling()) return;
  }
  const comments = current ? listed.filter((c) => !c.orphaned && c.source) : [];
  const boxes = comments.length > 0 ? await placedOf(doc, comments) : new Map();
  // The frame may have begun to compile other files while it was asked.
  if (settling()) return;
  if (!current) boxes.clear();
  Object.assign(pins.style, { left: `${frame.offsetLeft}px`, top: `${frame.offsetTop}px`, width: `${frame.offsetWidth}px`, height: `${frame.offsetHeight}px` });
  const drawn = new Set();
  let before = null;
  for (const [index, c] of comments.entries()) {
    const box = boxes.get(c.id);
    if (!box) continue;
    // The pins of one object stand side by side.
    const beside = comments.slice(0, index).filter((o) => o.node === c.node && boxes.has(o.id)).length;
    let button = shownPins.get(c.id);
    if (!button) {
      button = document.createElement("button");
      button.type = "button";
      // Only a new pin is put in place: moving a focused one would blur it.
      if (before) before.after(button);
      else pins.prepend(button);
      shownPins.set(c.id, button);
    }
    before = button;
    drawn.add(c.id);
    button.className = c.resolved ? "pin resolved" : "pin";
    const number = c.id.replace(/^c/, "");
    button.textContent = c.resolved ? "✓" : number;
    const [first, ...replies] = c.thread;
    const reply = replies.at(-1);
    const says = reply ? `${first.text} (${reply.author ?? "someone"}: ${reply.text})` : first?.text ?? "";
    const label = c.anchor.id ? `${c.anchor.type} ${c.anchor.id}` : c.anchor.type;
    button.setAttribute("aria-label", `${c.resolved ? "Resolved" : "Open"} pin ${c.id} on ${label}: ${says}`);
    button.title = says;
    const size = 22;
    button.style.left = `${Math.max(0, Math.min(frame.offsetWidth - size, box.x + box.width - size / 2 - beside * (size + 2)))}px`;
    button.style.top = `${Math.max(0, Math.min(frame.offsetHeight - size, box.y - size / 2))}px`;
    button.removeAttribute("aria-disabled");
    // A pin pressed after the files went on may stand on another object now.
    button.onclick = () => current && studio.call("node_select", { doc, nodes: [{ node: c.node }] }, "person");
  }
  for (const [id, button] of shownPins) {
    if (drawn.has(id)) continue;
    button.remove();
    shownPins.delete(id);
  }
  // Every pin left stands where the frame's current compile placed it.
  pins.classList.remove("stale");
}
studio.watch(() => pin(true));

// `files`: what storage was given, for a check to read.
Object.assign(window, { studio, files, shell: object, mounted: true });
