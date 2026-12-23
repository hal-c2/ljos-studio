// Studio's site builder (DESIGN.md S6, the site contract): a site bundle
// (`ljos-site.json` and the files it lists) compiled and bundled by
// ljos-web's `qmlc` and Vite plugin into static files. Studio writes this
// file, `index.html`, `main.js` and `vite.config.js` into a work directory
// of its own and runs it there, so a person who installed Studio needs no
// checkout of it; `mise run export:web:build` runs the same files.
//
//   node build.mjs BUNDLE OUT [--quit-with-stdin]
//
// With `--quit-with-stdin` it ends, with all it started, once its input
// closes. Studio holds that input, so a builder never outlives a Studio that
// was killed and could stop nothing itself.
//
// A project whose `ljos-page.json` names routes is a site of several
// pages: each route's document is prerendered at its own directory
// (`about/index.html`) with a head of its own, and a link to that document
// goes there. A manifest without `routes` is one page, its entry at `/`.
//
// The work directory's `node_modules` holds ljos-web's packages (Studio
// links them from the ljos-web it found); `QMLC` is the compiler. It
// downloads nothing.
//
// What it does is printed one line at a time for Studio to show: `step
// <what>` as each part starts, `done <bytes>` at the end, and `fail <what
// went wrong, in plain words>` before it stops. Anything else is detail.

