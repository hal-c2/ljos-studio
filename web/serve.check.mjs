// What a person does at `mise run web:serve`, in headless Chromium against the
// served URL (`mise run web:serve:check` builds the page): the page loads
// cross-origin isolated, a project opens from browser storage, an edit in the
// shell reaches storage and the preview, the project is there after a reload,
// a folder imports as a project, and what does not compile is said.
//
//   PLAYWRIGHT=… node web/serve.check.mjs <the assembled app's directory> [screenshot.png]

import { mkdirSync, mkdtempSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { start } from "./serve.mjs";

const [app, shot] = process.argv.slice(2);
const { chromium } = await import(process.env.PLAYWRIGHT ?? "playwright");
const { url, stop } = await start({ app });
console.log(`served at ${url}`);

const browser = await chromium.launch({ headless: true });
const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
// The resizes the preview's frame is asked for, counted where they arrive,
// and every size it is given, an open's too.
await context.addInitScript(() => {
  window.resizes = [];
  window.sizes = [];
  addEventListener("message", (e) => {
    const request = e.data?.request;
    if (request?.call === "resize") window.resizes.push(request.size);
    if (request?.call === "resize" || request?.call === "open") window.sizes.push(request.size);
  });
});
const page = await context.newPage();
const failures = [];
const said = [];
page.on("pageerror", (e) => failures.push(`page error: ${e.message}`));
page.on("console", (m) => m.type() === "error" && said.push(m.text()));

const check = (what, ok, detail) => {
  console.log(`${ok ? "✔" : "✘"} ${what}${ok ? "" : `: ${JSON.stringify(detail)}`}`);
  if (!ok) failures.push(what);
};
const labelled = (name) => page.locator(`#app [aria-label="${name}"]`);
// A text field's name is on its form element, not on the box around it.
const field = (name) => page.locator(`#app input[aria-label="${name}"]`);
const shows = (name) => labelled(name).first().waitFor({ timeout: 10000 }).then(() => true, () => false);
const preview = page.frameLocator("#frame");
const state = () => page.locator("#state").innerText();
// The frame's root, drawn: what a person sees of the document.
const card = (color) => preview.locator(`#preview [style*="${color}"]`);
const settled = (n) => page.waitForFunction((want) => document.getElementById("state").textContent === `Up to date (${want})`, n, { timeout: 60000 }).then(() => true, () => false);

await page.goto(url);
// A first compile of Qt's controls is the page's slowest step.
await page.waitForFunction(() => window.mounted, null, { timeout: 60000 });
check("the page is cross-origin isolated", await page.evaluate(() => crossOriginIsolated));
check("the first project is kept in the browser's storage", /^(opfs|indexeddb):hello$/.test(await page.locator("#place").innerText()), await page.locator("#place").innerText());
check("the shell lists the project's documents", await shows("Main.qml"));

check("the preview draws the project", await settled(1), await state());
const widthOf = () => page.frames().find((f) => f !== page.mainFrame()).evaluate(() => {
  // The sample's one rectangle has the size the document gives it.
  const found = [...document.querySelectorAll("#preview *")].find((e) => getComputedStyle(e).backgroundColor === "rgb(70, 130, 180)");
  return found ? Math.round(found.getBoundingClientRect().width) : null;
});
check("the preview shows the document's rectangle", (await widthOf()) === 120, await widthOf());
const over = await page
  .waitForFunction(() => {
    const canvas = document.querySelector('#app [aria-label="Canvas"]')?.getBoundingClientRect();
    const shown = document.getElementById("preview").getBoundingClientRect();
    return canvas && ["left", "top", "width", "height"].every((k) => Math.abs(canvas[k] - shown[k]) < 1);
  }, null, { timeout: 10000 })
  .then(
    () => true,
    () => page.evaluate(() => ({ canvas: document.querySelector('#app [aria-label="Canvas"]')?.getBoundingClientRect().toJSON() ?? null, preview: document.getElementById("preview").getBoundingClientRect().toJSON() })),
  );
check("the preview is laid over the shell's Canvas panel", over === true, over);

// A comment's pin is drawn over the frame at its object's top right, and
// follows the object when it changes (#43).
const pinAt = () =>
  page.evaluate(() => {
    const pin = document.querySelector('#pins [aria-label^="Open pin c1 on Rectangle card"]')?.getBoundingClientRect();
    const frame = document.getElementById("frame").getBoundingClientRect();
    return pin ? { x: Math.round(pin.left - frame.left), y: Math.round(pin.top - frame.top) } : null;
  });
const pinnedAt = (x) =>
  page.waitForFunction((x) => {
    const pin = document.querySelector('#pins [aria-label^="Open pin c1 on Rectangle card"]')?.getBoundingClientRect();
    return pin && Math.round(pin.left - document.getElementById("frame").getBoundingClientRect().left) === x;
  }, x, { timeout: 10000 }).then(() => true, () => false);
await page.evaluate(() => window.studio.call("review", { action: "add", doc: "Main.qml", node: { id: "card" }, text: "Use a token" }));
check("a comment's pin is drawn over the preview at its object's top right", (await pinnedAt(120 - 11)) && (await pinAt())?.y === 0, await pinAt());
check("a comment filed compiles nothing", (await state()) === "Up to date (1)", await state());

// The Files tab lists Main.qml too: the document is the Documents list's row.
await labelled("Documents").locator('[aria-label="Main.qml"]').click();
await shows("Rectangle card");
await labelled("Rectangle card").click();
const width = field("width");
await width.waitFor({ timeout: 10000 });
await width.fill("150");
await width.press("Enter");
await page.waitForFunction(() => window.files.get("Main.qml")?.includes("width: 150"), null, { timeout: 10000 }).catch(() => {});
check("an edit in the inspector reaches storage", await page.evaluate(() => window.files.get("Main.qml")?.includes("width: 150")));
check("the edit reaches the preview", (await settled(2)) && (await widthOf()) === 150, { state: await state(), width: await widthOf() });
check("the pin follows its object", await pinnedAt(150 - 11), await pinAt());
// A pin that only moves is the button it was: one a person focused keeps the
// focus as the frame redraws.
const widthTo = (from, to) =>
  page.evaluate(
    async ([from, to]) => {
      const { text, generation } = window.studio.text("Main.qml");
      await window.studio.replaceText("Main.qml", generation, 0, text.length, text.replace(`width: ${from}`, `width: ${to}`));
    },
    [from, to],
  );
await page.evaluate(() => {
  window.pinned = document.querySelector('#pins [aria-label^="Open pin c1 on Rectangle card"]');
  window.pinned?.focus();
  // What the pin was while its file was stored and compiled, seen as the
  // pins were marked out of date, however short that is.
  window.whileStale = null;
  new MutationObserver(() => {
    const pins = document.getElementById("pins");
    if (!pins.classList.contains("stale") || window.whileStale) return;
    window.whileStale = {
      focused: document.activeElement === window.pinned,
      opacity: getComputedStyle(window.pinned).opacity,
      pressable: getComputedStyle(window.pinned).pointerEvents !== "none",
      disabled: window.pinned.getAttribute("aria-disabled"),
    };
  }).observe(document.getElementById("pins"), { attributes: true, attributeFilter: ["class"] });
});
await widthTo(150, 140);
const focusKept = () => page.evaluate(() => ({ same: document.activeElement === window.pinned, shown: window.pinned?.isConnected ?? false }));
check("a focused pin keeps the focus as its object moves", (await settled(3)) && (await pinnedAt(140 - 11)) && (await focusKept()).same, { at: await pinAt(), focus: await focusKept() });
const whileStale = await page.evaluate(() => window.whileStale);
check(
  "while its file compiles a pin keeps the focus but shows and does nothing",
  whileStale?.focused && whileStale.opacity === "0" && !whileStale.pressable && whileStale.disabled === "true",
  whileStale,
);
await widthTo(140, 150);
await settled(4);
if (shot) await page.screenshot({ path: shot });

// A frame loaded again while the pins are being placed never answers what the
// last one was asked: the pins do not wait for it, and the new frame is given
// the project and placed on.
const framed = await (await page.$("#frame")).contentFrame();
await framed.evaluate(() =>
  addEventListener("message", (e) => e.data?.request?.call === "placed" && e.stopImmediatePropagation(), true),
);
await page.evaluate(() => window.studio.call("review", { action: "add", doc: "Main.qml", node: { id: "card" }, text: "And its radius" }));
await framed.evaluate(() => location.reload());
const replaced = (await settled(5)) && (await pinnedAt(150 - 11));
const pinCount = () => page.evaluate(() => document.querySelectorAll("#pins .pin").length);
const both = await page.waitForFunction(() => document.querySelectorAll("#pins .pin").length === 2, null, { timeout: 10000 }).then(() => true, () => false);
check("a frame loaded again while pins are placed is opened anew and pinned", replaced && both, { state: await state(), at: await pinAt(), pins: await pinCount() });

// What does not compile leaves the last picture, and is said.
await page.evaluate(async () => {
  const { text, generation } = window.studio.text("Main.qml");
  await window.studio.replaceText("Main.qml", generation, 0, text.length, "import QtQuick\nItem { width: }\n");
});
const failed = await page.waitForFunction(() => document.getElementById("state").textContent === "Not updated", null, { timeout: 30000 }).then(() => true, () => false);
const problem = await page.locator("#problem").innerText();
check("what does not compile is said beside the preview", failed && problem.length > 0, { problem });
check("the last picture that worked stays", (await widthOf()) === 150, await widthOf());
// The frame still runs the last compile that worked, and where its objects
// are written is not where the comments' are now: no pin stands on it.
const unpinned = await page.waitForFunction(() => document.querySelectorAll("#pins .pin").length === 0, null, { timeout: 10000 }).then(() => true, () => false);
check("no pin stands on a compile older than the files", unpinned, await pinAt());
await page.evaluate(async () => {
  const { text, generation } = window.studio.text("Main.qml");
  await window.studio.replaceText("Main.qml", generation, 0, text.length, "import QtQuick\n\nItem {\n    Rectangle {\n        width: 77\n        height: 50\n        color: \"steelblue\"\n    }\n}\n");
});
await page.waitForFunction(() => document.getElementById("state").textContent.startsWith("Up to date"), null, { timeout: 30000 }).catch(() => {});
check("a mended document previews again", (await page.locator("#problem").innerText()) === "" && (await widthOf()) === 77, { width: await widthOf(), problem: await page.locator("#problem").innerText() });

await page.reload();
await page.waitForFunction(() => window.mounted, null, { timeout: 60000 });
check("the project is in storage after a reload", await page.evaluate(() => window.files.get("Main.qml")?.includes("width: 77")));
check("the reloaded page previews it", (await settled(1)) && (await widthOf()) === 77, await widthOf());

// A folder from disk becomes a project of its own.
const folder = mkdtempSync(join(tmpdir(), "studio-serve-"));
try {
  const project = join(folder, "imported");
  mkdirSync(join(project, "pages"), { recursive: true });
  writeFileSync(join(project, "Main.qml"), 'import QtQuick\n\nItem {\n    Rectangle {\n        width: 60\n        height: 60\n        color: "steelblue"\n    }\n}\n');
  writeFileSync(join(project, "pages", "Other.qml"), "import QtQuick\n\nItem {}\n");
  writeFileSync(join(project, "picture.png"), "not text");
  await Promise.all([page.waitForURL(/project=imported/, { timeout: 30000 }), page.locator("#import").setInputFiles(project)]);
  await page.waitForFunction(() => window.mounted, null, { timeout: 60000 });
  const names = await page.evaluate(() => [...window.files.keys()].sort());
  check("a folder imports as a project, its text files only", JSON.stringify(names) === JSON.stringify(["Main.qml", "pages/Other.qml"]), names);
  check("the imported project previews", (await settled(1)) && (await widthOf()) === 60, await widthOf());
  await page.locator("#projects").selectOption("hello");
  await page.waitForURL(/project=hello/, { timeout: 30000 });
  await page.waitForFunction(() => window.mounted, null, { timeout: 60000 });
  check("the first project is still there", await page.evaluate(() => window.files.get("Main.qml")?.includes("width: 77")));
} finally {
  rmSync(folder, { recursive: true, force: true });
}

// Another site's page cannot use the compile endpoint.
const refused = await fetch(`${url}compile`, { method: "POST", headers: { origin: "https://elsewhere.example" }, body: "{}" });
check("the server refuses another site's page", refused.status === 403, refused.status);
const escape = await fetch(`${url}compile`, { method: "POST", body: JSON.stringify({ files: { "../../out.qml": "x" }, entry: "../../out.qml" }) });
check("the server refuses a path out of the project", escape.status === 400, escape.status);

check("the page logged no errors", said.length === 0, said);
// A style change that moves nothing asks for no resize, however many there
// are; a real change asks, and ends at the size the frame has.
{
  const inFrame = page.frames().find((f) => f !== page.mainFrame());
  const asked = () => inFrame.evaluate(() => window.resizes);
  // The project switched to above reloaded the page, and its first open
  // began at whatever size the frame had then: once it is drawn the page
  // tells the frame the size it has now (main.js `refresh`, then `place`).
  // That is a real resize, and on a loaded runner it arrived among the
  // thirty frames below (#44: one ask, for the frame's own 854 × 592). So
  // they start once the preview is drawn and the last size it was told is
  // the frame's; a failure says what was asked, at what size, and when.
  const frameSize = () =>
    page.evaluate(() => {
      const box = document.getElementById("frame").getBoundingClientRect();
      return { width: Math.round(box.width), height: Math.round(box.height) };
    });
  const told = () => inFrame.evaluate(() => window.sizes.at(-1) ?? null);
  const calm = await page
    .waitForFunction(
      () => {
        const box = document.getElementById("frame").getBoundingClientRect();
        const last = document.getElementById("frame").contentWindow.sizes?.at(-1);
        return document.getElementById("state").textContent.startsWith("Up to date") && last?.width === Math.round(box.width) && last?.height === Math.round(box.height);
      },
      null,
      { timeout: 10000 },
    )
    .then(() => true, () => false);
  check("the preview is told the frame's size before the style changes", calm, { state: await state(), frame: await frameSize(), told: await told() });
  const before = (await asked()).length;
  const frameBefore = await frameSize();
  await page.evaluate(async () => {
    const app = document.getElementById("app");
    for (let i = 0; i < 30; i++) {
      app.style.setProperty("--tick", String(i));
      await new Promise(requestAnimationFrame);
    }
  });
  check("thirty style changes that move nothing ask for no resize", (await asked()).length === before, {
    asked: (await asked()).slice(before),
    frame: { before: frameBefore, after: await frameSize() },
    state: await state(),
  });
  await page.setViewportSize({ width: 1200, height: 800 });
  // Once the shell has laid out again and the frame has been told, however
  // long a loaded machine takes; what it was asked by then says why if not.
  let want;
  let after;
  const deadline = Date.now() + 10000;
  do {
    await page.waitForTimeout(100);
    want = await page.evaluate(() => {
      const box = document.getElementById("frame").getBoundingClientRect();
      return { width: Math.round(box.width), height: Math.round(box.height) };
    });
    after = (await asked()).slice(before);
  } while (JSON.stringify(after.at(-1)) !== JSON.stringify(want) && Date.now() < deadline);
  check("a new size is asked for, and the last is the frame's", JSON.stringify(after.at(-1)) === JSON.stringify(want), { after, want });
}
// A first preview is laid out at the frame's size even when the shell moved
// the frame while it compiled, with nothing else happening to tell it so.
{
  const fresh = await context.newPage();
  await fresh.goto(url);
  await fresh.waitForFunction(() => document.getElementById("state").textContent === "Compiling…", null, { timeout: 60000 });
  await fresh.setViewportSize({ width: 1000, height: 700 });
  const during = await fresh.locator("#state").innerText();
  await fresh.waitForFunction(() => document.getElementById("state").textContent === "Up to date (1)", null, { timeout: 60000 });
  // Two frames: one for the observers to run, one for what they ask to arrive.
  await fresh.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));
  const inFrame = fresh.frames().find((f) => f !== fresh.mainFrame());
  const given = await inFrame.evaluate(() => window.sizes);
  const box = await fresh.evaluate(() => {
    const frame = document.getElementById("frame").getBoundingClientRect();
    return { width: Math.round(frame.width), height: Math.round(frame.height) };
  });
  check("a first preview is laid out at the size its frame came to while it compiled", JSON.stringify(given.at(-1)) === JSON.stringify(box), { given, box, stateWhenResized: during });
  await fresh.close();
}
await browser.close();
await stop();

