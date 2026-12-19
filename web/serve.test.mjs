// What qmlc is shown of a project (`forQmlc`), run by `mise run web:serve:test`.

import assert from "node:assert/strict";
import { test } from "node:test";

import { compiledFirst, entryForQmlc, forQmlc, saidOf } from "./serve.mjs";
import { entriesOf, firstEntry, keptEntry } from "./serve/entries.js";
import { pinnedTo } from "./serve/pins.js";

test("with no alias, qmlc is shown the project as it is", () => {
  const files = { "App/Media/qmldir": "module App.Media\n", "mocks/App/Media/qmldir": "module App.Media\n", "Parts/qmldir": "module Parts\n# block Card 1.0 Card.qml\n" };
  assert.deepEqual(forQmlc(files), files);
});

test("an alias's directory is shown at the module's path, in place of what was there", () => {
  const shown = forQmlc(
    {
      "App/Data/qmldir": "module App.Data\n",
      "App/Data/Real.qml": "real",
      "App/Data/deep/Kept.qml": "kept",
      "mocks/data/qmldir": "module App.Data\n",
      "mocks/data/Fake.qml": "fake",
      "mocks/data/deep/Other.qml": "other",
    },
    [{ module: "App.Data", dir: "mocks/data" }],
  );
  assert.equal(shown["App/Data/Fake.qml"], "fake");
  assert.equal(shown["App/Data/Real.qml"], undefined);
  assert.equal(shown["App/Data/deep/Kept.qml"], "kept");
  assert.equal(shown["App/Data/Other.qml"], undefined);
  assert.equal(shown["mocks/data/qmldir"], undefined);
});

test("a hidden entry is shown beside itself under a JavaScript name", () => {
  const shown = entryForQmlc({ "Blocks/.Card.preview.qml": "stand-in", "Blocks/Card.qml": "card" }, "Blocks/.Card.preview.qml");
  assert.equal(shown.entry, "Blocks/_Card_preview.qml");
  assert.deepEqual(shown.files, { "Blocks/_Card_preview.qml": "stand-in", "Blocks/Card.qml": "card" });
  assert.deepEqual(compiledFirst(shown.files).sort(), ["Blocks/Card.qml", "Blocks/_Card_preview.qml"]);
});

test("the name given never takes a file's place", () => {
  const shown = entryForQmlc({ ".Card.preview.qml": "stand-in", "_Card_preview.qml": "theirs" }, ".Card.preview.qml");
  assert.equal(shown.entry, "_Card_preview_.qml");
  assert.equal(shown.files["_Card_preview.qml"], "theirs");
});

test("an entry that is named as one is left as it is", () => {
  const files = { "main.qml": "app" };
  assert.deepEqual(entryForQmlc(files, "main.qml"), { files, entry: "main.qml" });
});

test("a hidden file that is not run is not compiled", () => {
  assert.deepEqual(compiledFirst({ "Main.qml": "app", "Blocks/.Card.preview.qml": "// Mine" }), ["Main.qml"]);
});

test("what the compiler says of a renamed entry is said of the project's file, and of no other", () => {
  const said = saidOf(
    "_Card_preview.qml:3:5: no such type\nOther/_Card_preview.qml:2:1: no such type\nin _Card_preview.qml.js",
    "_Card_preview.qml",
    ".Card.preview.qml",
  );
  assert.equal(said, ".Card.preview.qml:3:5: no such type\nOther/_Card_preview.qml:2:1: no such type\nin _Card_preview.qml.js");
  assert.equal(saidOf("Blocks/_Card_preview.qml:1:1: x", "Blocks/_Card_preview.qml", "Blocks/.Card.preview.qml"), "Blocks/.Card.preview.qml:1:1: x");
  assert.equal(saidOf("Main.qml:1:1: x", "Main.qml", "Main.qml"), "Main.qml:1:1: x");
});

// A `.ljos` file is a document of Ljós's API (ljos-ui docs/DIALECT.md §4.23),
// which ljos-web compiles as it does a `.qml` one.
test("a `.ljos` document is compiled before the entry, as a `.qml` one is", () => {
  assert.deepEqual(compiledFirst({ "Main.qml": "app", "Badge.ljos": "badge", "Blocks/.Card.preview.ljos": "// Mine" }).sort(), ["Badge.ljos", "Main.qml"]);
});