import { createHash } from "node:crypto";
import { copyFileSync, cpSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, renameSync, rmdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { dirname, join, posix, resolve } from "node:path";
import { stripVTControlCharacters } from "node:util";
import { Worker } from "node:worker_threads";

const here = import.meta.dirname;
const [bundleArg, outArg, quits] = process.argv.slice(2);
const step = (what) => console.log(`step ${what}`);
const fail = (what, detail) => {
  if (detail) console.error(detail);
  console.log(`fail ${what.replaceAll("\n", " ")}`);
  process.exit(1);
};
if (!bundleArg || !outArg) fail("build.mjs needs the export's directory and where the site goes");
const bundle = resolve(bundleArg);
const out = resolve(outArg);

// What the build is at, seen from both threads: working, putting the site in
// place, or being ended.
const WORKING = 0;
const PLACING = 1;
const ENDING = 2;
const stage = new Int32Array(new SharedArrayBuffer(4));
if (quits === "--quit-with-stdin") {
  // On a thread of its own: a step can keep this one busy for minutes. A
  // build putting its site in place is let finish, which takes a moment, but
  // not for ever: a disk that hangs would keep the project's places held.
  const watch = `
    const { Socket } = require("node:net");
    const stage = require("node:worker_threads").workerData;
    const end = () => {
      try {
        // Its group, which Studio gave it, with the programs it started.
        process.kill(-process.pid, "SIGKILL");
      } catch {
        process.kill(process.pid, "SIGKILL");
      }
    };
    const closed = () => {
      if (Atomics.compareExchange(stage, 0, ${WORKING}, ${ENDING}) === ${PLACING}) setTimeout(end, 5000);
      else end();
    };
    new Socket({ fd: 0, writable: false }).on("error", () => {}).on("close", closed).resume();
  `;
  // Not a reason to stay: a build that is done ends as it did without it.
  new Worker(watch, { eval: true, workerData: stage }).unref();
}
// A site this builder wrote lists what it wrote; anything else there, and
// what was changed since, is somebody's.
const STAMP = ".ljos-site-build";

// What is below `dir` but its stamp: a file by its contents, a directory by
// being one. A link is neither, and is never followed.
function contents(dir, below = "", found = new Map()) {
  for (const e of readdirSync(join(dir, below), { withFileTypes: true })) {
    const path = below + e.name;
    if (path === STAMP && e.isFile()) continue;
    if (e.isDirectory()) {
      found.set(`${path}/`, "directory");
      contents(dir, `${path}/`, found);
    } else if (e.isFile()) {
      found.set(path, createHash("sha256").update(readFileSync(join(dir, path))).digest("hex"));
    } else {
      found.set(path, "other");
    }
  }
  return found;
}

// Why the site at `dir` may not be replaced, if it may not.
function notOurs(dir) {
  const there = lstatSync(dir, { throwIfNoEntry: false });
  if (!there) return null;
  const other = "holds something other than a site Studio built";
  if (!there.isDirectory()) return other;
  const found = contents(dir);
  if (!lstatSync(join(dir, STAMP), { throwIfNoEntry: false })?.isFile()) return found.size ? other : null;
  let stamp;
  try {
    stamp = readFileSync(join(dir, STAMP), "utf8");
  } catch (e) {
    // Gone unreadable, or replaced, since it was looked at: what it would
    // vouch for cannot be told, so it is refused like any other.
    return `has a ${STAMP} that could not be read (${e.code ?? e.message})`;
  }
  let wrote;
  try {
    wrote = new Map(Object.entries(JSON.parse(stamp).files));
  } catch {
    // DECISION: a stamp that is not this JSON is refused, not taken over:
    // one that lists no files vouches for none of what the directory holds.
    // An earlier Studio's builder stamped a site with ljos-web's commit
    // alone and replaced it whole; what a person changed there since cannot
    // be told from that, so it is said plainly.
    if (/^[0-9a-f]{40}\n?$/.test(stamp)) {
      return [
        `was built by an earlier Studio, whose ${STAMP} does not list the files it wrote, so what was changed there since cannot be told`,
        "delete it or move it out, or choose another place",
      ];
    }
    return `does not say which files the builder wrote (${STAMP})`;
  }
  const theirs = [...found].filter(([path, what]) => wrote.get(path) !== what).map(([path]) => path);
  if (!theirs.length) return null;
  const more = theirs.length > 3 ? ` and ${theirs.length - 3} more` : "";
  return `holds what the builder did not write, or not as it is now (${theirs.slice(0, 3).join(", ")}${more})`;
}

step("Reading the export");
const keeps = (why) => {
  const [what, todo] = Array.isArray(why) ? why : [why, "move that out or choose another place"];
  fail(`${out} ${what}: ${todo}`);
};
// Asked before the build, which takes a while, and again before the swap.
const kept = notOurs(out);
if (kept) keeps(kept);
let manifest;
try {
  manifest = JSON.parse(readFileSync(join(bundle, "ljos-site.json"), "utf8"));
} catch (e) {
  fail(`${bundle} is not a web export (${e.code === "ENOENT" ? "it has no ljos-site.json" : e.message}): export it for the web first`);
}
const { format, version, target, entry, files, imports, modules, page = {}, routes: given } = manifest;
if (format !== "ljos-site" || version !== 1 || target !== "web") {
  fail(`a ${format} ${version} for ${target} is not a site bundle this builds (ljos-site 1, web)`);
}
const listed = new Set(files.map((f) => f.path));
if (!listed.has(entry)) fail(`its entry ${entry} is not one of its files`);
for (const m of modules) if (!listed.has(m.qmldir)) fail(`${m.module}'s ${m.qmldir} is not one of its files`);
for (const at of [page.icon, page.image]) if (at && !listed.has(at)) fail(`the page's picture ${at} is not one of its files`);
// Where the site is served, when the project says: a shared link's picture
// is fetched by a crawler that has only its address, so it is absolute.
const served = page.url ? (page.url.endsWith("/") ? page.url : `${page.url}/`) : null;
// A site of one page has no routes in its export: its page is the entry at
// `/`, whose address is where the site is served, as an export's own `/`.
const routes = given?.length
  ? given
  : [{ route: "/", entry, title: page.title, description: page.description, image: page.image, canonical: served ?? undefined }];
const ROUTE = /^\/([a-z0-9][a-z0-9_-]*(\/[a-z0-9][a-z0-9_-]*)*)?$/;
if (routes[0].route !== "/" || routes[0].entry !== entry) fail(`its first route is ${routes[0].entry} at ${routes[0].route}, not its entry at /: export again`);
for (const r of routes) {
  if (!ROUTE.test(r.route)) fail(`${r.route} is not a route this builds (/ and lowercase names): export again`);
  if (!listed.has(r.entry)) fail(`the route ${r.route}'s ${r.entry} is not one of its files`);
  if (r.image && !listed.has(r.image)) fail(`the route ${r.route}'s picture ${r.image} is not one of its files`);
}
if (new Set(routes.map((r) => r.route)).size !== routes.length) fail("it names a route twice: export again");
// The directory a route's page is written to, and the way back from it to
// the site's own directory, where its files are.
const dirOf = (route) => (route === "/" ? "" : route.slice(1));
const upFrom = (route) => (route === "/" ? "./" : "../".repeat(route.split("/").length - 1));

// What this ljos-web exports: `./QtQuick/Layouts` is the module
// QtQuick.Layouts. The controls are QML it compiles, from its own copy of
// Ljós's or from Qt's, so they are not exported. Ljos.Design it has not: the
// QML of that is put in `standins` by whoever runs this.
const runtime = join(here, "node_modules", "ljos-web");
const exported = new Set(
  Object.keys(JSON.parse(readFileSync(join(runtime, "package.json"), "utf8")).exports)
    .filter((k) => k.startsWith("./"))
    .map((k) => k.slice(2).replaceAll("/", ".")),
);
const own = existsSync(join(runtime, "controls"));
for (const module of imports) {
  if (module === "Ljos.Design") {
    if (!existsSync(join(here, "standins", "Ljos", "Design", "qmldir"))) fail(`it imports ${module}, which the builder was given no QML of`);
  } else if (module === "QtQuick.Controls" || module.startsWith("QtQuick.Controls.")) {
    if (!own && !process.env.QT_INSTALL_QML) fail(`it imports ${module}, which this ljos-web has no QML of; use a newer ljos-web`);
  } else if (!exported.has(module)) {
    fail(`it imports ${module}, which this ljos-web does not have`);
  }
}

step(`Copying the ${files.length} files the export lists`);
const site = join(here, "site");
rmSync(site, { recursive: true, force: true });
for (const { path, bytes } of files) {
  // A manifest's paths are logical, `/` between names on every system; a
  // `\` would separate names where Windows reads it.
  const at = posix.normalize(path);
  if (at.startsWith("..") || at.startsWith("/") || at !== path || path.includes("\\")) fail(`${path} is not a path below the export`);
  const from = join(bundle, path);
  const stat = lstatSync(from, { throwIfNoEntry: false });
  if (!stat?.isFile()) fail(`${path} is listed but is not a file of the export: export again`);
  if (stat.size !== bytes) fail(`${path} changed since it was exported: export again`);
  mkdirSync(dirname(join(site, path)), { recursive: true });
  copyFileSync(from, join(site, path));
}
copyFileSync(join(bundle, "ljos-site.json"), join(site, "ljos-site.json"));

// Each page's head: what a browser's tab, a search result and a shared
// link show of it.
const html = (text) => String(text).replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);
const headOf = (r) => {
  const up = upFrom(r.route);
  const head = [];
  const title = r.title || page.title || r.entry.replace(/\.(qml|ljos)$/, "");
  const description = r.description || page.description;
  const image = r.image || page.image;
  if (description) {
    head.push(`<meta name="description" content="${html(description)}" />`);
    head.push(`<meta property="og:description" content="${html(description)}" />`);
  }
  head.push(`<meta property="og:title" content="${html(title)}" />`);
  if (r.canonical) {
    head.push(`<link rel="canonical" href="${html(r.canonical)}" />`);
    head.push(`<meta property="og:url" content="${html(r.canonical)}" />`);
  }
  // With no icon named, a browser asks for `/favicon.ico`, which no site
  // has: `data:,` is an icon of nothing, asked of nobody.
  head.push(`<link rel="icon" href="${page.icon ? `${up}${html(page.icon)}` : "data:,"}" />`);
  if (image) {
    head.push(`<meta property="og:image" content="${html(served ? new URL(image, served).href : `${up}${image}`)}" />`);
    head.push(`<meta name="twitter:card" content="summary_large_image" />`);
  }
  return { title, head };
};
// Each page is its own `index.html` beside its own copy of `main.js`, so
// the bundler knows which document a page starts at by where it imports
// it from (vite.config.js).
const template = readFileSync(join(here, "index.html"), "utf8");
const main = readFileSync(join(here, "main.js"), "utf8");
const pages = join(here, "pages");
rmSync(pages, { recursive: true, force: true });
const inputs = {};
for (const [i, r] of routes.entries()) {
  const dir = join(pages, dirOf(r.route));
  mkdirSync(dir, { recursive: true });
  const { title, head } = headOf(r);
  writeFileSync(
    join(dir, "index.html"),
    // A function, since a string's `$&` and the like stand for parts of the match.
    template.replace(/<title>[^<]*<\/title>/, () => `<title>${html(title)}</title>\n    ${head.join("\n    ")}`),
  );
  writeFileSync(join(dir, "main.js"), main);
  inputs[`page${i}`] = join(dir, "index.html");
}
if (routes.length > 1) step(`Prerendering ${routes.length} pages: ${routes.map((r) => r.route).join(", ")}`);