// A checkout reached through a link: each project is still its own root, and
// what the compiler says still names files by the project's own paths.
const linkDir = mkdtempSync(join(tmpdir(), "studio-serve-link-"));
try {
  const link = join(linkDir, "app");
  symlinkSync(realpathSync(app), link);
  const linked = await start({ app: link });
  const compile = async (files) => {
    const answer = await fetch(`${linked.url}compile`, { method: "POST", body: JSON.stringify({ files, entry: "Main.qml" }) });
    return answer.json();
  };
  const main = "import QtQuick\nimport Parts\n\nPanel {}\n";
  const first = await compile({
    "Main.qml": main,
    // Found from a directory of its own only when the project is qmlc's root.
    "pages/Other.qml": main,
    "Parts/qmldir": "module Parts\nPanel 1.0 Panel.qml\n",
    "Parts/Panel.qml": "import QtQuick\n\nItem {}\n",
  });
  check("through a link, a project is its own root", first.url !== undefined, first);
  const second = await compile({ "Main.qml": main });
  check("through a link, the next project does not see that module", second.error?.includes("Parts") === true, second);
  check("through a link, an error names the project's own path", second.error?.includes(realpathSync(app)) === false, second);
  await linked.stop();
} finally {
  rmSync(linkDir, { recursive: true, force: true });
}
if (failures.length > 0) {
  console.log(`\n${failures.length} failed: ${failures.join("; ")}`);
  process.exitCode = 1;
}