test("of two files of one name the `.ljos` one is compiled, as `ljos run` reads it", () => {
  assert.deepEqual(compiledFirst({ "Badge.qml": "old", "Badge.ljos": "new", "Parts/Badge.qml": "other" }).sort(), ["Badge.ljos", "Parts/Badge.qml"]);
});

test("a hidden `.ljos` entry is shown beside itself under a JavaScript name", () => {
  const shown = entryForQmlc({ "Blocks/.Card.preview.ljos": "stand-in", "Blocks/Card.ljos": "card" }, "Blocks/.Card.preview.ljos");
  assert.equal(shown.entry, "Blocks/_Card_preview.ljos");
  assert.deepEqual(shown.files, { "Blocks/_Card_preview.ljos": "stand-in", "Blocks/Card.ljos": "card" });
});

test("the preview's entries are the project's `.qml` and `.ljos` documents", () => {
  assert.deepEqual(entriesOf(["qmldir", "Main.ljos", "Badge.qml", "theme.json"]), ["Badge.qml", "Main.ljos"]);
});

test("a `.qml` file whose `.ljos` namesake is read in its place is no entry", () => {
  assert.deepEqual(entriesOf(["Main.qml", "Main.ljos", "Other.qml"]), ["Main.ljos", "Other.qml"]);
});

test("the preview starts at Main, in Ljós's API when it is written in it", () => {
  assert.equal(firstEntry(["Card.ljos", "Main.ljos", "Main.qml"]), "Main.ljos");
  assert.equal(firstEntry(["Card.ljos", "Main.qml"]), "Main.qml");
  assert.equal(firstEntry(["Card.ljos", "Other.qml"]), "Card.ljos");
  assert.equal(firstEntry([]), undefined);
});

test("the chosen entry stays chosen while the project still has it", () => {
  assert.equal(keptEntry(["Card.qml", "Main.qml"], "Card.qml"), "Card.qml");
  assert.equal(keptEntry(["Card.qml", "Main.qml"], ""), "Main.qml");
});

test("an entry a `.ljos` namesake replaced gives way to Main, not to the list's first", () => {
  assert.equal(keptEntry(entriesOf(["Card.qml", "Main.qml", "Main.ljos"]), "Main.qml"), "Main.ljos");
  assert.equal(keptEntry(entriesOf(["Card.qml"]), "Gone.qml"), "Card.qml");
});

test("a pin stands on the object written at its comment's line and column", () => {
  const at = (line, column, window) => ({ declared: { file: "Main.qml", line, column }, window });
  const objects = [at(3, 5, "first"), at(3, 17, "second"), at(4, 5, "below")];
  assert.equal(pinnedTo(objects, "Main.qml", { line: 3, column: 17 })?.window, "second");
  assert.equal(pinnedTo(objects, "Other.qml", { line: 3, column: 17 }), undefined);
});

test("a pin whose column matches no object on its line stands on none of them", () => {
  const at = (line, column, window) => ({ declared: { file: "Main.qml", line, column }, window });
  assert.equal(pinnedTo([at(3, 5, "first"), at(3, 17, "second")], "Main.qml", { line: 3, column: 9 }), undefined);
  assert.equal(pinnedTo([at(3, 5, "only")], "Main.qml", { line: 3, column: 9 }), undefined);
});

test("where only the line is known, it must hold one object", () => {
  const at = (line, column, window) => ({ declared: { file: "Main.qml", line, column }, window });
  assert.equal(pinnedTo([at(3, 0, "only")], "Main.qml", { line: 3, column: 9 })?.window, "only");
  assert.equal(pinnedTo([at(3, 5, "only")], "Main.qml", { line: 3, column: 0 })?.window, "only");
  assert.equal(pinnedTo([at(3, 0, "first"), at(3, 0, "second")], "Main.qml", { line: 3, column: 9 }), undefined);
});

test("an object written without a column is not guessed among others on its line", () => {
  const at = (line, column, window) => ({ declared: { file: "Main.qml", line, column }, window });
  assert.equal(pinnedTo([at(3, 0, "first"), at(3, 5, "second")], "Main.qml", { line: 3, column: 9 }), undefined);
  assert.equal(pinnedTo([at(3, 0, "first"), at(3, 5, "second")], "Main.qml", { line: 3, column: 5 })?.window, "second");
});
