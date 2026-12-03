// A site from a Studio web export (`ljos-site.json`, DESIGN.md S6, the site
// contract): ljos-web's compiler and Vite plugin over the bundle's files.
// Studio's builder (`build.mjs`) runs it; ljos-web's own `buildSite` makes a
// page that cannot scroll as a document.
import { readFileSync } from "node:fs";
import { dirname, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { defineConfig } from "vite";
import qml from "ljos-web/vite";

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const site = path("./site");
const pages = path("./pages");
const manifest = JSON.parse(readFileSync(`${site}/ljos-site.json`, "utf8"));
// A manifest without routes is one page: its entry, at `/`.
const routes = manifest.routes?.length ? manifest.routes : [{ route: "/", entry: manifest.entry }];

// The route of the page whose `main.js` imports: build.mjs writes each
// page's copy in the route's own directory below `pages`.
const routeOf = (importer) => {
  const at = importer ? relative(pages, dirname(importer.split("?")[0])).replaceAll("\\", "/") : "";
  const route = at ? `/${at}` : "/";
  return routes.find((r) => r.route === route) ?? routes[0];
};

// `ljos-site:entry` is the document of the page that imports it, and
// `ljos-site:routes` says which page that is and where each routed
// document's page is, for main.js to make a link to a document go there.
const ROUTES = "\0ljos-site:routes:";
const sitePages = {
  name: "ljos-site-pages",
  enforce: "pre",
  resolveId(id, importer) {
    if (id === "ljos-site:entry") {
      return this.resolve(`${site}/${routeOf(importer).entry}`, importer, { skipSelf: true });
    }
    if (id === "ljos-site:routes") return `${ROUTES}${routeOf(importer).route}`;
    return null;
  },
  load(id) {
    if (!id.startsWith(ROUTES)) return null;
    const here = id.slice(ROUTES.length);
    return `export default ${JSON.stringify({ here, routes: Object.fromEntries(routes.map((r) => [r.entry, r.route])) })};`;
  },
};

export default defineConfig({
  base: "./",
  plugins: [
    sitePages,
    qml({
      qmlc: process.env.QMLC ?? "qmlc",
      // The project's own modules are found by their qmldirs below the
      // bundle, wherever its entry is.
      args: ["--root", site],
      // ljos-web has no QML of Ljos.Design: whoever runs the builder puts
      // Ljós's here.
      standins: [path("./standins")],
      // Ljós's controls, ljos-web's own copy of them, as Studio's preview
      // draws them, whatever Qt is installed: a site is built alike wherever
      // Studio runs.
      styles: "ljos",
    }),
  ],
  resolve: {
    dedupe: ["solid-js", "@solidjs/web", "ljos-web"],
  },
  build: { target: "esnext", chunkSizeWarningLimit: 4000 },
});
