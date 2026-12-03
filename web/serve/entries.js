// The documents the web preview can start at: a project's `.qml` and `.ljos`
// files (ljos-ui docs/DIALECT.md §4.23), which ljos-web compiles alike. Of
// two files of one name in one directory the `.ljos` one is read, as `ljos
// run` reads it, so the `.qml` one is no entry of its own.

const DOCUMENT = /\.(?:qml|ljos)$/;

export const entriesOf = (paths) => {
  const all = new Set(paths);
  return [...all]
    .filter((path) => DOCUMENT.test(path) && !(path.endsWith(".qml") && all.has(`${path.slice(0, -".qml".length)}.ljos`)))
    .sort();
};

// Main, in Ljós's API when it is written in it; else the first document.
export const firstEntry = (entries) => ["Main.ljos", "Main.qml"].find((main) => entries.includes(main)) ?? entries[0];

// The entry chosen before a change, while the project still has it. A `.qml`
// document a new `.ljos` namesake replaced is gone from the list, and a select
// whose value is gone falls back to its first option, so the choice starts
// over at Main.
export const keptEntry = (entries, was) => (entries.includes(was) ? was : firstEntry(entries));