step("Compiling and bundling with ljos-web");
process.env.VITE_CONFIG_NATIVE_IGNORE_WARNING = "true";
let vite;
try {
  vite = await import("vite");
} catch (e) {
  fail("ljos-web's packages have no Vite: run `pnpm install` in that ljos-web", e.stack);
}
const dist = join(here, "dist");
try {
  await vite.build({
    root: pages,
    configFile: join(here, "vite.config.js"),
    logLevel: "warn",
    build: { outDir: dist, emptyOutDir: true, rollupOptions: { input: inputs } },
  });
} catch (e) {
  // The bundler's own message is a coloured summary that ends at the name
  // of the plugin: what went wrong is in the first of its errors.
  const said = stripVTControlCharacters(String(e.errors?.[0]?.message ?? e.message ?? e))
    .split("\n")
    .map((line) => line.trim())
    .filter(Boolean);
  fail(`ljos-web could not build the site: ${said.slice(0, 3).join(" ")}`, e.stack);
}
// The pages' pictures are named by their heads, which Vite does not read.
for (const at of new Set([page.icon, page.image, ...routes.map((r) => r.image)])) {
  if (!at) continue;
  mkdirSync(dirname(join(dist, at)), { recursive: true });
  copyFileSync(join(site, at), join(dist, at));
}
// A site that says where it is served tells a crawler its pages.
// DECISION: robots.txt says only where the sitemap is and turns nobody
// away; a project that wants otherwise puts its own beside the site.
// A sitemap names only addresses on its own host and scheme (sitemaps.org),
// and a crawler drops the rest: a route whose own canonical address is
// elsewhere is that host's sitemap's to list. With none left, there is no
// sitemap to name, and a robots.txt would say nothing else.
const home = served && new URL(served).origin;
const addressOf = (r) => r.canonical || new URL(dirOf(r.route) ? `${dirOf(r.route)}/` : "", served).href;
const crawled = served ? routes.map(addressOf).filter((url) => new URL(url).origin === home) : [];
if (crawled.length > 0) {
  const urls = crawled.map((url) => `  <url><loc>${html(url)}</loc></url>`).join("\n");
  writeFileSync(join(dist, "sitemap.xml"), `<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">\n${urls}\n</urlset>\n`);
  writeFileSync(join(dist, "robots.txt"), `Sitemap: ${new URL("sitemap.xml", served).href}\n`);
}

