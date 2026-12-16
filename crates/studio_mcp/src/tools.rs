//! The tools, in wire order.

use std::sync::{Arc, Mutex};

use crate::assets::{self, AssetAction, AssetInfo};
use crate::files;
use crate::schema::Answers;
use ljos_mcp_core::{
    CallCtx, Cap, ErrorCode, SurfaceError, ToolAnnotations, ToolDef, ToolRegistry, denied,
    paginate, typed,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use studio_core::{
    Address, Goal, Interaction, Literal, Mode, Model, Node, Op, Outcome, StateEdit, StateInfo,
    TransitionInfo,
};

use crate::{Studio, blocks, error, lock, store_error};
use serde_json::json;

/// Tree pages hold this many objects unless asked for fewer.
const TREE_PAGE: usize = 200;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ProjectOpenArgs {
    /// Relative or absolute (`.` is the workspace). Left out: the open project.
    path: Option<String>,
    /// Absolute; opened as the workspace (`fs`).
    folder: Option<String>,
    /// On `assets/`: `list` it, `import` a picture or font, `remove` one no document uses (both `fs`).
    asset: Option<AssetAction>,
    /// `list` (inspect), the rest `fs`; `edit` holds `text` until `save`.
    files: Option<files::FilesAction>,
    /// `import`: a file below the workspace; `files`: the project's.
    file: Option<String>,
    /// `files`: what it holds.
    text: Option<String>,
    /// `rename`: the new path.
    to: Option<String>,
    /// Drops unsaved edits; saves over a change on disk.
    force: Option<bool>,
    /// `import`: the file in base64 (no `file` here); needs `name`.
    data: Option<String>,
    /// `import`: the name to give it. `remove`: the asset's name.
    name: Option<String>,
}

#[derive(Serialize, JsonSchema)]
struct ProjectInfo {
    project: String,
    /// `.qml` and `.ljos` documents, relative to the project.
    documents: Vec<String>,
    /// Documents a `.ljos` file of the same name is read in place of, and why.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    left_out: Vec<String>,
    /// What `files` `list` found.
    #[serde(skip_serializing_if = "Option::is_none")]
    files: Option<Vec<String>>,
    /// The listing stopped short.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    more: bool,
    /// The file a `files` action read or wrote.
    #[serde(skip_serializing_if = "Option::is_none")]
    file: Option<files::FileInfo>,
    /// What `save_all` wrote.
    #[serde(skip_serializing_if = "Option::is_none")]
    saved: Option<Vec<String>>,
    /// Files with edits not saved.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    unsaved: Vec<String>,
    /// Folders opened last, newest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    recent: Vec<String>,
    /// What `list` found.
    #[serde(skip_serializing_if = "Option::is_none")]
    assets: Option<Vec<AssetInfo>>,
    /// What `import` wrote.
    #[serde(skip_serializing_if = "Option::is_none")]
    asset: Option<AssetInfo>,
    /// The url `remove` took out.
    #[serde(skip_serializing_if = "Option::is_none")]
    removed: Option<String>,
    /// The targets a preview opens on and a breakpoint names, narrowest
    /// first; empty while `.studio/breakpoints.json` does not read.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    targets: Vec<TargetInfo>,
    /// Why `.studio/breakpoints.json` does not read, as the tools that use
    /// the targets refuse with it (`breakpoints_unreadable`).
    #[serde(skip_serializing_if = "Option::is_none")]
    breakpoints_unreadable: Option<String>,
}

#[derive(Serialize, JsonSchema)]
struct TargetInfo {
    name: String,
    /// The width its layouts start at; none for the narrowest.
    #[serde(skip_serializing_if = "Option::is_none")]
    from: Option<u32>,
    width: u32,
    height: u32,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct TreeArgs {
    doc: String,
    /// From a previous page's `next`.
    cursor: Option<String>,
    /// At most this many objects (default 200).
    limit: Option<usize>,
}

#[derive(Serialize, JsonSchema)]
struct TreeNode {
    /// The object's handle: stays true across edits.
    node: String,
    /// True of this generation only.
    path: String,
    #[serde(rename = "type")]
    ty: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    depth: usize,
    line: usize,
    /// `name: value` as written, groups dotted (`font.bold`).
    bindings: Vec<String>,
    /// The properties it declares, by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    properties: Vec<String>,
    /// The signals it declares, as `name(type argument, …)`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    signals: Vec<String>,
    /// The functions it declares, by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    functions: Vec<String>,
}

/// A declared signal as it would be written, less the keyword.
fn signal_text(s: &studio_core::DeclaredSignal) -> String {
    let arguments: Vec<String> = s
        .arguments
        .iter()
        .map(|(name, ty)| {
            if ty.is_empty() {
                name.clone()
            } else {
                format!("{ty} {name}")
            }
        })
        .collect();
    format!("{}({})", s.name, arguments.join(", "))
}

#[derive(Serialize, JsonSchema)]
struct Tree {
    doc: String,
    generation: u64,
    nodes: Vec<TreeNode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    next: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct TextArgs {
    doc: String,
    /// Byte offsets; the whole text when left out.
    start: Option<usize>,
    end: Option<usize>,
}

#[derive(Serialize, JsonSchema)]
struct Text {
    doc: String,
    generation: u64,
    start: usize,
    end: usize,
    text: String,
    /// Whether the whole document parses; structural edits wait until it does.
    parses: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct NewArgs {
    /// A new `.qml` or `.ljos` path relative to the project; the extension
    /// says which API it is written in.
    doc: String,
    /// Its text; default an empty `Item`: `import QtQuick` in a `.qml` file,
    /// `import Ljos.Ui` in a `.ljos` one.
    text: Option<String>,
    /// A project JSON file of records. Not with `text`.
    data: Option<String>,
    /// `json` (default): a `JsonListModel` of it; `list`: a `ListModel` copy.
    #[serde(default)]
    model: DataModel,
    /// Also declare it a functional block in the `qmldir` beside it.
    #[serde(default)]
    block: bool,
    /// Skin `Module.Name`'s slots.
    shell: Option<String>,
    #[serde(default)]
    dry_run: bool,
}

/// How a document keeps a JSON file's records.
#[derive(Clone, Copy, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum DataModel {
    /// A `JsonListModel` whose `source` is the file: the file stays the
    /// data.
    #[default]
    Json,
    /// A `ListModel` copy of the records, edited as QML from then on.
    List,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct EditTextArgs {
    doc: String,
    /// The generation the offsets were read at.
    generation: u64,
    /// Byte range to replace; the whole text when both are left out.
    start: Option<usize>,
    end: Option<usize>,
    text: String,
    /// A person's typing: joins the last in one undo step until a 1 s pause or a new word.
    #[serde(default)]
    typing: bool,
    #[serde(default)]
    dry_run: bool,
}

#[derive(Serialize, JsonSchema)]
struct ChangeOut {
    /// Byte range of the text before the edit.
    start: usize,
    end: usize,
    text: String,
}

#[derive(Serialize, JsonSchema)]
pub(crate) struct EditOut {
    doc: String,
    /// The document's generation now; pass it with the next edit.
    generation: u64,
    changes: Vec<ChangeOut>,
    /// The history entry; absent for a dry run or an unchanged document.
    #[serde(skip_serializing_if = "Option::is_none")]
    history: Option<u64>,
    /// The handle of the object put or moved.
    #[serde(skip_serializing_if = "Option::is_none")]
    node: Option<String>,
    /// The id the object put has.
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    /// The text the edit would give, for a dry run.
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    /// The document already said this: nothing was written and no history
    /// entry made.
    // Always serialised, `false` on a write: the output schema requires it.
    unchanged: bool,
    /// The `generation` the edit was made against, when the document had
    /// moved on since and the edit was applied past what others wrote.
    #[serde(skip_serializing_if = "Option::is_none")]
    rebased_from: Option<u64>,
}

impl From<Outcome> for EditOut {
    fn from(o: Outcome) -> Self {
        Self {
            doc: o.doc,
            generation: o.generation,
            changes: o
                .changes
                .into_iter()
                .map(|c| ChangeOut {
                    start: c.range.start,
                    end: c.range.end,
                    text: c.replacement,
                })
                .collect(),
            history: o.history,
            node: o.node,
            id: None,
            unchanged: o.unchanged,
            text: o.text,
            rebased_from: o.rebased,
        }
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct FindArgs {
    /// One document; every one that parses when left out.
    doc: Option<String>,
    id: Option<String>,
    #[serde(rename = "type")]
    ty: Option<String>,
    /// Has a binding of this name (`font.bold`).
    binding: Option<String>,
    /// Some binding's value contains this text.
    text: Option<String>,
}

#[derive(Serialize, JsonSchema)]
struct Found {
    doc: String,
    node: String,
    path: String,
    #[serde(rename = "type")]
    ty: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<String>,
}

#[derive(Serialize, JsonSchema)]
struct FindOut {
    nodes: Vec<Found>,
    /// Documents left out because they do not parse.
    // This and `unreadable` are serialised when empty too: the output
    // schema requires both.
    broken: Vec<String>,
    /// Documents left out because they could not be read (not UTF-8, gone
    /// since they were listed); `document_text` on one says why.
    unreadable: Vec<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SelectArgs {
    doc: String,
    /// Empty or null clears the selection.
    #[serde(default, deserialize_with = "list_or_null")]
    nodes: Vec<Address>,
    /// Instead of `nodes`: a point in the open preview, in logical pixels; selects what is declared where the topmost object is. Nothing there clears it.
    at: Option<Point>,
    /// Toggle these in the selection instead of replacing it.
    #[serde(default)]
    add: bool,
    /// Also hold the selection and what it holds (`mutate`): others' edits of them are `busy` until the caller is idle 5 s (5 min at most). Selecting nothing lets go.
    #[serde(default)]
    hold: bool,
}

#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Point {
    x: f64,
    y: f64,
}

#[derive(Serialize, JsonSchema)]
struct Selection {
    selection: Vec<Found>,
    /// The handles of `doc` the caller holds.
    held: Vec<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct NodeArgs {
    doc: String,
    node: Address,
}

#[derive(Serialize, JsonSchema)]
struct BindingOut {
    name: String,
    value: String,
    start: usize,
    end: usize,
    /// A `property` this object declares, not a setting of an inherited one.
    declared: bool,
}

#[derive(Serialize, JsonSchema)]
struct Inspected {
    doc: String,
    generation: u64,
    node: String,
    path: String,
    #[serde(rename = "type")]
    ty: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    start: usize,
    end: usize,
    line: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent: Option<String>,
    bindings: Vec<BindingOut>,
    children: Vec<Found>,
    /// Its `State`s in order, each with the values it changes as written.
    states: Vec<StateInfo>,
    transitions: Vec<TransitionInfo>,
    /// The flows written in it and in everything it holds, in order.
    interactions: Vec<Interaction>,
    /// The data it sees: its own as a `ListModel`, a list's model's, or
    /// in a list's delegate the list's, whose roles bind as `model.role`.
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<Model>,
    /// Every signal it has, which a flow's `signal` may name: what it
    /// declares, then its type's own and inherited, each with its
    /// arguments. Absent for a type described nowhere Studio looks (no
    /// import, project file, type dump or Ljós type has it).
    #[serde(skip_serializing_if = "Option::is_none")]
    signals: Option<Vec<crate::signals::Signal>>,
    /// What its type takes that the project says: the properties its files
    /// and type dumps declare, written here or not.
    takes: Vec<String>,
    /// Its own API as written here: the properties, signals, functions and
    /// handlers it declares, each with its range.
    members: Vec<studio_core::Member>,
    /// Every property it can be given, nearest first, with the values of
    /// those that are enums.
    offers: Vec<crate::signals::Offer>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct InsertArgs {
    doc: String,
    /// Generation read; `path` needs it (handles, ids move past others' edits).
    generation: Option<u64>,
    parent: Address,
    /// Child position; default the end.
    index: Option<usize>,
    /// One QML object or member (`function f() {}`, `signal s()`, `property int n`, `onClicked: f()`). With `block`: its inputs; none for it bare.
    text: Option<String>,
    /// `Module.Name` from `blocks_list`, imported; `text` must be of its type.
    block: Option<String>,
    /// Modules it needs (`Shop.Blocks`); the toolkit's are added.
    import: Option<Modules>,
    /// New `Slot`'s name (imports Ljos.Blocks); `text`: its default.
    slot: Option<String>,
    /// Member to rewrite as `text`; uses keep the old name.
    replace: Option<String>,
    /// Add an `id` if none (default true).
    id: Option<bool>,
    #[serde(default)]
    dry_run: bool,
}

/// One module or several.
#[derive(Deserialize, JsonSchema)]
#[serde(untagged)]
enum Modules {
    One(String),
    Many(Vec<String>),
}

impl Modules {
    fn list(self) -> Vec<String> {
        match self {
            Modules::One(module) => vec![module],
            Modules::Many(modules) => modules,
        }
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct MoveArgs {
    doc: String,
    /// Generation read; `path` needs it (handles, ids move past others' edits).
    generation: Option<u64>,
    node: Address,
    parent: Address,
    /// Index in the new parent, without the moved object; default the end.
    index: Option<usize>,
    #[serde(default)]
    dry_run: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct RemoveArgs {
    doc: String,
    /// Generation read; `path` needs it (handles, ids move past others' edits).
    generation: Option<u64>,
    node: Address,
    /// Member name.
    member: Option<String>,
    #[serde(default)]
    dry_run: bool,
}

/// A literal a property is set to.
#[derive(Deserialize, JsonSchema)]
#[serde(untagged)]
enum LiteralArg {
    Bool(bool),
    Number(serde_json::Number),
    String(String),
}

/// A value that must be given, `null` included. Serde reads a missing
/// `Option` field as `None`, so a `value` left out by mistake would remove
/// a binding; this type is not an `Option`, so a missing one is refused,
/// and its schema is `Option<T>`'s: required, and `null` allowed.
struct Present<T>(Option<T>);

impl<'de, T: serde::de::DeserializeOwned> Deserialize<'de> for Present<T> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        // Serde fills a missing field by asking for an `Option`, which says
        // `None`; asked for any value, it says the field is missing.
        let value = serde_json::Value::deserialize(d)?;
        serde_json::from_value(value)
            .map(Present)
            .map_err(serde::de::Error::custom)
    }
}

impl<T: JsonSchema> JsonSchema for Present<T> {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> std::borrow::Cow<'static, str> {
        <Option<T>>::schema_name()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        <Option<T>>::json_schema(generator)
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PropertyArgs {
    doc: String,
    /// Generation read; `path` needs it (handles, ids move past others' edits).
    generation: Option<u64>,
    node: Address,
    /// `width`, `font.bold`; written grouped or dotted as the file already does.
    name: String,
    /// `null` removes the binding. Required.
    value: Present<LiteralArg>,
    #[serde(default)]
    dry_run: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct BindingArgs {
    doc: String,
    /// Generation read; `path` needs it (handles, ids move past others' edits).
    generation: Option<u64>,
    node: Address,
    /// A property (`width`) or a handler (`onClicked`).
    name: String,
    /// QML after the `:` (`parent.width / 2`, `{ count++ }`); `null` removes it. Required.
    value: Present<String>,
    #[serde(default)]
    dry_run: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum StateAction {
    Add,
    Rename,
    Remove,
    /// Set or remove one value the state changes.
    Change,
    /// Set or remove the state's `when`.
    When,
    AddTransition,
    RemoveTransition,
    /// A flow on `trigger`: to `state` or, by `navigator`, to `open`.
    Interaction,
    RemoveInteraction,
    Bound,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct StateEditArgs {
    doc: String,
    generation: Option<u64>,
    /// The states' object; default the root.
    node: Option<Address>,
    action: StateAction,
    /// The state; all but the transition actions need it.
    state: Option<String>,
    /// `rename`: the new name.
    new_name: Option<String>,
    /// `add`, `when`: the QML after `when:`; left out of `when`, removes it.
    when: Option<String>,
    /// A `project_open` target; `add`, `when`: its bound is the `when`.
    breakpoint: Option<String>,
    /// Where `breakpoint` starts (a new name adds it); breakpoint `when`s follow.
    bound: Option<u32>,
    /// `change`: the object; it needs an id.
    target: Option<Address>,
    /// `change`: its property (`text`, `anchors.left`).
    name: Option<String>,
    /// `change`: a literal; neither this nor `binding` removes the value.
    value: Option<LiteralArg>,
    /// `change`: an expression (`root.width / 2`).
    binding: Option<String>,
    /// Transitions: the states between; default `*` (any).
    from: Option<String>,
    to: Option<String>,
    /// `add_transition`: the animations it runs, in QML.
    animations: Option<String>,
    /// Interactions: the object tapped.
    trigger: Option<Address>,
    /// Interactions: its signal (`clicked`); default a `TapHandler`'s tap.
    signal: Option<String>,
    /// `interaction`: a sibling document to open, not with `state`.
    open: Option<String>,
    /// `interaction`: the `Loader` or `StackView` that opens it.
    navigator: Option<Address>,
    #[serde(default)]
    dry_run: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ContributeArgs {
    doc: String,
    generation: Option<u64>,
    /// As in `blocks_list` (`controls`).
    slot: Option<String>,
    /// Where it goes; default the root.
    parent: Option<Address>,
    /// Or the instance to skin alone.
    node: Option<Address>,
    /// How it joins the slot; default the runtime's.
    mode: Option<Mode>,
    /// Place among the slot's contributions.
    order: Option<i64>,
    /// One QML object to show.
    text: Option<String>,
    /// Or a `Module.Name` from `blocks_list`, shown bare.
    block: Option<String>,
    /// Contribution to take out instead.
    remove: Option<Address>,
    #[serde(default)]
    dry_run: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum HistoryAction {
    List,
    Undo,
    Redo,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct HistoryArgs {
    action: HistoryAction,
    /// Undo or redo the newest edit whoever made it, not the caller's own.
    #[serde(default)]
    all: bool,
}

#[derive(Serialize, JsonSchema)]
struct EntryOut {
    id: u64,
    doc: String,
    label: String,
    /// Who made it: an MCP client's name, `agent` for one that gave none,
    /// `person` for the window, `outside Studio` for a change found in the
    /// file.
    author: String,
    removed: usize,
    added: usize,
}

impl From<studio_core::EntrySummary> for EntryOut {
    fn from(e: studio_core::EntrySummary) -> Self {
        Self {
            id: e.id,
            doc: e.doc,
            label: e.label,
            author: e.author,
            removed: e.removed,
            added: e.added,
        }
    }
}

#[derive(Serialize, JsonSchema)]
struct HistoryOut {
    /// The entry undone or redone.
    #[serde(skip_serializing_if = "Option::is_none")]
    entry: Option<EntryOut>,
    /// Its document's generation after it, when the document still exists.
    #[serde(skip_serializing_if = "Option::is_none")]
    generation: Option<u64>,
    /// Oldest first.
    done: Vec<EntryOut>,
    /// Next to redo first.
    undone: Vec<EntryOut>,
}

#[derive(Deserialize, JsonSchema, Clone, Copy)]
enum Variant {
    #[serde(rename = "light")]
    Light,
    #[serde(rename = "dark")]
    Dark,
    #[serde(rename = "lightHigh")]
    LightHigh,
    #[serde(rename = "darkHigh")]
    DarkHigh,
}

impl Variant {
    fn name(self) -> &'static str {
        match self {
            Variant::Light => "light",
            Variant::Dark => "dark",
            Variant::LightHigh => "lightHigh",
            Variant::DarkHigh => "darkHigh",
        }
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ThemeArgs {
    /// Nearest theme.json up from doc; default preview's or project's.
    doc: Option<String>,
    /// Role (`Colors.accent`) or group (`Spacing`); omit to list.
    token: Option<String>,
    /// With no `token`: every value.
    #[serde(default)]
    verbose: bool,
    /// `null` resets to module; omit to read.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "Option<serde_json::Value>")]
    value: Option<Option<serde_json::Value>>,
    /// Colour variant; string sets light and dark.
    variant: Option<Variant>,
    /// Theme file generation; 0 if absent.
    generation: Option<u64>,
    #[serde(default)]
    dry_run: bool,
    /// `export` or `import` the files of `format`.
    action: Option<ThemeAction>,
    /// `design_md`: DESIGN.md + tokens.css; `dtcg`: theme.tokens.json.
    format: Option<ThemeFormat>,
    /// Project dir for the files.
    dir: Option<String>,
    /// Inline DESIGN.md.
    design_md: Option<String>,
    /// Inline tokens.css.
    tokens_css: Option<String>,
    /// Inline theme.tokens.json.
    tokens_json: Option<String>,
}

#[derive(Deserialize, JsonSchema, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum ThemeAction {
    Export,
    Import,
}

// What a theme is exported to and imported from: the DESIGN.md contract
// with its stylesheet, or Design Tokens, the JSON design tools trade. A
// plain comment, so the field's own line is all the schema carries.
#[derive(Deserialize, JsonSchema, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum ThemeFormat {
    DesignMd,
    Dtcg,
}

/// A list that may be `null`: an agent that has nothing to give often says
/// so with `null`, and means what an empty list means.
fn list_or_null<'de, D, T>(d: D) -> Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<Vec<T>>::deserialize(d).map(Option::unwrap_or_default)
}

/// A field that is there, `null` or not: `Some(None)` for `null`.
fn present<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<Option<serde_json::Value>>, D::Error> {
    Option::<serde_json::Value>::deserialize(d).map(Some)
}

#[derive(Serialize, JsonSchema)]
struct TokenOut {
    token: String,
    /// `color`, `int`, `real` or `curve`.
    kind: &'static str,
    /// The module's value; a colour's light, dark, lightHigh and darkHigh.
    module: serde_json::Value,
    /// The theme file's, absent when it sets none.
    #[serde(skip_serializing_if = "Option::is_none")]
    theme: Option<serde_json::Value>,
}

#[derive(Serialize, JsonSchema)]
struct ThemeOut {
    /// The theme file.
    file: String,
    /// Its generation; 0 while it does not exist.
    generation: u64,
    /// Read: whether the file exists.
    #[serde(skip_serializing_if = "Option::is_none")]
    exists: Option<bool>,
    /// Read: why Ljós would not load the file; its values are left out.
    #[serde(skip_serializing_if = "Option::is_none")]
    problem: Option<String>,
    /// Read: the tokens asked for.
    #[serde(skip_serializing_if = "Option::is_none")]
    tokens: Option<Vec<TokenOut>>,
    /// Read with no `token`: every role's name.
    #[serde(skip_serializing_if = "Option::is_none")]
    roles: Option<Vec<String>>,
    /// Written: the edit, as other edits answer it.
    #[serde(skip_serializing_if = "Option::is_none")]
    doc: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    changes: Option<Vec<ChangeOut>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    history: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    /// Written: whether the file already said this, so nothing was written
    /// and no history entry made. In every write's answer; a read has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    unchanged: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    design_md: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tokens_css: Option<String>,
    /// Export with `format: dtcg`: the Design Tokens.
    #[serde(skip_serializing_if = "Option::is_none")]
    tokens_json: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    files: Option<Vec<String>>,
    // Export, and import from files: the folder they are in, `.` for the
    // project's top.
    #[serde(skip_serializing_if = "Option::is_none")]
    dir: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    written: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    imported: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    unmapped: Option<Vec<UnmappedOut>>,
}

#[derive(Serialize, JsonSchema)]
struct UnmappedOut {
    source: String,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    value: Option<String>,
    reason: String,
}

/// The theme file of `doc`: `doc` itself when it is one; else the one Ljós
/// reads for an entry there (`ljos_design::theme::find`), the nearest
/// `theme.json` from its directory up to the project's; else the project's
/// own, where Ljós looks and watches when there is none, so a new one is
/// made there. A `doc` outside the project is answered as itself, a path the
/// store refuses: the file beside it can be the project's own when it sits
/// directly under `/`, or is a link at the project's top.
pub(crate) fn theme_file(store: &dyn studio_core::Store, doc: &str) -> String {
    let file = studio_core::theme::FILE;
    if doc.is_empty() {
        return file.to_owned();
    }
    if doc == file || doc.ends_with(&format!("/{file}")) {
        return doc.to_owned();
    }
    let beside = |dir: &str| match dir {
        "" => file.to_owned(),
        dir => format!("{dir}/{file}"),
    };
    let mut dir = doc.rsplit_once('/').map_or("", |(dir, _)| dir);
    // `MemStore` confines nothing, so the path is judged here as well as by
    // the store, which alone sees where a link leads.
    let plain = std::path::Path::new(doc)
        .components()
        .all(|c| matches!(c, std::path::Component::Normal(_)));
    if !plain || store.resolved(doc).is_err() {
        return doc.to_owned();
    }
    loop {
        if store.exists(&beside(dir)) {
            return beside(dir);
        }
        match dir.rsplit_once('/') {
            Some((up, _)) => dir = up,
            None if !dir.is_empty() => dir = "",
            None => break,
        }
    }
    file.to_owned()
}

/// The theme file Ljós reads for `doc` when it runs it: it starts from the
/// real file, so a link in the project has the theme of what it leads to. An
/// export keeps the path as written ([`theme_file`]): a bundle lists a linked
/// file as a real one under the link's name.
pub(crate) fn running_theme_file(store: &dyn studio_core::Store, doc: &str) -> String {
    // A theme file is itself under its own name, wherever a link takes it.
    if doc.rsplit('/').next() == Some(studio_core::theme::FILE) {
        return theme_file(store, doc);
    }
    match store.resolved(doc) {
        Ok(real) => theme_file(store, &real),
        Err(_) => theme_file(store, doc),
    }
}

fn design_dir(file: &str, dir: Option<&str>) -> Result<String, SurfaceError> {
    let raw = match dir {
        Some(d) => d.trim_end_matches('/'),
        None => file.rsplit_once('/').map_or("", |(parent, _)| parent),
    };
    if raw.is_empty() || raw == "." {
        return Ok(String::new());
    }
    let ok = std::path::Path::new(raw)
        .components()
        .all(|c| matches!(c, std::path::Component::Normal(_)));
    if !ok {
        return Err(SurfaceError::new(
            ErrorCode::PathDenied,
            format!("`{raw}` is outside the project"),
        ));
    }
    Ok(raw.to_owned())
}

/// Where a project keeps the folder its DESIGN.md and Design Tokens are
/// written to and read from, once a written export or an import from files
/// named one: what the window's *Tokens* panel and command palette use.
const DESIGN_SETTINGS: &str = ".studio/design.json";

fn remembered_dir(store: &dyn studio_core::Store) -> Option<String> {
    let text = store.read(DESIGN_SETTINGS).ok()?;
    let settings: serde_json::Value = serde_json::from_str(&text).ok()?;
    settings.get("dir")?.as_str().map(str::to_owned)
}

/// The folder of the files: `dir` as given, else the one the project
/// remembers, else the theme file's.
fn files_dir(
    store: &dyn studio_core::Store,
    file: &str,
    given: Option<&str>,
) -> Result<String, SurfaceError> {
    match given {
        Some(dir) => design_dir(file, Some(dir)),
        // A remembered folder no longer inside the project (the file was
        // edited by hand, or the folder became a link that leads out) is
        // forgotten rather than refused: the person did not name it in this
        // call. The store judges a link where it really leads.
        None => match remembered_dir(store) {
            Some(dir) => design_dir(file, Some(&dir))
                .ok()
                .filter(|d| d.is_empty() || store.resolved(d).is_ok())
                .map_or_else(|| design_dir(file, None), Ok),
            None => design_dir(file, None),
        },
    }
}

/// The project remembers a folder a call named, once its files were
/// written or read; one it already remembers is not written again.
fn remember_dir(
    store: &dyn studio_core::Store,
    given: Option<&str>,
    dir: &str,
) -> Result<(), SurfaceError> {
    if given.is_none() {
        return Ok(());
    }
    let shown = shown_dir(dir);
    if remembered_dir(store).as_deref() == Some(shown.as_str()) {
        return Ok(());
    }
    let text = format!("{}\n", serde_json::json!({ "dir": shown }));
    store
        .write(DESIGN_SETTINGS, &text)
        .map_err(|e| error(studio_core::Error::Store(e)))
}

fn shown_dir(dir: &str) -> String {
    if dir.is_empty() {
        ".".to_owned()
    } else {
        dir.to_owned()
    }
}

fn join_rel(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_owned()
    } else {
        format!("{dir}/{name}")
    }
}

fn theme_export(
    ctx: &CallCtx,
    studio: &mut Studio,
    file: &str,
    a: ThemeArgs,
) -> Result<ThemeOut, SurfaceError> {
    if a.design_md.is_some() || a.tokens_css.is_some() {
        return Err(SurfaceError::invalid_argument(
            "`design_md` and `tokens_css` go with `action: \"import\"`".to_owned(),
        ));
    }
    if !a.dry_run && !ctx.caps.contains(Cap::Fs) {
        return Err(denied("theme_set", Cap::Fs, ctx));
    }
    let dir = files_dir(studio.session.store(), file, a.dir.as_deref())?;
    let (read, parsed) = current_theme(studio, file)?;
    let md_path = join_rel(&dir, studio_core::design_md::DESIGN_MD);
    let css_path = join_rel(&dir, studio_core::design_md::TOKENS_CSS);
    let existing_md = if ctx.caps.contains(Cap::Fs) {
        read_optional_file(studio.session.store(), &md_path)?
    } else {
        None
    };
    let exported =
        studio_core::design_md::export_merging(&read.file, parsed.as_ref(), existing_md.as_deref());
    if !a.dry_run {
        studio
            .session
            .store()
            .write(&md_path, &exported.design_md)
            .map_err(|e| error(studio_core::Error::Store(e)))?;
        studio
            .session
            .store()
            .write(&css_path, &exported.tokens_css)
            .map_err(|e| error(studio_core::Error::Store(e)))?;
        remember_dir(studio.session.store(), a.dir.as_deref(), &dir)?;
    }
    Ok(ThemeOut {
        file: read.file,
        generation: read.generation,
        exists: None,
        problem: None,
        tokens: None,
        roles: None,
        doc: None,
        changes: None,
        history: None,
        text: None,
        unchanged: None,
        design_md: Some(exported.design_md),
        tokens_css: Some(exported.tokens_css),
        tokens_json: None,
        files: Some(vec![md_path, css_path]),
        dir: Some(shown_dir(&dir)),
        written: Some(!a.dry_run),
        imported: None,
        unmapped: None,
    })
}

/// The theme file `file` as the session has it, and the theme it gives
/// when it exists; a theme Ljós would not read is refused with its reasons.
fn current_theme(
    studio: &mut Studio,
    file: &str,
) -> Result<(studio_core::Tokens, Option<ljos_design::theme::Theme>), SurfaceError> {
    let read = studio.session.tokens(file, None).map_err(error)?;
    if !read.exists {
        return Ok((read, None));
    }
    let (text, _) = studio.session.text(&read.file).map_err(error)?;
    let theme = studio_core::theme::read(&read.file, text)
        .map_err(|e| error(studio_core::Error::Theme(e)))?;
    Ok((read, Some(theme)))
}

/// Writes the theme as Design Tokens beside it (or in `dir`): the roles it
/// sets and none of the module's, for a design tool to take up.
fn theme_export_tokens(
    ctx: &CallCtx,
    studio: &mut Studio,
    file: &str,
    a: ThemeArgs,
) -> Result<ThemeOut, SurfaceError> {
    if a.tokens_json.is_some() {
        return Err(SurfaceError::invalid_argument(
            "`tokens_json` goes with `action: \"import\"`".to_owned(),
        ));
    }
    if !a.dry_run && !ctx.caps.contains(Cap::Fs) {
        return Err(denied("theme_set", Cap::Fs, ctx));
    }
    let dir = files_dir(studio.session.store(), file, a.dir.as_deref())?;
    let (read, parsed) = current_theme(studio, file)?;
    let path = join_rel(&dir, studio_core::theme::TOKENS_FILE);
    let tokens_json = studio_core::theme::to_tokens(&read.file, parsed.as_ref());
    if !a.dry_run {
        studio
            .session
            .store()
            .write(&path, &tokens_json)
            .map_err(|e| error(studio_core::Error::Store(e)))?;
        remember_dir(studio.session.store(), a.dir.as_deref(), &dir)?;
    }
    Ok(ThemeOut {
        file: read.file,
        generation: read.generation,
        exists: None,
        problem: None,
        tokens: None,
        roles: None,
        doc: None,
        changes: None,
        history: None,
        text: None,
        unchanged: None,
        design_md: None,
        tokens_css: None,
        tokens_json: Some(tokens_json),
        files: Some(vec![path]),
        dir: Some(shown_dir(&dir)),
        written: Some(!a.dry_run),
        imported: None,
        unmapped: None,
    })
}

/// Reads Design Tokens (inline, or the file beside the theme or in `dir`)
/// into the theme: each role they give is set, the rest kept, as one edit.
fn theme_import_tokens(
    ctx: &CallCtx,
    studio: &mut Studio,
    file: &str,
    a: ThemeArgs,
) -> Result<ThemeOut, SurfaceError> {
    let inline = a.tokens_json.is_some();
    if inline && a.dir.is_some() {
        return Err(SurfaceError::invalid_argument(
            "`dir` cannot be combined with inline `tokens_json`".to_owned(),
        ));
    }
    if !inline && !ctx.caps.contains(Cap::Fs) {
        return Err(denied("theme_set", Cap::Fs, ctx));
    }
    let mut read_from = None;
    let (source, text, files) = match a.tokens_json {
        // Inline tokens are named in errors as the file they would be.
        Some(text) => (studio_core::theme::TOKENS_FILE.to_owned(), text, Vec::new()),
        None => {
            let dir = files_dir(studio.session.store(), file, a.dir.as_deref())?;
            let path = join_rel(&dir, studio_core::theme::TOKENS_FILE);
            let Some(text) = read_optional_file(studio.session.store(), &path)? else {
                return Err(SurfaceError::new(
                    ErrorCode::NotFound,
                    format!("{path} does not exist"),
                ));
            };
            read_from = Some(dir);
            (path.clone(), text, vec![path])
        }
    };
    let result = studio
        .session
        .import_tokens(file, a.generation, &source, &text, a.dry_run)
        .map_err(error)?;
    if let Some(dir) = &read_from
        && !a.dry_run
    {
        remember_dir(studio.session.store(), a.dir.as_deref(), dir)?;
    }
    Ok(import_out(
        result,
        files,
        read_from.as_deref().map(shown_dir),
    ))
}

fn read_optional_file(
    store: &dyn studio_core::Store,
    path: &str,
) -> Result<Option<String>, SurfaceError> {
    match store.read(path) {
        Ok(text) => Ok(Some(text)),
        Err(studio_core::StoreError::Missing(_)) => Ok(None),
        Err(e) => Err(error(studio_core::Error::Store(e))),
    }
}

fn theme_import(
    ctx: &CallCtx,
    studio: &mut Studio,
    file: &str,
    a: ThemeArgs,
) -> Result<ThemeOut, SurfaceError> {
    let inline = a.design_md.is_some() || a.tokens_css.is_some();
    if inline && a.dir.is_some() {
        return Err(SurfaceError::invalid_argument(
            "`dir` cannot be combined with inline `design_md` or `tokens_css`".to_owned(),
        ));
    }
    if !inline && !ctx.caps.contains(Cap::Fs) {
        return Err(denied("theme_set", Cap::Fs, ctx));
    }
    let mut read_from = None;
    let (md, css, files) = if inline {
        (a.design_md, a.tokens_css, Vec::new())
    } else {
        let dir = files_dir(studio.session.store(), file, a.dir.as_deref())?;
        let md_path = join_rel(&dir, studio_core::design_md::DESIGN_MD);
        let css_path = join_rel(&dir, studio_core::design_md::TOKENS_CSS);
        let md = read_optional_file(studio.session.store(), &md_path)?;
        let css = read_optional_file(studio.session.store(), &css_path)?;
        let mut files = Vec::new();
        if md.is_some() {
            files.push(md_path.clone());
        }
        if css.is_some() {
            files.push(css_path.clone());
        }
        if files.is_empty() {
            return Err(SurfaceError::new(
                ErrorCode::NotFound,
                format!("neither {md_path} nor {css_path} exists"),
            ));
        }
        read_from = Some(dir);
        (md, css, files)
    };
    let result = studio
        .session
        .import_design(file, a.generation, md.as_deref(), css.as_deref(), a.dry_run)
        .map_err(error)?;
    if let Some(dir) = &read_from
        && !a.dry_run
    {
        remember_dir(studio.session.store(), a.dir.as_deref(), dir)?;
    }
    Ok(import_out(
        result,
        files,
        read_from.as_deref().map(shown_dir),
    ))
}

/// An import's answer: the edit to the theme file, the files read, what
/// was taken and what was not, and the folder the files were read from.
fn import_out(
    result: studio_core::DesignImport,
    files: Vec<String>,
    dir: Option<String>,
) -> ThemeOut {
    let edit = EditOut::from(result.outcome);
    ThemeOut {
        file: edit.doc.clone(),
        generation: edit.generation,
        exists: None,
        problem: None,
        tokens: None,
        roles: None,
        doc: Some(edit.doc),
        changes: Some(edit.changes),
        history: edit.history,
        text: edit.text,
        unchanged: Some(edit.unchanged),
        design_md: None,
        tokens_css: None,
        tokens_json: None,
        files: Some(files),
        dir,
        written: None,
        imported: Some(result.imported),
        unmapped: Some(
            result
                .unmapped
                .into_iter()
                .map(|u| UnmappedOut {
                    source: u.source,
                    name: u.name,
                    value: u.value,
                    reason: u.reason,
                })
                .collect(),
        ),
    }
}

fn theme_set(
    ctx: &CallCtx,
    studio: &Mutex<Studio>,
    a: ThemeArgs,
) -> Result<ThemeOut, SurfaceError> {
    let files_args = a.format.is_some()
        || a.dir.is_some()
        || a.design_md.is_some()
        || a.tokens_css.is_some()
        || a.tokens_json.is_some();
    if a.action.is_none() && files_args {
        return Err(SurfaceError::invalid_argument(
            "`format`, `dir`, `design_md`, `tokens_css` and `tokens_json` go with `action`"
                .to_owned(),
        ));
    }
    // Inline Design Tokens say which files they are; anything else is the
    // DESIGN.md pair, as it was before there was a choice.
    let format = a.format.unwrap_or(if a.tokens_json.is_some() {
        ThemeFormat::Dtcg
    } else {
        ThemeFormat::DesignMd
    });
    match format {
        ThemeFormat::DesignMd if a.tokens_json.is_some() => {
            return Err(SurfaceError::invalid_argument(
                "`tokens_json` goes with `format: \"dtcg\"`".to_owned(),
            ));
        }
        ThemeFormat::Dtcg if a.design_md.is_some() || a.tokens_css.is_some() => {
            return Err(SurfaceError::invalid_argument(
                "`design_md` and `tokens_css` go with `format: \"design_md\"`".to_owned(),
            ));
        }
        _ => {}
    }
    if a.action.is_some() && (a.token.is_some() || a.value.is_some() || a.variant.is_some()) {
        return Err(SurfaceError::invalid_argument(
            "`action` is a call of its own: no `token`, `value` or `variant` with it".to_owned(),
        ));
    }
    let mut studio = lock(studio);
    let doc = a.doc.clone().or_else(|| {
        crate::preview::lock(&studio.previews)
            .open
            .as_ref()
            .map(|o| o.doc.clone())
    });
    let file = running_theme_file(studio.session.store(), doc.as_deref().unwrap_or(""));
    if let Some(action) = a.action {
        return match (action, format) {
            (ThemeAction::Export, ThemeFormat::DesignMd) => {
                theme_export(ctx, &mut studio, &file, a)
            }
            (ThemeAction::Import, ThemeFormat::DesignMd) => {
                theme_import(ctx, &mut studio, &file, a)
            }
            (ThemeAction::Export, ThemeFormat::Dtcg) => {
                theme_export_tokens(ctx, &mut studio, &file, a)
            }
            (ThemeAction::Import, ThemeFormat::Dtcg) => {
                theme_import_tokens(ctx, &mut studio, &file, a)
            }
        };
    }
    let Some(value) = a.value else {
        let read = studio
            .session
            .tokens(&file, a.token.as_deref())
            .map_err(error)?;
        // Every role in full is some 26 KB, mostly the module's colours an
        // agent can ask for one at a time.
        let names = (a.token.is_none() && !a.verbose)
            .then(|| read.tokens.iter().map(|t| t.token.clone()).collect());
        return Ok(ThemeOut {
            file: read.file,
            generation: read.generation,
            exists: Some(read.exists),
            problem: read.problem,
            tokens: Some(
                read.tokens
                    .into_iter()
                    .filter(|t| names.is_none() || t.theme.is_some())
                    .map(|t| TokenOut {
                        token: t.token,
                        kind: t.kind,
                        module: t.module,
                        theme: t.theme,
                    })
                    .collect(),
            ),
            roles: names,
            doc: None,
            changes: None,
            history: None,
            text: None,
            unchanged: None,
            design_md: None,
            tokens_css: None,
            tokens_json: None,
            files: None,
            dir: None,
            written: None,
            imported: None,
            unmapped: None,
        });
    };
    let token = a.token.ok_or_else(|| {
        SurfaceError::new(
            ErrorCode::InvalidArgument,
            "a `value` needs the `token` it is for",
        )
    })?;
    let outcome = studio
        .session
        .set_token(
            &file,
            a.generation,
            &token,
            a.variant.map(Variant::name),
            value.as_ref(),
            a.dry_run,
        )
        .map_err(error)?;
    let edit = EditOut::from(outcome);
    Ok(ThemeOut {
        file: edit.doc.clone(),
        generation: edit.generation,
        exists: None,
        problem: None,
        tokens: None,
        roles: None,
        doc: Some(edit.doc),
        changes: Some(edit.changes),
        history: edit.history,
        text: edit.text,
        unchanged: Some(edit.unchanged),
        design_md: None,
        tokens_css: None,
        tokens_json: None,
        files: None,
        dir: None,
        written: None,
        imported: None,
        unmapped: None,
    })
}

fn found(doc: &str, handle: String, node: &Node) -> Found {
    Found {
        doc: doc.to_owned(),
        node: handle,
        path: node.path.to_string(),
        ty: node.ty.clone(),
        id: node.id.clone(),
    }
}

fn info(studio: &Studio) -> ProjectInfo {
    let documents = crate::harness::documents(&studio.session);
    // Opening a project is not refused for a sidecar: it lists no targets,
    // which every tool that takes one would refuse, and says why.
    let (targets, breakpoints_unreadable) = match studio.session.breakpoints() {
        Ok(targets) => (
            targets
                .iter()
                .map(|t| TargetInfo {
                    name: t.name.clone(),
                    from: t.from,
                    width: t.width,
                    height: t.height,
                })
                .collect(),
            None,
        ),
        Err(e) => (Vec::new(), Some(e.to_string())),
    };
    ProjectInfo {
        project: studio.project().to_owned(),
        left_out: studio_core::files::left_out(&documents),
        documents,
        files: None,
        more: false,
        file: None,
        saved: None,
        unsaved: files::unsaved(&studio.files),
        recent: studio.recent(),
        assets: None,
        asset: None,
        removed: None,
        targets,
        breakpoints_unreadable,
    }
}

fn project_open(
    studio: &mut Studio,
    ctx: &CallCtx,
    a: ProjectOpenArgs,
) -> Result<ProjectInfo, SurfaceError> {
    if a.asset.is_some() && a.files.is_some() {
        return Err(SurfaceError::invalid_argument(
            "`asset` and `files` are one call each".to_owned(),
        ));
    }
    let action = match a.asset {
        Some(action) => Some(action),
        None if a.files.is_none() && (a.file.is_some() || a.data.is_some() || a.name.is_some()) => {
            return Err(SurfaceError::invalid_argument(
                "`file`, `data` and `name` go with `asset` or `files`".to_owned(),
            ));
        }
        None => None,
    };
    // Opening a folder replaces the session, ends its previews and is
    // remembered: one call of its own, so nothing after it can fail it
    // halfway.
    if a.folder.is_some() && (a.path.is_some() || a.files.is_some() || action.is_some()) {
        return Err(SurfaceError::invalid_argument(
            "`folder` is a call of its own: no `path`, `files` or `asset` with it".to_owned(),
        ));
    }
    if a.files.is_none() && (a.text.is_some() || a.to.is_some()) {
        return Err(SurfaceError::invalid_argument(
            "`text` and `to` go with `files`".to_owned(),
        ));
    }
    // Listing only reads; the registry checked `inspect`, the rest is
    // checked here, refused the way the registry does.
    let writes = matches!(action, Some(AssetAction::Import | AssetAction::Remove))
        || a.files.is_some_and(files::FilesAction::needs_fs)
        || a.folder.is_some();
    if writes && !ctx.caps.contains(Cap::Fs) {
        return Err(denied("project_open", Cap::Fs, ctx));
    }
    let force = a.force.unwrap_or(false);
    if a.path.is_some() || a.folder.is_some() {
        files::may_leave(&studio.files, force)?;
    }
    if let Some(folder) = a.folder {
        studio.open_folder(&folder)?;
    }
    if let Some(path) = a.path {
        studio.switch(&path)?;
    }
    let answer = match a.files {
        Some(action) => files::act(
            studio,
            action,
            &files::Asked {
                file: a.file.as_deref(),
                text: a.text.as_deref(),
                to: a.to.as_deref(),
                force,
            },
        )?,
        None => files::Answer::default(),
    };
    let mut out = ProjectInfo {
        documents: Vec::new(),
        files: answer.files,
        more: answer.more,
        file: answer.file,
        saved: answer.saved,
        ..info(studio)
    };
    // Where else on the machine the person works is not the project's: only
    // a caller that may open those folders is told them.
    if !ctx.caps.contains(Cap::Fs) {
        out.recent.clear();
    }
    match action {
        Some(AssetAction::List) => out.assets = Some(assets::list(studio.session.store())),
        Some(AssetAction::Import) => {
            out.asset = Some(assets::import(
                studio,
                a.file.as_deref(),
                a.data.as_deref(),
                a.name.as_deref(),
            )?);
        }
        Some(AssetAction::Remove) => {
            let name = a.name.ok_or_else(|| {
                SurfaceError::invalid_argument("`remove` needs `name`".to_owned())
            })?;
            out.removed = Some(assets::remove(studio, &name)?);
        }
        None => {}
    }
    out.documents = crate::harness::documents(&studio.session);
    out.left_out = studio_core::files::left_out(&out.documents);
    Ok(out)
}

pub(crate) const MUTATE: ToolAnnotations = ToolAnnotations {
    read_only: false,
    destructive: false,
    idempotent: false,
    open_world: false,
};

const DESTRUCTIVE: ToolAnnotations = ToolAnnotations {
    destructive: true,
    ..MUTATE
};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct BlocksArgs {
    /// Only this module's blocks (`App.Media`).
    module: Option<String>,
    /// Also list `types`: toolkit types it can place.
    doc: Option<String>,
    /// Only blocks and types whose name holds this (any case).
    search: Option<String>,
    /// The last page's `next`.
    cursor: Option<String>,
}

#[derive(Serialize, JsonSchema)]
struct BlocksOut {
    /// By module, then name: `module`, `name`, `version`, `origin`,
    /// `category`?, `summary`?, and `state`, `inputs`, `actions`, `events`,
    /// `slots` as `ljos_blocks` writes them. A starter section the project
    /// has not placed yet has `starter: true` and the origin
    /// `{kind: "starter", file}`, the file it will be written to.
    blocks: Vec<serde_json::Value>,
    /// The toolkit types `doc` can place, by module.
    types: Vec<crate::toolkit::Group>,
    /// Declarations that could not be read: `file`, `line`?, `message`.
    errors: Vec<serde_json::Value>,
    next: Option<String>,
}

const BLOCKS_PAGE: usize = 50;

/// `imports` with the one that has `text`'s root type first: the import an
/// insert may write the root under (`C.Button` where the file imports
/// `QtQuick.Controls as C`). A root type known to come from none of them,
/// say `RowLayout` among `["QtQuick.Controls", "QtQuick.Layouts"]` but not
/// `Item`, is written under none, so the first is `None`. Of a type nothing
/// here knows, the first named stays first.
fn root_module_first(text: &str, imports: Vec<String>) -> Vec<Option<String>> {
    let root = studio_core::outline::outline(text)
        .and_then(|nodes| nodes.into_iter().next())
        .map(|node| node.ty)
        .filter(|ty| !ty.contains('.'));
    let Some(root) = root else {
        return imports.into_iter().map(Some).collect();
    };
    let has_root = |uri: &str| {
        crate::signals::measured_in(&root).any(|had| had == uri)
            || crate::toolkit::names(uri).is_some_and(|names| names.contains(&root))
    };
    let known = crate::signals::measured_in(&root).next().is_some()
        || crate::toolkit::ALWAYS
            .iter()
            .chain(&crate::toolkit::ALWAYS_LJOS)
            .any(|uri| crate::toolkit::names(uri).is_some_and(|n| n.contains(&root)));
    let mut out: Vec<Option<String>> = imports.into_iter().map(Some).collect();
    match out
        .iter()
        .position(|uri| uri.as_deref().is_some_and(has_root))
    {
        Some(at) => out[..=at].rotate_right(1),
        None if known && !out.is_empty() => out.insert(0, None),
        None => {}
    }
    out
}

/// What `node_insert` inserts and imports: its own `text` and `import`, or
/// a block's.
fn insert_text(
    studio: &Mutex<Studio>,
    a: &mut InsertArgs,
) -> Result<(String, Vec<String>), SurfaceError> {
    let Some(qualified) = &a.block else {
        let text = a.text.clone().ok_or_else(|| {
            SurfaceError::invalid_argument("give the object's `text`, or a `block`")
        })?;
        return Ok((text, a.import.take().map(Modules::list).unwrap_or_default()));
    };
    if a.import.is_some() {
        return Err(SurfaceError::invalid_argument(
            "a block brings its own import; leave `import` out",
        ));
    }
    let registry = blocks::registry(lock(studio).session.store());
    let (module, name) = match blocks::find(&registry, qualified) {
        Some(block) => (block.module.clone(), block.name.clone()),
        // A starter the project has no block of yet: it is checked here,
        // and written only once the rest of the insert is known to be fine.
        None => match crate::starters::find(qualified) {
            Some(starter) => (crate::starters::MODULE.to_owned(), starter.decl.name),
            None => {
                return Err(SurfaceError::not_found(format!(
                    "no block `{qualified}`; `blocks_list` lists them"
                ))
                .with_details(json!({ "kind": "no_block" })));
            }
        },
    };
    let text = match &a.text {
        None => format!("{name} {{}}"),
        Some(text) => {
            let ty = text
                .trim_start()
                .split(|c: char| c == '{' || c.is_whitespace())
                .next();
            if ty != Some(name.as_str()) {
                return Err(SurfaceError::invalid_argument(format!(
                    "`text` must be a `{name}` to insert the block `{qualified}`"
                )));
            }
            text.clone()
        }
    };
    Ok((text, vec![module]))
}

/// The starter `a.block` names when the project has no block of that name:
/// it is written into the project before the insert, so the insert's checks
/// read it as any other block of the project.
fn starter_to_bring(studio: &Mutex<Studio>, a: &InsertArgs) -> Option<crate::starters::Starter> {
    let qualified = a.block.as_deref()?;
    let registry = blocks::registry(lock(studio).session.store());
    blocks::find(&registry, qualified)
        .is_none()
        .then(|| crate::starters::find(qualified))
        .flatten()
}

/// Writes `starter` into the project: its file and its `qmldir` line, an
/// undo step of its own. Returns that step's history entry, which
/// [`take_back_starter`] takes back by.
fn bring_starter(
    studio: &Mutex<Studio>,
    starter: &crate::starters::Starter,
) -> Result<Option<u64>, SurfaceError> {
    let mut s = lock(studio);
    let outcome = crate::starters::bring(&mut s.session, starter, false).map_err(|e| match e {
        crate::starters::Refused::Module(message) => SurfaceError::invalid_argument(message)
            .with_details(json!({ "kind": "starter_module" })),
        crate::starters::Refused::Core(e) => error(e),
    })?;
    Ok(outcome.history)
}

/// Takes back the starter [`bring_starter`] wrote as the history entry
/// `created`, when the insert it was written for was refused: a refused
/// insert leaves the project as it was. Only while that entry is still the
/// newest: the lock is let go between the two, so another writer may have
/// undone it and made a block of their own at the same path, and theirs is
/// never what goes. Whether it was taken back.
fn take_back_starter(studio: &Mutex<Studio>, created: Option<u64>) -> bool {
    let Some(created) = created else {
        return false;
    };
    let mut s = lock(studio);
    if s.session.history().0.last().map(|e| e.id) != Some(created) {
        return false;
    }
    // The insert's refusal is what the caller hears; a failed take-back
    // leaves the file, which undo can still take.
    s.session.undo_newest().is_ok()
}

fn literal(value: LiteralArg) -> Literal {
    match value {
        LiteralArg::Bool(b) => Literal::Bool(b),
        LiteralArg::Number(n) => Literal::Number(n.to_string()),
        LiteralArg::String(s) => Literal::String(s),
    }
}

/// The id of the object a write put, by its handle; none for a dry run,
/// which put nothing a handle names.
fn inserted_id(studio: &Mutex<Studio>, doc: &str, node: Option<&str>) -> Option<String> {
    let address = Address::Node(node?.to_owned());
    lock(studio).session.resolve(doc, &address).ok()?.1.id
}

/// The id of the object `address` names: states name objects by id.
fn id_of(studio: &Mutex<Studio>, doc: &str, address: &Address) -> Result<String, SurfaceError> {
    let (handle, node) = lock(studio).session.resolve(doc, address).map_err(error)?;
    node.id.ok_or_else(|| {
        error(studio_core::Error::NoId(format!(
            "{handle} (`{}`)",
            node.ty
        )))
    })
}

/// The root of `doc` by its handle, for an edit that leaves its object
/// out: by path it would need the generation the path was read at, which
/// a call that names no object has no reason to give.
fn root(studio: &mut Studio, doc: &str) -> Result<Address, SurfaceError> {
    let (handle, _) = studio
        .session
        .resolve(doc, &Address::Path("root".to_owned()))
        .map_err(error)?;
    Ok(Address::Node(handle))
}

/// Whether the document `doc` is a file of Ljós's API (`.ljos`).
fn is_ljos(doc: &str) -> bool {
    studio_core::files::Dialect::of(doc) == Some(studio_core::files::Dialect::Ljos)
}

/// A `JsonListModel` document `doc` reading the project's JSON file `data`,
/// which must be an array of records: what a list of it shows is then
/// what the file says, whatever saves it.
fn json_model(doc: &str, data: &str, json: &str) -> Result<String, SurfaceError> {
    studio_core::models::records(json).map_err(|e| {
        SurfaceError::invalid_argument(format!("`{data}` is not an array of records: {e}"))
            .with_details(serde_json::json!({ "kind": "not_a_list" }))
    })?;
    let source = Literal::String(studio_core::models::relative_url(doc, data)).to_qml();
    // Resolved against this file whoever makes the model: a relative
    // `source` is the file's, and saying so keeps it so when the model is
    // made by a document elsewhere. A `.ljos` file has no `Qt` global, and
    // says it with `Ljos.Core`'s `url` (ljos-ui's docs/DIALECT.md §4.3.1).
    Ok(if is_ljos(doc) {
        format!(
            "import Ljos.Core\nimport Ljos.Models\n\nJsonListModel {{\n    source: url({source})\n}}\n"
        )
    } else {
        format!(
            "import Ljos.Models\n\nJsonListModel {{\n    source: Qt.resolvedUrl({source})\n}}\n"
        )
    })
}

/// A `ListModel` document `doc` holding `json` (the file `path`)'s records,
/// each a `ListElement` whose roles are the record's keys in the order
/// written. A `.ljos` document has its models from `Ljos.Models`, which
/// holds them in Ljós's API (ljos-ui's docs/DIALECT.md §4.1).
fn list_model(doc: &str, path: &str, json: &str) -> Result<String, SurfaceError> {
    let refuse = |kind: &str, why: String| {
        SurfaceError::invalid_argument(format!("`{path}` {why}"))
            .with_details(serde_json::json!({ "kind": kind }))
    };
    let records = studio_core::models::records(json)
        .map_err(|e| refuse("not_a_list", format!("is not an array of records: {e}")))?;
    let module = if is_ljos(doc) {
        "Ljos.Models"
    } else {
        "QtQuick"
    };
    let mut out = format!("import {module}\n\nListModel {{\n");
    if records.is_empty() {
        out.push_str("}\n");
        return Ok(out);
    }
    for record in &records {
        out.push_str("    ListElement {\n");
        for (n, (role, value)) in record.0.iter().enumerate() {
            let first_lower = role.chars().next().is_some_and(|c| c.is_ascii_lowercase());
            if !first_lower || !role.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                return Err(refuse(
                    "not_a_role",
                    format!("has the key `{role}`; a role is a name starting lowercase"),
                ));
            }
            // Written `id: …`, QML reads it as the element's id, not a role.
            if role == "id" {
                return Err(refuse(
                    "not_a_role",
                    "has the key `id`, which QML reads as an object's id; name the role \
                     otherwise (`key`, `uid`)"
                        .to_owned(),
                ));
            }
            // QML refuses a property set twice in one object.
            if record.0[..n].iter().any(|(r, _)| r == role) {
                return Err(refuse(
                    "repeated_role",
                    format!("has the key `{role}` twice in one record"),
                ));
            }
            let literal = match value {
                serde_json::Value::String(s) => Literal::String(s.clone()),
                serde_json::Value::Number(n) => Literal::Number(n.to_string()),
                serde_json::Value::Bool(b) => Literal::Bool(*b),
                _ => {
                    return Err(refuse(
                        "not_flat",
                        format!("has `{role}: {value}`; a row holds strings, numbers and booleans"),
                    ));
                }
            };
            out.push_str(&format!("        {role}: {}\n", literal.to_qml()));
        }
        out.push_str("    }\n");
    }
    out.push_str("}\n");
    Ok(out)
}

/// Refuses a handler of a signal the trigger's type does not have, naming
/// those it has. One whose type is described nowhere is written as asked:
/// what it has is not known here, and Ljós says so when it compiles.
fn has_signal(
    studio: &Mutex<Studio>,
    doc: &str,
    trigger: &Address,
    signal: &str,
) -> Result<(), SurfaceError> {
    // What is not a name is no signal of any type: the edit refuses it as
    // such.
    if !studio_core::flows::is_identifier(signal) {
        return Ok(());
    }
    let mut studio = lock(studio);
    // An object that is gone is the edit's to answer for: it can say which
    // writer took it out.
    let Ok((handle, node)) = studio.session.resolve(doc, trigger) else {
        return Ok(());
    };
    let source = studio.session.text(doc).map_err(error)?.0.to_owned();
    let Some(signals) = crate::signals::of(studio.session.store(), doc, &source, &node) else {
        return Ok(());
    };
    if signals.iter().any(|s| s.name == signal) {
        return Ok(());
    }
    let offered: Vec<&str> = signals
        .iter()
        .filter(|s| !s.change)
        .map(|s| s.name.as_str())
        .collect();
    let has = if offered.is_empty() {
        "none but its properties' change signals".to_owned()
    } else {
        format!("{} and its properties' change signals", offered.join(", "))
    };
    Err(SurfaceError::new(
        ErrorCode::NotFound,
        format!(
            "{handle} (`{}`) has no signal `{signal}`; it has {has}",
            node.ty
        ),
    )
    .with_details(json!({
        "kind": "no_signal",
        "signal": signal,
        "type": node.ty,
        "signals": offered,
    })))
}

/// Moves or adds the project target `breakpoint` to start at `bound`. The
/// answer is the call's document's edit; any other document whose
/// breakpoint states followed has its own history entry.
fn bound(studio: &Mutex<Studio>, a: StateEditArgs) -> Result<EditOut, SurfaceError> {
    let name = a.breakpoint.ok_or_else(|| needs("breakpoint", "bound"))?;
    let from = a.bound.ok_or_else(|| needs("bound", "bound"))?;
    if a.when.is_some() || a.state.is_some() {
        return Err(SurfaceError::invalid_argument(
            "`bound` moves a target for every state written for it: give `breakpoint` and `bound` only",
        ));
    }
    let mut studio = lock(studio);
    let doc = studio.session.canonical(&a.doc).map_err(error)?;
    let generation = studio.session.generation(&doc).map_err(error)?;
    let (_, outcomes) = studio
        .session
        .set_bound(&name, from, a.dry_run)
        .map_err(error)?;
    // The canvas's frames are the targets: a bound that changed no document
    // writes only the sidecar, which no document's write tells of.
    if !a.dry_run {
        studio.watchers.tell();
    }
    Ok(outcomes
        .into_iter()
        .find(|o| o.doc == doc)
        .unwrap_or(Outcome {
            doc,
            generation,
            changes: Vec::new(),
            history: None,
            node: None,
            text: None,
            unchanged: true,
            rebased: None,
        })
        .into())
}

fn needs(field: &str, action: &str) -> SurfaceError {
    SurfaceError::invalid_argument(format!("`{action}` needs `{field}`"))
}

/// The edit a `state_edit` call asks for, with a breakpoint turned into the
/// condition it stands for.
fn state_op(studio: &Mutex<Studio>, a: StateEditArgs) -> Result<Op, SurfaceError> {
    match a.action {
        StateAction::Interaction => {
            let trigger = a.trigger.ok_or_else(|| needs("trigger", "interaction"))?;
            let goal = match (a.state, a.open) {
                (Some(_), Some(_)) => {
                    return Err(SurfaceError::invalid_argument(
                        "give `state` or `open`, not both",
                    ));
                }
                (Some(state), None) => Goal::State {
                    owner: a.node,
                    state,
                },
                (None, Some(doc)) => Goal::Open {
                    navigator: a
                        .navigator
                        .ok_or_else(|| needs("navigator", "interaction"))?,
                    doc,
                },
                (None, None) => return Err(needs("state` or `open", "interaction")),
            };
            if let Some(signal) = &a.signal {
                has_signal(studio, &a.doc, &trigger, signal)?;
            }
            return Ok(Op::Interaction {
                trigger,
                signal: a.signal,
                goal,
            });
        }
        StateAction::RemoveInteraction => {
            return Ok(Op::RemoveInteraction {
                trigger: a
                    .trigger
                    .ok_or_else(|| needs("trigger", "remove_interaction"))?,
                signal: a.signal,
            });
        }
        _ => {}
    }
    let node = match a.node {
        Some(node) => node,
        None => root(&mut lock(studio), &a.doc)?,
    };
    let state = |action: &str| a.state.clone().ok_or_else(|| needs("state", action));
    let when = match (a.when, a.breakpoint) {
        (Some(_), Some(_)) => {
            return Err(SurfaceError::invalid_argument(
                "give `when` or `breakpoint`, not both",
            ));
        }
        (when, None) => when,
        (None, Some(target)) => {
            // Named first: an unknown target is refused with the project's
            // listed, whatever the root is. One read names it and bounds
            // it: a name only a second read had would make no bound, and
            // no `when` is a `when` taken away.
            let targets = lock(studio).session.breakpoints().map_err(error)?;
            let no_target = || {
                error(studio_core::Error::NoTarget {
                    name: target.clone(),
                    names: targets.names(),
                })
            };
            if targets.get(&target).is_none() {
                return Err(no_target());
            }
            // The bound compares the root's width: the window a breakpoint
            // is about, not the object the state belongs to.
            let root = id_of(studio, &a.doc, &Address::Path("root".to_owned()))?;
            Some(targets.condition(&target, &root).ok_or_else(no_target)?)
        }
    };
    let edit = match a.action {
        StateAction::Add => StateEdit::Add {
            name: state("add")?,
            when,
        },
        StateAction::Rename => StateEdit::Rename {
            name: state("rename")?,
            to: a.new_name.ok_or_else(|| needs("new_name", "rename"))?,
        },
        StateAction::Remove => StateEdit::Remove {
            name: state("remove")?,
        },
        StateAction::When => StateEdit::When {
            name: state("when")?,
            when,
        },
        StateAction::Change => {
            let target = a.target.ok_or_else(|| needs("target", "change"))?;
            if let Some(name) = &a.name {
                let mut held = lock(studio);
                if let Ok((_, object)) = held.session.resolve(&a.doc, &target) {
                    crate::loads::check_member(&mut held, &a.doc, &object, name)?;
                }
            }
            let value = match (a.value, a.binding) {
                (Some(_), Some(_)) => {
                    return Err(SurfaceError::invalid_argument(
                        "give `value` or `binding`, not both",
                    ));
                }
                (Some(v), None) => Some(literal(v).to_qml()),
                (None, binding) => binding,
            };
            StateEdit::Change {
                name: state("change")?,
                target: id_of(studio, &a.doc, &target)?,
                property: a.name.ok_or_else(|| needs("name", "change"))?,
                value,
            }
        }
        StateAction::AddTransition => StateEdit::AddTransition {
            from: a.from.unwrap_or_else(|| "*".to_owned()),
            to: a.to.unwrap_or_else(|| "*".to_owned()),
            animations: a
                .animations
                .ok_or_else(|| needs("animations", "add_transition"))?,
        },
        StateAction::RemoveTransition => StateEdit::RemoveTransition {
            from: a.from.unwrap_or_else(|| "*".to_owned()),
            to: a.to.unwrap_or_else(|| "*".to_owned()),
        },
        StateAction::Interaction | StateAction::RemoveInteraction | StateAction::Bound => {
            unreachable!("handled above")
        }
    };
    Ok(Op::State { node, edit })
}

/// The edit a `slot_contribute` call asks for.
fn contribute_op(studio: &Mutex<Studio>, a: &ContributeArgs) -> Result<Op, SurfaceError> {
    if let Some(node) = &a.remove {
        if a.slot.is_some() || a.text.is_some() || a.block.is_some() {
            return Err(SurfaceError::invalid_argument(
                "`remove` takes a contribution out; leave `slot`, `text` and `block` out",
            ));
        }
        return Ok(Op::RemoveContribution { node: node.clone() });
    }
    let slot = a
        .slot
        .clone()
        .ok_or_else(|| SurfaceError::invalid_argument("give the `slot`, or `remove`"))?;
    let mut studio = lock(studio);
    let registry = blocks::registry(studio.session.store());
    // Slot names are global (ADR 0003): any block that offers one makes a
    // contribution to it meaningful.
    if !registry
        .blocks()
        .any(|b| b.slots.iter().any(|s| s.name == slot))
    {
        return Err(SurfaceError::not_found(format!(
            "no block offers a slot `{slot}`; `blocks_list` lists them, and `node_insert` with \
             `slot` declares one in a block"
        ))
        .with_details(json!({ "kind": "no_slot" })));
    }
    let (delegate, imports) = delegate_of(&mut studio, &registry, a)?;
    let (text, _) = studio.session.text(&a.doc).map_err(error)?;
    let unit = studio_core::states::unit(text);
    let text = studio_core::slots::contribution(&slot, a.mode, a.order, &delegate, &unit)
        .map_err(error)?;
    Ok(Op::Contribute {
        parent: match a.parent.clone() {
            Some(parent) => parent,
            None => root(&mut studio, &a.doc)?,
        },
        slot,
        text,
        imports,
    })
}

/// Words a type's name can lower to that an `id` cannot be.
const NOT_IDS: &[&str] = &[
    "alias",
    "as",
    "await",
    "break",
    "case",
    "catch",
    "class",
    "component",
    "const",
    "continue",
    "debugger",
    "default",
    "delete",
    "do",
    "else",
    "enum",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "function",
    "id",
    "if",
    "implements",
    "import",
    "in",
    "instanceof",
    "interface",
    "let",
    "new",
    "null",
    "on",
    "package",
    "parent",
    "private",
    "property",
    "protected",
    "public",
    "readonly",
    "required",
    "return",
    "signal",
    "static",
    "super",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "typeof",
    "var",
    "void",
    "while",
    "with",
    "yield",
];

/// A shell of the block `qualified` at `doc`: an instance of it giving each
/// of its slots a `Contribution` that replaces what the block shows, for a
/// designer to restyle. The block's first string property is shown on it,
/// so the skin is seen to be the block's.
fn shell_text(studio: &Studio, doc: &str, qualified: &str) -> Result<String, SurfaceError> {
    let registry = blocks::registry(studio.session.store());
    let Some(block) = blocks::find(&registry, qualified) else {
        return Err(SurfaceError::not_found(format!(
            "no block `{qualified}`; `blocks_list` lists them"
        ))
        .with_details(json!({ "kind": "no_block" })));
    };
    if block.slots.is_empty() {
        return Err(SurfaceError::new(
            ErrorCode::NotActionable,
            format!(
                "`{qualified}` has no slots, so a shell has nothing to skin: declare one with \
                 `node_insert` and `slot` in its file"
            ),
        )
        .with_details(json!({ "kind": "no_slots" })));
    }
    let doc_dir = doc.rsplit_once('/').map_or("", |(dir, _)| dir);
    let block_dir = match &block.origin {
        ljos_blocks::Origin::Qml { file } => file.rsplit_once('/').map_or("", |(dir, _)| dir),
        ljos_blocks::Origin::Rust => "",
    };
    let beside = matches!(block.origin, ljos_blocks::Origin::Qml { .. }) && doc_dir == block_dir;
    // A `.ljos` shell is in Ljós's API: its items are `Ljos.Ui`'s, whose
    // `Rectangle` names its colour `fill`, and `Component` is `Ljos.Core`'s
    // (ljos-ui's docs/DIALECT.md §4.1, §4.2).
    let ljos = is_ljos(doc);
    let (mut out, fill) = if ljos {
        (
            String::from("import Ljos.Ui\nimport Ljos.Core\nimport Ljos.Blocks\n"),
            "fill",
        )
    } else {
        (
            String::from("import QtQuick\nimport Ljos.Blocks\n"),
            "color",
        )
    };
    if !beside {
        out.push_str(&format!("import {}\n", block.module));
    }
    let id = {
        let mut name = block.name.clone();
        if let Some(first) = name.get(..1) {
            let lower = first.to_lowercase();
            name.replace_range(..1, &lower);
        }
        // `Switch` lowered is a keyword, and `Component` a word of QML's.
        if NOT_IDS.contains(&name.as_str()) {
            name.push_str("Block");
        }
        name
    };
    let shown = block
        .state
        .iter()
        .chain(&block.inputs)
        .find(|p| p.ty == "string")
        .map(|p| p.name.clone());
    out.push_str(&format!("\n{} {{\n    id: {id}\n", block.name));
    // An instance whose required properties are not set is not made. A
    // slot is set below, by its skin: QML refuses a property set twice.
    if let ljos_blocks::Origin::Qml { file } = &block.origin {
        for (property, value) in crate::harness::required_sets(studio.session.store(), file, doc)
            .into_iter()
            .filter(|(property, _)| !block.slots.iter().any(|slot| slot.name == *property))
        {
            out.push_str(&format!("    {property}: {value}\n"));
        }
    }
    for slot in &block.slots {
        out.push_str(&format!(
            "    {}: Contribution {{\n        mode: Contribution.Replace\n        delegate: Component {{\n            Rectangle {{\n                implicitWidth: 160\n                implicitHeight: 48\n                radius: 8\n                {fill}: \"#e8e8ec\"\n",
            slot.name
        ));
        if let Some(shown) = &shown {
            out.push_str(&format!(
                "                Text {{\n                    anchors.centerIn: parent\n                    text: {id}.{shown}\n                }}\n"
            ));
        }
        out.push_str("            }\n        }\n    }\n");
    }
    out.push_str("}\n");
    Ok(out)
}

/// What a contribution shows, as QML, and the modules that needs: its own
/// `text`, or a block's bare instance.
fn delegate_of(
    studio: &mut Studio,
    registry: &ljos_blocks::BlockRegistry,
    a: &ContributeArgs,
) -> Result<(String, Vec<String>), SurfaceError> {
    let mut imports = vec![blocks::RUNTIME.to_owned()];
    let delegate = match (&a.text, &a.block) {
        (Some(_), Some(_)) => {
            return Err(SurfaceError::invalid_argument(
                "give the delegate's `text` or a `block`, not both",
            ));
        }
        (None, None) => {
            return Err(SurfaceError::invalid_argument(
                "give the delegate's `text` or a `block`",
            ));
        }
        (Some(text), None) => {
            let source = studio.session.text(&a.doc).map_err(error)?.0.to_owned();
            crate::loads::check_text(studio.session.store(), &a.doc, &source, text, &[])?;
            text.clone()
        }
        (None, Some(qualified)) => {
            let Some(block) = blocks::find(registry, qualified) else {
                return Err(SurfaceError::not_found(format!(
                    "no block `{qualified}`; `blocks_list` lists them"
                ))
                .with_details(json!({ "kind": "no_block" })));
            };
            imports.push(block.module.clone());
            format!("{} {{}}", block.name)
        }
    };
    Ok((delegate, imports))
}

/// `slot_contribute` with `node`: the instance's own slot property is set
/// to a `Contribution` that names no slot, so it skins that instance alone.
fn contribute_own(studio: &Mutex<Studio>, a: &ContributeArgs) -> Result<EditOut, SurfaceError> {
    let Some(node) = &a.node else {
        unreachable!("called with a node");
    };
    if a.parent.is_some() || a.remove.is_some() {
        return Err(SurfaceError::invalid_argument(
            "`node` sets an instance's own slot; leave `parent` and `remove` out",
        ));
    }
    let slot = a
        .slot
        .clone()
        .ok_or_else(|| SurfaceError::invalid_argument("give the instance's `slot`"))?;
    let mut studio = lock(studio);
    // The slot is judged on the object the caller read, so a path is
    // followed only at the generation it was read at.
    let (handle, instance) = studio
        .session
        .resolve_at(&a.doc, a.generation, node)
        .map_err(error)?;
    let registry = blocks::registry(studio.session.store());
    let ty = instance.ty.rsplit('.').next().unwrap_or(&instance.ty);
    let offered: Vec<String> = registry
        .blocks()
        .filter(|b| b.name == ty)
        .flat_map(|b| b.slots.iter().map(|s| s.name.clone()))
        .collect();
    if !offered.contains(&slot) {
        let message = if offered.is_empty() {
            format!(
                "{handle} (`{}`) is no block with slots; `blocks_list` lists them",
                instance.ty
            )
        } else {
            format!(
                "{handle} (`{}`) has no slot `{slot}`; it has {}",
                instance.ty,
                offered
                    .iter()
                    .map(|s| format!("`{s}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        return Err(SurfaceError::not_found(message)
            .with_details(json!({ "kind": "no_slot", "slots": offered })));
    }
    let (delegate, imports) = delegate_of(&mut studio, &registry, a)?;
    let (text, _) = studio.session.text(&a.doc).map_err(error)?;
    let unit = studio_core::states::unit(text);
    let value = studio_core::slots::own(a.mode, a.order, &delegate, &unit).map_err(error)?;
    // The caller's own address, so the edit checks it against its
    // generation as any other edit does.
    let mut ops = vec![Op::SetBinding {
        node: node.clone(),
        name: slot,
        value,
    }];
    ops.extend(imports.into_iter().map(|module| Op::Import { module }));
    let (outcome, _) = studio
        .session
        .edit_many(&a.doc, a.generation, &ops, "contribute", a.dry_run)
        .map_err(error)?;
    Ok(outcome.into())
}

/// `node_insert` with `replace`: one member rewritten where it is.
fn replace_member(
    studio: &Mutex<Studio>,
    a: &InsertArgs,
    name: &str,
) -> Result<EditOut, SurfaceError> {
    if a.block.is_some() || a.slot.is_some() || a.import.is_some() || a.index.is_some() {
        return Err(SurfaceError::invalid_argument(
            "`replace` rewrites a member as `text`; leave `block`, `slot`, `import` and `index` out",
        ));
    }
    not_an_id(name)?;
    let text = a.text.clone().ok_or_else(|| {
        SurfaceError::invalid_argument("give the member's new `text`, as it is written")
    })?;
    let op = Op::ReplaceMember {
        node: a.parent.clone(),
        name: name.to_owned(),
        text: Some(text),
    };
    edit(studio, &a.doc, a.generation, &op, a.dry_run)
}

/// `node_insert` with `slot`: a `Slot` in `parent` that shows what is
/// contributed to the slot, and the root's `property list<Contribution>`
/// of that name it passes on, so an instance can skin itself. One edit.
fn declare_slot(studio: &Mutex<Studio>, a: &InsertArgs) -> Result<EditOut, SurfaceError> {
    let Some(name) = &a.slot else {
        unreachable!("called with a slot");
    };
    if a.block.is_some() || a.import.is_some() {
        return Err(SurfaceError::invalid_argument(
            "a slot imports `Ljos.Blocks` itself and shows `text` while nothing is contributed; \
             leave `block` and `import` out",
        ));
    }
    let starts_lower = name.chars().next().is_some_and(|c| c.is_ascii_lowercase());
    if !starts_lower || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err(SurfaceError::invalid_argument(format!(
            "`{name}` is not a property name: a slot is one, so it starts with a lowercase letter"
        )));
    }
    let mut studio = lock(studio);
    let doc = studio.session.canonical(&a.doc).map_err(error)?;
    let (root_handle, root_node) = studio
        .session
        .resolve(&doc, &Address::Path("root".to_owned()))
        .map_err(error)?;
    let source = studio.session.text(&doc).map_err(error)?.0.to_owned();
    let members = studio_core::outline::members(&source, root_node.start);
    let declared = members.iter().find(|m| m.name == *name);
    let reuse = match declared {
        Some(m) if m.ty.as_deref() == Some("list<Contribution>") => true,
        Some(m) => {
            return Err(SurfaceError::invalid_argument(format!(
                "the root already has a {} `{name}`; name the slot otherwise",
                match m.kind {
                    studio_core::MemberKind::Property => "property",
                    studio_core::MemberKind::Signal => "signal",
                    studio_core::MemberKind::Function => "function",
                    studio_core::MemberKind::Handler => "handler",
                }
            ))
            .with_details(json!({ "kind": "member_taken" })));
        }
        None if root_node.bindings.iter().any(|b| b.name == *name) => {
            return Err(SurfaceError::invalid_argument(format!(
                "the root already binds `{name}`; name the slot otherwise"
            ))
            .with_details(json!({ "kind": "member_taken" })));
        }
        None => false,
    };
    let (tree, _) = studio.session.tree(&doc).map_err(error)?;
    let ids: Vec<String> = tree.iter().filter_map(|(_, n)| n.id.clone()).collect();
    let mut ops = Vec::new();
    let root_id = match &root_node.id {
        Some(id) => id.clone(),
        None => {
            let id = std::iter::once("root".to_owned())
                .chain((1..).map(|n| format!("root{n}")))
                .find(|id| !ids.contains(id))
                .expect("an unused id");
            ops.push(Op::SetBinding {
                node: Address::Node(root_handle.clone()),
                name: "id".to_owned(),
                value: id.clone(),
            });
            id
        }
    };
    let unit = studio_core::states::unit(&source);
    let mut slot = format!(
        "Slot {{\n{unit}name: {}\n{unit}contributions: {root_id}.{name}\n",
        Literal::String(name.clone()).to_qml()
    );
    if let Some(text) = &a.text {
        crate::loads::check_text(studio.session.store(), &doc, &source, text, &[])?;
        for line in text.trim().lines() {
            if !line.trim().is_empty() {
                slot.push_str(&unit);
                slot.push_str(line);
            }
            slot.push('\n');
        }
    }
    slot.push('}');
    // The Slot first: the edit answers the handle of the first object it
    // put, and that is the one asked for.
    // `root` names the root in every generation, so it needs none.
    let parent = match &a.parent {
        Address::Path(p) if p == "root" => Address::Node(root_handle.clone()),
        other => other.clone(),
    };
    ops.push(Op::Insert {
        parent,
        index: a.index,
        text: slot,
        add_id: a.id.unwrap_or(true),
        import: Some(blocks::RUNTIME.to_owned()),
    });
    if !reuse {
        ops.push(Op::Insert {
            parent: Address::Node(root_handle),
            index: None,
            text: format!("property list<Contribution> {name}"),
            add_id: false,
            import: None,
        });
    }
    let (outcome, _) = studio
        .session
        .edit_many(&doc, a.generation, &ops, &format!("slot {name}"), a.dry_run)
        .map_err(error)?;
    Ok(outcome.into())
}

fn edit(
    studio: &Mutex<Studio>,
    doc: &str,
    generation: Option<u64>,
    op: &Op,
    dry_run: bool,
) -> Result<EditOut, SurfaceError> {
    let mut studio = lock(studio);
    studio
        .session
        .edit(doc, generation, op, dry_run)
        .map(EditOut::from)
        .map_err(error)
}

/// What names an object elsewhere has to follow its id, and a string written
/// as an id names nothing.
fn not_an_id(name: &str) -> Result<(), SurfaceError> {
    if name == "id" {
        return Err(SurfaceError::invalid_argument(
            "an id is changed by `node_arrange`'s `rename`, which takes what reads it along",
        ));
    }
    Ok(())
}

/// Sets a binding. A property the object declares with a value has its value
/// there: a binding beside it would set it twice, which the app refuses. An
/// alias has its target there, which stays.
fn set(
    studio: &Mutex<Studio>,
    doc: &str,
    generation: Option<u64>,
    op: &Op,
    dry_run: bool,
) -> Result<EditOut, SurfaceError> {
    let (node, name, value) = match op {
        Op::SetBinding { node, name, value } => (node, name, Some(value)),
        Op::RemoveBinding { node, name } => (node, name, None),
        _ => return edit(studio, doc, generation, op, dry_run),
    };
    let mut studio = lock(studio);
    // An address that names nothing is the edit's to refuse, as it refuses it.
    let object = studio
        .session
        .resolve(doc, node)
        .ok()
        .map(|(_, object)| object);
    if let (Some(_), Some(object)) = (&value, &object) {
        crate::loads::check_member(&mut studio, doc, object, name)?;
    }
    let declared = object
        .iter()
        .flat_map(|object| &object.bindings)
        .find(|b| b.declared && !b.alias && b.name == *name);
    let Some(declared) = declared else {
        return studio
            .session
            .edit(doc, generation, op, dry_run)
            .map(EditOut::from)
            .map_err(error);
    };
    // DECISION: refused, not replaced. It would throw away an object and its
    // members for a value, which `Component` and the like do not even take.
    if declared.holds_objects {
        return Err(SurfaceError::new(
            ErrorCode::NotActionable,
            format!("`{name}` holds an object: change it in the code"),
        )
        .with_details(json!({ "kind": "holds_objects" })));
    }
    // The edit would answer that there is no such binding, beside a row that
    // shows it. A declaration is not a binding to take away.
    let Some(value) = value else {
        return Err(SurfaceError::new(
            ErrorCode::NotActionable,
            format!("`{name}` is declared with this value: take it away in the code"),
        )
        .with_details(json!({ "kind": "declared" })));
    };
    // Whether the value can be written at all, and by this writer.
    studio
        .session
        .edit(doc, generation, op, true)
        .map_err(error)?;
    // The range is of the current text: an older generation has to read again.
    let current = studio.session.text(doc).map_err(error)?.1;
    let range = (generation.is_none_or(|g| g == current)).then_some(declared.start..declared.end);
    studio
        .session
        .replace_text(doc, generation, range, value, dry_run)
        .map(EditOut::from)
        .map_err(error)
}

pub(crate) fn registry(studio: &Arc<Mutex<Studio>>) -> ToolRegistry {
    let registry = crate::place_tools::add(edits(studio), studio);
    let registry = crate::preview_tools::add(registry, studio);
    crate::review::add(crate::export::add(registry, studio), studio)
}

/// The project and edit tools, in wire order.
fn edits(studio: &Arc<Mutex<Studio>>) -> ToolRegistry {
    let s = || studio.clone();
    ToolRegistry::new()
        .with(
            ToolDef::new::<ProjectOpenArgs>(
                "project_open",
                "Open a project below the workspace, or a `folder` the person chose (the workspace, a `recent` one, or one picked in the window), or describe the open one. Opening starts a new session: handles and history end. `asset`: pictures, fonts; `files`: other files.",
            )
            .answers::<ProjectInfo>()
            .requires(Cap::Inspect)
            // An asset's import or removal, and a file's save, write; a reader
            // is told by `fs`.
            .annotated(DESTRUCTIVE),
            typed({
                let studio = s();
                move |ctx: &CallCtx, a: ProjectOpenArgs| project_open(&mut lock(&studio), ctx, a)
            }),
        )
        .with(
            ToolDef::new::<TreeArgs>(
                "document_tree",
                "A document's objects in order: handle, path, type, id, bindings and members. Grouped properties (`font.bold`) are bindings.",
            )
            .answers::<Tree>()
            .requires(Cap::Inspect),
            typed({
                let studio = s();
                move |_, a: TreeArgs| {
                    let mut studio = lock(&studio);
                    let doc = studio.session.canonical(&a.doc).map_err(error)?;
                    let (tree, generation) = studio.session.tree(&doc).map_err(error)?;
                    let nodes = tree
                        .into_iter()
                        .map(|(node, n)| TreeNode {
                            node,
                            path: n.path.to_string(),
                            ty: n.ty,
                            id: n.id,
                            depth: n.depth,
                            line: n.line,
                            bindings: n
                                .bindings
                                .into_iter()
                                .map(|b| format!("{}: {}", b.name, b.value))
                                .collect(),
                            properties: n.properties,
                            signals: n.signals.iter().map(signal_text).collect(),
                            functions: n.functions,
                        })
                        .collect();
                    let limit = a.limit.unwrap_or(TREE_PAGE).clamp(1, TREE_PAGE);
                    let (nodes, next) = paginate(nodes, a.cursor.as_deref(), limit)?;
                    Ok(Tree {
                        doc,
                        generation,
                        nodes,
                        next,
                    })
                }
            }),
        )
        .with(
            ToolDef::new::<TextArgs>(
                "document_text",
                "A document's text or a byte range of it, with its generation and whether it parses.",
            )
            .answers::<Text>()
            .requires(Cap::Inspect),
            typed({
                let studio = s();
                move |_, a: TextArgs| {
                    let mut studio = lock(&studio);
                    let doc = studio.session.canonical(&a.doc).map_err(error)?;
                    let parses = studio.session.tree(&doc).is_ok();
                    let (text, generation) = studio.session.text(&doc).map_err(error)?;
                    let start = a.start.unwrap_or(0);
                    let end = a.end.unwrap_or(text.len());
                    let slice = text.get(start..end).ok_or_else(|| {
                        SurfaceError::invalid_argument(format!("{start}..{end} is not a range of the text"))
                    })?;
                    Ok(Text {
                        doc,
                        generation,
                        start,
                        end,
                        text: slice.to_owned(),
                        parses,
                    })
                }
            }),
        )
        .with(
            ToolDef::new::<NewArgs>(
                "document_new",
                "Create a QML document from `text`, a JSON file's records (`data`) or a block's `shell`. Refused if it exists or does not parse. Undo removes it.",
            )
            .answers::<EditOut>()
            .requires(Cap::Mutate)
            .annotated(MUTATE),
            typed({
                let studio = s();
                move |_, a: NewArgs| {
                    let mut studio = lock(&studio);
                    if a.shell.is_some() && (a.text.is_some() || a.data.is_some()) {
                        return Err(SurfaceError::invalid_argument(
                            "a shell is written from its block; leave `text` and `data` out",
                        ));
                    }
                    // The caller has the text it gave: answering it again
                    // doubles the call. What Studio made, from data or the
                    // empty document, is answered.
                    let echo = a.text.is_none() || a.dry_run;
                    let text = match (a.text, a.data) {
                        _ if a.shell.is_some() => {
                            shell_text(&studio, &a.doc, a.shell.as_deref().unwrap_or_default())?
                        }
                        (Some(_), Some(_)) => {
                            return Err(SurfaceError::invalid_argument(
                                "give `text` or `data`, not both",
                            ));
                        }
                        (Some(text), None) => text,
                        (None, Some(data)) => {
                            let json = studio.session.store().read(&data).map_err(store_error)?;
                            match a.model {
                                DataModel::Json => json_model(&a.doc, &data, &json)?,
                                DataModel::List => list_model(&a.doc, &data, &json)?,
                            }
                        }
                        // What a document gets when given no text: an
                        // empty one of the API its extension says.
                        (None, None) => studio_core::files::new_document(
                            studio_core::files::Dialect::of(&a.doc).unwrap_or_default(),
                        )
                        .to_owned(),
                    };
                    let session = &mut studio.session;
                    if a.block {
                        session.create_block(&a.doc, &text, a.dry_run)
                    } else {
                        session.create(&a.doc, &text, a.dry_run)
                    }
                    .map(|outcome| {
                        let mut out = EditOut::from(outcome);
                        if !echo {
                            out.changes.clear();
                        }
                        out
                    })
                    .map_err(error)
                }
            }),
        )
        .with(
            ToolDef::new::<EditTextArgs>(
                "document_edit",
                "Replace a byte range of a document's text, as the code view does. It may leave the text unparsed; structural edits then wait and handles hold. Needs the generation read.",
            )
            .answers::<EditOut>()
            .requires(Cap::Mutate)
            .annotated(DESTRUCTIVE),
            typed({
                let studio = s();
                move |_, a: EditTextArgs| {
                    let range = match (a.start, a.end) {
                        (None, None) => None,
                        (Some(start), Some(end)) => Some(start..end),
                        _ => {
                            return Err(SurfaceError::invalid_argument(
                                "give both `start` and `end`, or neither",
                            ));
                        }
                    };
                    let mut studio = lock(&studio);
                    let now = studio.timer.now();
                    let session = &mut studio.session;
                    if a.typing && !a.dry_run {
                        session.type_text(&a.doc, a.generation, range, &a.text, now)
                    } else {
                        session.replace_text(&a.doc, Some(a.generation), range, &a.text, a.dry_run)
                    }
                    .map(EditOut::from)
                        .map_err(error)
                }
            }),
        )
        .with(
            ToolDef::new::<FindArgs>(
                "node_find",
                "Find objects by id, type, binding name or text in a binding's value, in one document or all (naming those it could not read). Returns handles.",
            )
            .answers::<FindOut>()
            .requires(Cap::Inspect),
            typed({
                let studio = s();
                move |_, a: FindArgs| {
                    let mut studio = lock(&studio);
                    let docs = match &a.doc {
                        Some(doc) => vec![studio.session.canonical(doc).map_err(error)?],
                        None => crate::harness::documents(&studio.session),
                    };
                    // A file the project reaches by two names is searched once.
                    let mut seen = std::collections::BTreeSet::new();
                    let mut out = FindOut {
                        nodes: Vec::new(),
                        broken: Vec::new(),
                        unreadable: Vec::new(),
                    };
                    for doc in docs {
                        let doc = match studio.session.canonical(&doc) {
                            Ok(real) => real,
                            Err(studio_core::Error::Store(_)) if a.doc.is_none() => {
                                out.unreadable.push(doc);
                                continue;
                            }
                            Err(e) => return Err(error(e)),
                        };
                        if !seen.insert(doc.clone()) {
                            continue;
                        }
                        let tree = match studio.session.tree(&doc) {
                            Ok((tree, _)) => tree,
                            Err(studio_core::Error::Broken { .. }) if a.doc.is_none() => {
                                out.broken.push(doc);
                                continue;
                            }
                            // One file a search cannot read does not hide
                            // what the others hold.
                            Err(studio_core::Error::Store(_)) if a.doc.is_none() => {
                                out.unreadable.push(doc);
                                continue;
                            }
                            Err(e) => return Err(error(e)),
                        };
                        for (handle, node) in tree {
                            let keep = a.id.as_ref().is_none_or(|id| node.id.as_ref() == Some(id))
                                && a.ty.as_ref().is_none_or(|ty| node.ty == *ty)
                                && a.binding
                                    .as_ref()
                                    .is_none_or(|name| node.bindings.iter().any(|b| b.name == *name))
                                && a.text.as_ref().is_none_or(|text| {
                                    node.bindings.iter().any(|b| b.value.contains(text.as_str()))
                                });
                            if keep {
                                out.nodes.push(found(&doc, handle, &node));
                            }
                        }
                    }
                    Ok(out)
                }
            }),
        )
        .with(
            ToolDef::new::<SelectArgs>(
                "node_select",
                "Set Studio's selection (canvas and inspector) by addresses or a point `at`. Empty clears it.",
            )
            .answers::<Selection>()
            .requires(Cap::Inspect),
            typed({
                let studio = s();
                move |ctx: &CallCtx, a: SelectArgs| {
                    // Holding changes what others may write: checked here,
                    // refused the way the registry does.
                    if a.hold && !ctx.caps.contains(Cap::Mutate) {
                        return Err(denied("node_select", Cap::Mutate, ctx));
                    }
                    let mut studio = lock(&studio);
                    match a.at {
                        Some(_) if !a.nodes.is_empty() => {
                            return Err(SurfaceError::invalid_argument(
                                "give `nodes` or a point `at`, not both",
                            ));
                        }
                        Some(at) => match crate::preview_tools::pick(&mut studio, &a.doc, at.x, at.y)? {
                            Some((doc, handle)) if a.add => {
                                studio
                                    .session
                                    .toggle_selected(&doc, &[Address::Node(handle)])
                                    .map_err(error)?;
                            }
                            Some((doc, handle)) => {
                                studio
                                    .session
                                    .select(&doc, &[Address::Node(handle)])
                                    .map_err(error)?;
                            }
                            // A shift-click that misses keeps what is selected.
                            None if a.add => {}
                            None => {
                                studio.session.select(&a.doc, &[]).map_err(error)?;
                            }
                        },
                        None if a.add => {
                            studio
                                .session
                                .toggle_selected(&a.doc, &a.nodes)
                                .map_err(error)?;
                        }
                        None => {
                            studio.session.select(&a.doc, &a.nodes).map_err(error)?;
                        }
                    }
                    let mut selection = Vec::new();
                    for (doc, handle) in studio.session.selection() {
                        let (handle, node) = studio
                            .session
                            .resolve(&doc, &Address::Node(handle))
                            .map_err(error)?;
                        selection.push(found(&doc, handle, &node));
                    }
                    // A point can select an object declared in another file,
                    // and a lease is on the document that object is in.
                    let doc = match selection.first() {
                        Some(first) => first.doc.clone(),
                        None => studio.session.canonical(&a.doc).map_err(error)?,
                    };
                    if selection.is_empty() {
                        studio.session.release();
                    } else if a.hold {
                        let handles: Vec<String> =
                            selection.iter().map(|f| f.node.clone()).collect();
                        studio.session.hold(&doc, &handles).map_err(error)?;
                    }
                    let held = studio.session.held(&doc);
                    Ok(Selection { selection, held })
                }
            }),
        )
        .with(
            ToolDef::new::<NodeArgs>(
                "node_inspect",
                "An object's bindings with byte ranges, own members, parent, children, states, transitions, flows, signals with arguments, and its data's roles and rows (a delegate's: its list's).",
            )
            .answers::<Inspected>()
            .requires(Cap::Inspect),
            typed({
                let studio = s();
                move |_, a: NodeArgs| {
                    let mut studio = lock(&studio);
                    let doc = studio.session.canonical(&a.doc).map_err(error)?;
                    let (handle, node) = studio.session.resolve(&doc, &a.node).map_err(error)?;
                    let variants = studio.session.variants(&doc, &a.node).map_err(error)?;
                    let interactions = studio.session.interactions(&doc, &a.node).map_err(error)?;
                    let model = studio.session.model(&doc, &a.node).map_err(error)?;
                    let source = studio.session.text(&doc).map_err(error)?.0.to_owned();
                    let crate::signals::TypeSays {
                        signals,
                        takes,
                        offers,
                        ..
                    } = crate::signals::described(studio.session.store(), &doc, &source, &node);
                    let members = studio_core::outline::members(&source, node.start);
                    let (tree, generation) = studio.session.tree(&doc).map_err(error)?;
                    let parent_path = (!node.path.0.is_empty())
                        .then(|| studio_core::NodePath(node.path.0[..node.path.0.len() - 1].to_vec()));
                    let parent = parent_path.and_then(|p| {
                        tree.iter().find(|(_, n)| n.path == p).map(|(h, _)| h.clone())
                    });
                    let children = tree
                        .iter()
                        .filter(|(_, n)| {
                            n.path.0.len() == node.path.0.len() + 1 && n.path.0.starts_with(&node.path.0)
                        })
                        .map(|(h, n)| found(&doc, h.clone(), n))
                        .collect();
                    Ok(Inspected {
                        doc,
                        generation,
                        node: handle,
                        path: node.path.to_string(),
                        ty: node.ty,
                        id: node.id,
                        start: node.start,
                        end: node.end,
                        line: node.line,
                        parent,
                        bindings: node
                            .bindings
                            .into_iter()
                            .map(|b| BindingOut {
                                name: b.name,
                                value: b.value,
                                start: b.start,
                                end: b.end,
                                declared: b.declared,
                            })
                            .collect(),
                        children,
                        states: variants.states,
                        transitions: variants.transitions,
                        interactions,
                        model,
                        signals,
                        takes,
                        members,
                        offers,
                    })
                }
            }),
        )
        .with(
            ToolDef::new::<BlocksArgs>(
                "blocks_list",
                "The project's functional blocks and starters (`starter`, copied in on insert), with contracts and `slots`; `node_insert` places one by `Module.Name`. Unreadable ones are in `errors`. `doc` adds `types`, imports first.",
            )
            .answers::<BlocksOut>()
            .requires(Cap::Inspect),
            typed({
                let studio = s();
                move |_, a: BlocksArgs| {
                    let registry = blocks::registry(lock(&studio).session.store());
                    // Read before narrowing: a starter the project already
                    // has is listed as the project's, whichever module asked.
                    let starters = crate::starters::offered(&registry);
                    let registry = match &a.module {
                        Some(module) => registry.of_module(module),
                        None => registry,
                    };
                    let value = registry.to_value();
                    let list = |key: &str| value[key].as_array().cloned().unwrap_or_default();
                    let search = a.search.as_deref().unwrap_or_default();
                    let mut all = list("blocks");
                    if a.module.as_deref().is_none_or(|m| m == crate::starters::MODULE) {
                        all.extend(starters.iter().map(crate::starters::Starter::to_value));
                        // Still by module, then name, as `ljos_blocks` orders
                        // the project's own.
                        let key = |b: &serde_json::Value| {
                            let text = |k: &str| b[k].as_str().unwrap_or_default().to_owned();
                            (text("module"), text("name"))
                        };
                        all.sort_by_key(key);
                    }
                    all.retain(|b| {
                        b["name"].as_str().is_some_and(|n| {
                            n.to_lowercase().contains(&search.to_lowercase())
                        })
                    });
                    let (blocks, next) = paginate(all, a.cursor.as_deref(), BLOCKS_PAGE)?;
                    let types = match &a.doc {
                        Some(doc) => {
                            let mut studio = lock(&studio);
                            let (text, _) = studio.session.text(doc).map_err(error)?;
                            crate::toolkit::offered(doc, text, search)
                        }
                        None => Vec::new(),
                    };
                    Ok(BlocksOut {
                        blocks,
                        types,
                        errors: list("errors"),
                        next,
                    })
                }
            }),
        )
        .with(
            ToolDef::new::<InsertArgs>(
                "node_insert",
                "Insert in `parent` a QML object or a `blocks_list` `block`, as a child at an index, or a member. It gets an id if it has none. Returns the handle.",
            )
            .answers::<EditOut>()
            .requires(Cap::Mutate)
            .annotated(MUTATE),
            typed({
                let studio = s();
                move |_, mut a: InsertArgs| {
                    if let Some(name) = &a.replace {
                        return replace_member(&studio, &a, name);
                    }
                    if a.slot.is_some() {
                        return declare_slot(&studio, &a);
                    }
                    let (text, mut imports) = insert_text(&studio, &mut a)?;
                    let starter = starter_to_bring(&studio, &a);
                    let brought = match starter.as_ref().filter(|_| !a.dry_run) {
                        Some(starter) => bring_starter(&studio, starter)?,
                        None => None,
                    };
                    let refused = |e: SurfaceError| {
                        take_back_starter(&studio, brought);
                        e
                    };
                    // A dry run writes no starter, so the project has no
                    // `Sections` for the checks to load: the starter's own
                    // text is checked by Studio's tests, and the insert is
                    // the block's bare type.
                    if starter.is_none() || !a.dry_run {
                        // A member is no object: it brings nothing.
                        let toolkit =
                            crate::loads::toolkit_imports(&studio, &a.doc, &text, &imports)
                                .map_err(refused)?;
                        imports.extend(toolkit);
                        crate::loads::check_insert(&studio, &a.doc, &text, &imports)
                            .map_err(refused)?;
                    }
                    // The module that has the object's type is the one it may
                    // have to be written under; the rest only come along.
                    let mut modules = root_module_first(&text, imports).into_iter();
                    let import = modules.next().flatten();
                    let modules = modules.flatten();
                    let mut ops: Vec<Op> = modules.map(|module| Op::Import { module }).collect();
                    ops.push(Op::Insert {
                        parent: a.parent,
                        index: a.index,
                        text,
                        add_id: a.id.unwrap_or(true),
                        import,
                    });
                    let mut out = if ops.len() == 1 {
                        edit(&studio, &a.doc, a.generation, &ops[0], a.dry_run).map_err(refused)?
                    } else {
                        let done = lock(&studio).session.edit_many(
                            &a.doc,
                            a.generation,
                            &ops,
                            "insert",
                            a.dry_run,
                        );
                        let (outcome, nodes) = done.map_err(error).map_err(refused)?;
                        let mut out = EditOut::from(outcome);
                        out.node = nodes.into_iter().last().or(out.node);
                        out
                    };
                    out.id = inserted_id(&studio, &a.doc, out.node.as_deref());
                    Ok(out)
                }
            }),
        )
        .with(
            ToolDef::new::<MoveArgs>(
                "node_move",
                "Move an object to a parent and child index, with its comments: reorder or reparent.",
            )
            .answers::<EditOut>()
            .requires(Cap::Mutate)
            .annotated(MUTATE),
            typed({
                let studio = s();
                move |_, a: MoveArgs| {
                    let op = Op::Move {
                        node: a.node,
                        parent: a.parent,
                        index: a.index,
                    };
                    edit(&studio, &a.doc, a.generation, &op, a.dry_run)
                }
            }),
        )
        .with(
            ToolDef::new::<RemoveArgs>(
                "node_remove",
                "Remove an object with its comments, or its `member`. An object's handle is `stale_ref` until undo.",
            )
            .answers::<EditOut>()
            .requires(Cap::Mutate)
            .annotated(DESTRUCTIVE),
            typed({
                let studio = s();
                move |_, a: RemoveArgs| {
                    let op = match a.member {
                        Some(name) => {
                            not_an_id(&name)?;
                            Op::ReplaceMember {
                                node: a.node,
                                name,
                                text: None,
                            }
                        }
                        None => Op::Remove { node: a.node },
                    };
                    edit(&studio, &a.doc, a.generation, &op, a.dry_run)
                }
            }),
        )
        .with(
            ToolDef::new::<PropertyArgs>(
                "property_set",
                "Set a property to a literal (bool, number, string), or remove it with null. Grouped and dotted forms are one property; a new one follows the file's style.",
            )
            .answers::<EditOut>()
            .requires(Cap::Mutate)
            .annotated(MUTATE),
            typed({
                let studio = s();
                move |_, a: PropertyArgs| {
                    not_an_id(&a.name)?;
                    let op = match a.value.0 {
                        None => Op::RemoveBinding {
                            node: a.node,
                            name: a.name,
                        },
                        Some(value) => Op::SetBinding {
                            node: a.node,
                            name: a.name,
                            value: literal(value).to_qml(),
                        },
                    };
                    set(&studio, &a.doc, a.generation, &op, a.dry_run)
                }
            }),
        )
        .with(
            ToolDef::new::<BindingArgs>(
                "binding_set",
                "Set a binding expression or a signal handler, or remove it with null. \
                 `would_break` if the file would not parse.",
            )
            .answers::<EditOut>()
            .requires(Cap::Mutate)
            .annotated(MUTATE),
            typed({
                let studio = s();
                move |_, a: BindingArgs| {
                    not_an_id(&a.name)?;
                    let op = match a.value.0 {
                        None => Op::RemoveBinding {
                            node: a.node,
                            name: a.name,
                        },
                        Some(value) => Op::SetBinding {
                            node: a.node,
                            name: a.name,
                            value,
                        },
                    };
                    set(&studio, &a.doc, a.generation, &op, a.dry_run)
                }
            }),
        )
        .with(
            ToolDef::new::<StateEditArgs>(
                "state_edit",
                "States: add, rename, remove; change a value or `when`; add or remove a Transition; write or remove a flow (tapping `trigger` goes to `state` or opens a document); move or add a `bound`. `would_break` if it would not parse.",
            )
            .answers::<EditOut>()
            .requires(Cap::Mutate)
            .annotated(DESTRUCTIVE),
            typed({
                let studio = s();
                move |_, a: StateEditArgs| {
                    if matches!(a.action, StateAction::Bound) {
                        return bound(&studio, a);
                    }
                    let (doc, generation, dry_run) = (a.doc.clone(), a.generation, a.dry_run);
                    let op = state_op(&studio, a)?;
                    edit(&studio, &doc, generation, &op, dry_run)
                }
            }),
        )
        .with(
            ToolDef::new::<ContributeArgs>(
                "slot_contribute",
                "Write a Contribution of QML `text` or a `block` to a block's slot (imports added once), or `remove` one. Refuses a slot no `blocks_list` block offers.",
            )
            .answers::<EditOut>()
            .requires(Cap::Mutate)
            .annotated(DESTRUCTIVE),
            typed({
                let studio = s();
                move |_, a: ContributeArgs| {
                    if a.node.is_some() {
                        return contribute_own(&studio, &a);
                    }
                    let op = contribute_op(&studio, &a)?;
                    edit(&studio, &a.doc, a.generation, &op, a.dry_run)
                }
            }),
        )
        .with(
            ToolDef::new::<HistoryArgs>(
                "history",
                "List edits and their authors (`inspect`), or undo or redo the caller's last (`mutate`), moved past others' edits; `all` takes the newest whoever made it. Undo gives back the document's bytes.",
            )
            .answers::<HistoryOut>()
            .requires(Cap::Inspect)
            .annotated(DESTRUCTIVE),
            typed({
                let studio = s();
                move |ctx: &CallCtx, a: HistoryArgs| {
                    // Listing only reads; the registry checked `inspect`, the
                    // rest is checked here, refused the way the registry does.
                    if !matches!(a.action, HistoryAction::List) && !ctx.caps.contains(Cap::Mutate) {
                        return Err(denied("history", Cap::Mutate, ctx));
                    }
                    let mut studio = lock(&studio);
                    let entry = match a.action {
                        HistoryAction::List => None,
                        HistoryAction::Undo if a.all => {
                            Some(studio.session.undo_newest().map_err(error)?)
                        }
                        HistoryAction::Undo => Some(studio.session.undo().map_err(error)?),
                        HistoryAction::Redo if a.all => {
                            Some(studio.session.redo_newest().map_err(error)?)
                        }
                        HistoryAction::Redo => Some(studio.session.redo().map_err(error)?),
                    };
                    let generation = match &entry {
                        Some(e) if studio.session.store().exists(&e.doc) => {
                            Some(studio.session.generation(&e.doc).map_err(error)?)
                        }
                        _ => None,
                    };
                    let (done, undone) = studio.session.history();
                    Ok(HistoryOut {
                        entry: entry.map(EntryOut::from),
                        generation,
                        done: done.into_iter().map(EntryOut::from).collect(),
                        undone: undone.into_iter().map(EntryOut::from).collect(),
                    })
                }
            }),
        )
        .with(
            ToolDef::new::<ThemeArgs>(
                "theme_set",
                "Read or set Ljos.Design tokens in theme.json (made if none, rest kept), or export/import them as `format` files (file export/import needs fs). Invalid themes are refused.",
            )
            .answers::<ThemeOut>()
            .requires(Cap::Mutate)
            .annotated(DESTRUCTIVE),
            typed({
                let studio = s();
                move |ctx: &CallCtx, a: ThemeArgs| theme_set(ctx, &studio, a)
            }),
        )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use ljos_mcp_core::{CallCtx, Cap, CapSet};
    use serde_json::{Value, json};
    use studio_core::preview::BREAKPOINTS_FILE;
    use studio_core::{MemStore, Store, StoreError};

    use crate::{Studio, StudioServer};

    /// A project whose targets gain `wide` after their first read, as a
    /// person saving the sidecar between two reads would.
    struct Growing {
        inner: MemStore,
        reads: AtomicUsize,
    }

    impl Store for Growing {
        fn list(&self, extension: &str) -> Vec<String> {
            self.inner.list(extension)
        }
        fn read(&self, path: &str) -> Result<String, StoreError> {
            if path != BREAKPOINTS_FILE {
                return self.inner.read(path);
            }
            match self.reads.fetch_add(1, Ordering::SeqCst) {
                0 => Err(StoreError::Missing(path.to_owned())),
                _ => Ok(json!({ "targets": [
                    { "name": "phone", "width": 390, "height": 844 },
                    { "name": "tablet", "from": 600, "width": 820, "height": 1180 },
                    { "name": "desktop", "from": 1024, "width": 1280, "height": 800 },
                    { "name": "wide", "from": 1440, "width": 1600, "height": 1000 },
                ]})
                .to_string()),
            }
        }
        fn write(&self, path: &str, text: &str) -> Result<(), StoreError> {
            self.inner.write(path, text)
        }
        fn remove(&self, path: &str) -> Result<(), StoreError> {
            self.inner.remove(path)
        }
        fn exists(&self, path: &str) -> bool {
            path == BREAKPOINTS_FILE || self.inner.exists(path)
        }
        fn describe(&self) -> String {
            self.inner.describe()
        }
    }

    // One read of the targets names the target and makes its bound: from
    // two, a name the first lacked would make no bound, which is a state
    // with its `when` taken away.
    #[test]
    fn a_breakpoint_is_named_and_bounded_by_one_read_of_the_targets() {
        let main = "import QtQuick\n\nItem {\n    id: root\n    states: [\n        State { name: \"compact\"; when: root.width < 500 }\n    ]\n}\n";
        let store = Growing {
            inner: MemStore::new([("Main.qml".to_owned(), main.to_owned())]),
            reads: AtomicUsize::new(0),
        };
        let timer = Arc::new(crate::timer::ThreadTimer::default());
        let server = StudioServer::new(Studio::with_store(Box::new(store), timer));
        let ctx = CallCtx::new(CapSet::of([Cap::Inspect, Cap::Mutate]));
        let out = server
            .call(
                "state_edit",
                &ctx,
                json!({ "doc": "Main.qml", "action": "when", "state": "compact", "breakpoint": "wide" }),
            )
            .map(|r| r.structured)
            .map_err(|e| e.to_value());
        let error: Value = out.expect_err("a target the first read lacked is refused");
        assert_eq!(error["error"]["details"]["kind"], "no_target", "{error}");
        let text = server
            .studio()
            .lock()
            .unwrap()
            .session
            .store()
            .read("Main.qml")
            .unwrap();
        assert!(text.contains("when: root.width < 500"), "{text}");
    }

    fn sections_project() -> std::sync::Mutex<Studio> {
        let main = "import QtQuick\n\nItem {}\n";
        let store = MemStore::new([("Main.qml".to_owned(), main.to_owned())]);
        let timer = Arc::new(crate::timer::ThreadTimer::default());
        std::sync::Mutex::new(Studio::with_store(Box::new(store), timer))
    }

    // The take-back of a refused insert's starter is what the insert wrote,
    // and nothing else: with no other writer between, the starter goes.
    #[test]
    fn a_refused_inserts_starter_is_taken_back() {
        let studio = sections_project();
        let hero = crate::starters::find("Sections.Hero").unwrap();
        let brought = super::bring_starter(&studio, &hero).unwrap();
        assert!(super::take_back_starter(&studio, brought));
        assert!(!studio.lock().unwrap().session.store().exists(&hero.path()));
    }

    // The lock is let go between the starter's write and its take-back. A
    // writer who undoes the starter in that gap and places a block of their
    // own at its path keeps it: the take-back is of one history entry, not of
    // whatever is at the path.
    #[test]
    fn a_take_back_leaves_another_writers_block_at_the_starters_path() {
        let studio = sections_project();
        let hero = crate::starters::find("Sections.Hero").unwrap();
        let brought = super::bring_starter(&studio, &hero).unwrap();
        let theirs = "import QtQuick\n\nRectangle { objectName: \"theirs\" }\n";
        {
            let mut s = studio.lock().unwrap();
            s.session.act_as("other", 1);
            s.session.undo_newest().unwrap();
            s.session
                .create_block_described(&hero.path(), theirs, "", false)
                .unwrap();
        }
        assert!(!super::take_back_starter(&studio, brought));
        let s = studio.lock().unwrap();
        assert_eq!(s.session.store().read(&hero.path()).unwrap(), theirs);
        let qmldir = s.session.store().read("Sections/qmldir").unwrap();
        assert!(qmldir.contains(&hero.decl.file), "{qmldir}");
    }
}