step(`Writing the site to ${out}`);
const there = lstatSync(out, { throwIfNoEntry: false });
const stamp = { ljos_web: manifest.ljos_web, files: Object.fromEntries(contents(dist)) };
writeFileSync(join(dist, STAMP), `${JSON.stringify(stamp, null, 2)}\n`);
mkdirSync(dirname(out), { recursive: true });
// The new site is made whole beside the old one before the old one moves:
// a disk that fills or a directory that refuses a write stops the build
// here, with the old site where it was. Its directory, like the one the
// old site is set aside in, is made for it: any name chosen here could be
// a directory of the person's.
if (Atomics.compareExchange(stage, 0, WORKING, PLACING) === ENDING) Atomics.wait(stage, 0, ENDING);
let next;
let ready;
try {
  next = mkdtempSync(`${out}.new-`);
  ready = join(next, "site");
  try {
    renameSync(dist, ready);
  } catch {
    // Another file system: copied, then the work directory's is left.
    cpSync(dist, ready, { recursive: true });
  }
} catch (e) {
  if (next) rmSync(next, { recursive: true, force: true });
  fail(`the site could not be written beside ${out} (${e.message}); the site there is as it was`, e.stack);
}
let aside = null;
let before = null;
try {
  if (there) {
    aside = mkdtempSync(`${out}.old-`);
    before = join(aside, "site");
    renameSync(out, before);
    // Looked at where nobody is writing to it any more, as it is removed there.
    const added = notOurs(before);
    if (added) {
      renameSync(before, out);
      rmdirSync(aside);
      rmSync(next, { recursive: true, force: true });
      keeps(added);
    }
  }
  renameSync(ready, out);
} catch (e) {
  // Whatever stopped the swap, the site before goes back where it was.
  let back = "";
  if (aside) {
    try {
      if (existsSync(before) && !existsSync(out)) renameSync(before, out);
      rmdirSync(aside);
    } catch (again) {
      back = `; the site before is in ${before} (${again.message})`;
    }
  }
  rmSync(next, { recursive: true, force: true });
  fail(`the site could not be moved to ${out} (${e.message})${back || (aside ? "; the site there is as it was" : "")}`, e.stack);
}
rmdirSync(next);
if (aside) rmSync(aside, { recursive: true, force: true });
const weigh = (dir) =>
  readdirSync(dir, { withFileTypes: true }).reduce(
    (sum, e) => sum + (e.isDirectory() ? weigh(join(dir, e.name)) : e.name === STAMP ? 0 : statSync(join(dir, e.name)).size),
    0,
  );
console.log(`done ${weigh(out)}`);
