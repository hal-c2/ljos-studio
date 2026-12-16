//! What a window shows of the session, read in one go: the state
//! `Studio.Workspace` publishes (DESIGN.md, S3 "As built").
//!
//! It is only read. Every change a window makes goes through
//! [`StudioServer::call`](crate::StudioServer::call) like an agent's, so this
//! is no second way into the session; it saves a window from asking five
//! tools, and holding the lock five times, for one picture of it.

use ljos_edit::Step;
use serde::Serialize;
use serde_json::Value as Json;
use studio_core::{
    Address, StateInfo,
    preview::{Alias, LogLine, PreviewEvent, place_among},
};
use studio_core::{Interaction, flows::handler_name};

use crate::{Studio, blocks, preview};

/// An object's handle with the first and last line it is written on.
type Written = (String, usize, usize);

/// One object of the open document, in order.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Layer {
    pub node: String,
    #[serde(rename = "type")]
    pub ty: String,
    pub id: String,
    pub depth: usize,
    /// Its type and its `id`, as the layers panel names it: `Item root`.
    pub label: String,
    /// The handle of the object it is written in; empty for the root.
    pub parent: String,
    /// Its place among the objects written in `parent`, as `node_move`
    /// counts; `None` for one a property holds (`contentItem: Item {}`),
    /// which has no place among them.
    pub index: Option<usize>,
    /// How many open review comments are on it.
    pub comments: usize,
    /// Who holds it, or an object it is in, when that is another writer
    /// than the window (`node_select` with `hold`); empty otherwise.
    pub held: String,
    /// `node_arrange` `hide` took it out of the preview.
    pub hidden: bool,
    /// `node_arrange` `lock` keeps gestures off it.
    pub locked: bool,
}

/// A review comment of the project, as a window lists it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Commented {
    pub id: String,
    pub doc: String,
    /// Its object's handle; empty once the object was taken out.
    pub node: String,
    /// What the comment says; its replies are `replies` more.
    pub text: String,
    pub replies: usize,
    /// The latest reply, what answered a resolved comment, and who said
    /// it; empty with no replies.
    pub reply: String,
    pub replier: String,
    pub resolved: bool,
    pub orphaned: bool,
    /// Its object as the layers panel names it, or named it last.
    pub label: String,
}

/// A binding of the selected object, as written.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Shown {
    pub name: String,
    pub value: String,
    /// A row whose value is a colour by its declaration, a name too.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub colour: bool,
    /// A row holding an expression; a row with nothing written holds none.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub expression: bool,
    /// A row with nothing written whose declared type takes no string.
    #[serde(rename = "notText", skip_serializing_if = "std::ops::Not::not")]
    pub not_text: bool,
    /// A `property` declaration's own value: taking it away takes the
    /// property, which only the code does.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub declared: bool,
}

/// The selected object's place in [`View::text`], in UTF-16 units, as a
/// script indexes a string and a text editor selects.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

/// A block the palette offers.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Offered {
    pub module: String,
    pub name: String,
    pub summary: String,
    pub category: String,
    /// The slots it offers, by name.
    pub slots: Vec<String>,
    /// The document it is written in; empty for a native block and for a
    /// starter section not placed yet.
    pub doc: String,
    /// One of Studio's starter sections: placing it writes it into the
    /// project first, where it is then the project's own block.
    pub starter: bool,
}

/// A role of `Ljos.Design` as the tokens panel lists it: what the window
/// shows, the theme file's value where it has one and the module's where it
/// does not.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TokenRow {
    pub token: String,
    /// `color`, `int`, `real` or `curve`.
    pub kind: String,
    /// A colour's light and dark; empty for any other role.
    pub light: String,
    pub dark: String,
    /// Any other role's value as JSON writes it; empty for a colour.
    pub value: String,
    /// The theme file sets it, in any variant.
    pub set: bool,
}

/// What a window's picture was taken of, read under the lock it was taken
/// under: one that lands after the preview moved is not a picture of where
/// it is then.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PictureOf {
    pub doc: String,
    /// As [`Previewed::target`] names it.
    pub target: String,
    /// The document's text generation.
    pub text: u64,
}

/// The preview of the open document, when one runs.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Previewed {
    pub doc: String,
    /// The project target's name as its frame is labelled (`Desktop`,
    /// `Wide`), or empty for a size of its own.
    pub target: String,
    pub width: u32,
    pub height: u32,
    /// What the preview shows: 1 when it started, one more for each reload
    /// it applied.
    pub generation: u64,
    /// Clicks the running app has been given since it started.
    pub clicks: u64,
    /// `live` or `mocked`.
    pub state: String,
    /// The root's state whose `when` is the breakpoint of the preview's
    /// width, as `state_edit` writes it; empty when none is.
    pub variant: String,
    /// `screen` or `content`: whether the height is the screen's or what
    /// the document lays out.
    pub fit: String,
}

/// The open document's flow, a graph whose nodes are its root's states.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Flow {
    /// The states, the base state (`""`) first.
    pub states: Vec<String>,
    pub edges: Vec<Edge>,
}

/// A way from one of the root's states to another, or to a document.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Edge {
    /// `transition` or `interaction`.
    pub kind: String,
    /// A state's name, or `*` for any: an interaction goes from wherever
    /// the app is.
    pub from: String,
    /// A state's name, or the document an interaction opens.
    pub to: String,
    /// How the flow panel names it: `tapped card to details`.
    pub label: String,
    /// An interaction's trigger, by handle, and the signal to name when
    /// taking it out: empty for a `TapHandler`'s, which needs none.
    pub trigger: String,
    pub signal: String,
}

/// Something wrong in the running preview: a warning or error its last
/// reload, or the app since, logged, or what Ljós's design audit found in
/// it, placed on the object written there.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Problem {
    /// `warning` or `error`; a design finding can be a `hint`.
    pub severity: String,
    pub message: String,
    /// As the project names it; empty when the preview did not say.
    pub file: String,
    /// One-based; 0 when the preview did not say.
    pub line: u32,
    /// The handle of the innermost object written on that line of `file`;
    /// empty when none is known.
    pub node: String,
    /// A design finding's rule (`a11y-target-size`); empty for what was
    /// logged.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub code: String,
    /// What the rule says to write instead.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub fix: String,
    /// The settings it shows under (`scheme=dark contrast=normal`); empty
    /// for the app as it shows.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<String>,
}

impl Problem {
    /// As an answer carries it: what is not known is left out.
    pub(crate) fn answered(&self) -> Json {
        let mut out = serde_json::json!({ "severity": self.severity, "message": self.message });
        for (key, value) in [("file", &self.file), ("node", &self.node)] {
            if !value.is_empty() {
                out[key] = Json::from(value.as_str());
            }
        }
        if self.line > 0 {
            out["line"] = Json::from(self.line);
        }
        for (key, value) in [("code", &self.code), ("fix", &self.fix)] {
            if !value.is_empty() {
                out[key] = Json::from(value.as_str());
            }
        }
        if !self.points.is_empty() {
            out["points"] = Json::from(self.points.clone());
        }
        out
    }
}

/// What a panel shows of an asset; `project_open` answers more, after reading
/// each file, which a publish after every edit should not.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct AssetTile {
    pub name: String,
    /// From the project's root.
    pub url: String,
    /// Where a thumbnail loads it from; empty when it is on no disk.
    pub file: String,
}

/// A file of the project, as the files panel lists it.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct FileRow {
    pub path: String,
    /// Open in an editor (`files` `read` or `edit`).
    pub open: bool,
    /// Edits are held that are not saved.
    pub dirty: bool,
    /// The disk changed under the edits held.
    pub outside: bool,
    /// One more each time an open file without edits took a change from the
    /// disk: an editor showing it reads it again.
    pub stamp: u64,
}

/// One of the project's targets as the canvas frames it.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Frame {
    /// As [`Previewed::target`] names it.
    pub name: String,
    pub width: u32,
    pub height: u32,
}

/// A target's name as its frame is labelled: `wide` is `Wide`.
pub fn frame_label(name: &str) -> String {
    let mut chars = name.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct View {
    pub documents: Vec<String>,
    /// Every file of the project, documents too, sorted by path.
    pub files: Vec<FileRow>,
    /// Where the project is, as a person reads it.
    pub folder: String,
    /// The folders opened last, newest first.
    pub recent: Vec<String>,
    /// The pictures in `assets/`, for the Insert tab.
    pub assets: Vec<AssetTile>,
    /// The project's directory has nothing in it a walk would list.
    pub blank: bool,
    pub doc: String,
    pub generation: u64,
    pub text: String,
    /// Why the document's objects are not listed: it does not parse.
    pub problem: String,
    pub layers: Vec<Layer>,
    /// The handle of the selected object in `doc`; empty when none is.
    pub selected: String,
    /// Every selected object in `doc`, `selected` first.
    pub chosen: Vec<String>,
    pub selection: Span,
    pub inspector: Vec<Shown>,
    /// The selected object's states.
    pub states: Vec<StateInfo>,
    /// The root's states, which stay editable while another object is
    /// selected.
    pub root_states: Vec<StateInfo>,
    /// The roles of the data the selected object sees, as a delegate's
    /// bindings read them (`model.name`).
    pub roles: Vec<String>,
    /// The selected object's signals, as `node_inspect` lists them.
    pub signals: Vec<crate::signals::Signal>,
    /// What the selected object can be given, as `node_inspect` lists it.
    pub offers: Vec<crate::signals::Offer>,
    pub flow: Flow,
    pub palette: Vec<Offered>,
    /// The toolkit types the document can place, by module.
    pub toolkit: Vec<crate::toolkit::Group>,
    pub done: Vec<String>,
    pub undone: Vec<String>,
    /// The project's review comments, in the order they were made.
    pub comments: Vec<Commented>,
    pub preview: Option<Previewed>,
    /// The project's targets, widest first: the frames the canvas sets
    /// side by side.
    pub targets: Vec<Frame>,
    /// The server can start previews.
    pub previews: bool,
    /// The theme file Ljós reads for `doc` (`tools::theme_file`).
    pub theme: String,
    /// Why the theme file is not read: Ljós would refuse it.
    pub theme_problem: String,
    pub tokens: Vec<TokenRow>,
    /// What other writers hold now, in every document: what the window's
    /// edit of would be refused as `leased`.
    pub leases: Vec<Held>,
    /// What is wrong in the running preview now, in every file it runs,
    /// and a `.studio/breakpoints.json` that does not read; empty when
    /// nothing is.
    pub problems: Vec<Problem>,
    /// The preview had more than `problems` holds. Named as the workspace's
    /// property is, which `web/Workspace.js` gives by this name.
    #[serde(rename = "problemsDropped")]
    pub problems_dropped: bool,
}

/// An object another writer holds.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Held {
    pub doc: String,
    pub node: String,
    pub holder: String,
    /// How long it lasts if the holder calls no more: a window reads the
    /// session again then, as nothing else would tell it.
    pub ends_in_ms: u64,
}

impl Studio {
    fn file_rows(&mut self) -> Vec<FileRow> {
        let mut paths = match self.still_listed() {
            Ok(paths) => paths,
            Err(after) => {
                let store = self.session.store();
                for (path, held) in &mut self.files {
                    crate::files::look(store, path, held);
                }
                let (paths, _) = crate::files::list(store);
                self.listed_now(after, &paths);
                paths
            }
        };
        // A file with edits held stays listed when its file went from disk,
        // so the window still asks about it before they are lost; its row
        // says the disk moved under it.
        for (path, held) in &self.files {
            if held.dirty() && paths.binary_search(path).is_err() {
                let at = paths.partition_point(|p| p < path);
                paths.insert(at, path.clone());
            }
        }
        paths
            .into_iter()
            .map(|path| match self.files.get(&path) {
                Some(held) => FileRow {
                    open: true,
                    dirty: held.dirty(),
                    outside: held.outside,
                    stamp: held.stamp,
                    path,
                },
                None => FileRow {
                    path,
                    ..FileRow::default()
                },
            })
            .collect()
    }

    fn asset_tiles(&self) -> Vec<AssetTile> {
        let dir = self.dir();
        crate::assets::names(self.session.store())
            .into_iter()
            .filter(|(_, kind)| *kind == "image")
            .map(|(name, _)| {
                let url = format!("assets/{name}");
                AssetTile {
                    file: dir
                        .as_ref()
                        .map(|d| file_url(&d.join(&url)))
                        .unwrap_or_default(),
                    url,
                    name,
                }
            })
            .collect()
    }

    /// The session as a window showing `doc` sees it now.
    pub fn view(&mut self, doc: &str) -> View {
        let documents = crate::harness::documents(&self.session);
        let mut view = View {
            files: self.file_rows(),
            folder: self.session.store().describe(),
            recent: self.recent(),
            blank: documents.is_empty() && self.session.blank(),
            documents,
            assets: self.asset_tiles(),
            previews: self
                .hosts
                .as_ref()
                .is_some_and(|h| h.runs(self.dir().as_deref())),
            ..View::default()
        };
        // The window's Undo takes the person's own edits, so its lists
        // are the person's.
        let (done, undone) = self.session.history_by(studio_core::PERSON);
        let now = crate::millis(self.timer.now());
        self.session.tick(now);
        let now = self.session.now_ms();
        view.leases = self
            .session
            .leases()
            .into_iter()
            .filter(|l| l.holder != studio_core::PERSON)
            .map(|l| Held {
                doc: l.doc,
                node: l.handle,
                holder: l.holder,
                ends_in_ms: l.until_ms.saturating_sub(now),
            })
            .collect();
        view.done = done.into_iter().map(|e| e.label).collect();
        view.undone = undone.into_iter().map(|e| e.label).collect();
        let registry = blocks::registry(self.session.store());
        view.palette = registry
            .blocks()
            .map(|b| Offered {
                module: b.module.clone(),
                name: b.name.clone(),
                summary: b.summary.clone().unwrap_or_default(),
                category: b.category.clone().unwrap_or_default(),
                slots: b.slots.iter().map(|s| s.name.clone()).collect(),
                doc: match &b.origin {
                    ljos_blocks::Origin::Qml { file } => file.clone(),
                    ljos_blocks::Origin::Rust => String::new(),
                },
                starter: false,
            })
            .chain(
                crate::starters::offered(&registry)
                    .into_iter()
                    .map(|s| Offered {
                        module: crate::starters::MODULE.to_owned(),
                        name: s.decl.name,
                        summary: s.decl.summary.unwrap_or_default(),
                        category: s.decl.category.unwrap_or_default(),
                        slots: Vec::new(),
                        doc: String::new(),
                        starter: true,
                    }),
            )
            .collect();
        view.preview = preview_of(&preview::lock(&self.previews));
        // A sidecar that does not read leaves a running preview the
        // built-in frames; the tools that need it refuse (a new preview
        // too), and the problems say why, with how to mend it.
        let targets = self.session.breakpoints();
        let unreadable = targets.as_ref().err().map(|e| Problem {
            severity: "error".to_owned(),
            message: e.to_string(),
            // No document to go to: the message names the file.
            ..Problem::default()
        });
        view.targets = targets
            .unwrap_or_default()
            .iter()
            .rev()
            .map(|t| Frame {
                name: frame_label(&t.name),
                width: t.width,
                height: t.height,
            })
            .collect();
        let (lines, dropped) = {
            let previews = preview::lock(&self.previews);
            (previews.problems.clone(), previews.dropped)
        };
        view.problems = self.problems(&lines);
        view.problems.extend(unreadable);
        view.problems_dropped = dropped;
        if let Some(p) = &mut view.preview {
            let shown = shown(&preview::lock(&self.previews));
            p.variant = shown
                .or_else(|| self.variant(&p.doc, p.width))
                .unwrap_or_default();
        }
        view.theme = crate::tools::running_theme_file(self.session.store(), doc);
        if let Ok(read) = self.session.tokens(&view.theme, None) {
            view.theme_problem = read.problem.unwrap_or_default();
            view.tokens = read.tokens.into_iter().map(row).collect();
        }
        // A sidecar that does not read shows no comments here; `review`
        // says why when asked.
        // The open document's are found on their objects; the others are
        // listed as last placed, with no document read for them.
        if !doc.is_empty() {
            let _ = self.session.comments(Some(doc));
        }
        view.comments = self
            .session
            .comments_listed()
            .unwrap_or_default()
            .into_iter()
            .map(|v| {
                let c = v.comment;
                let anchor = c.anchor;
                let replies = c.thread.len().saturating_sub(1);
                let reply = c.thread.get(1..).and_then(<[_]>::last);
                Commented {
                    id: c.id,
                    node: v.node.unwrap_or_default(),
                    text: c.thread.first().map(|n| n.text.clone()).unwrap_or_default(),
                    replies,
                    reply: reply.map(|n| n.text.clone()).unwrap_or_default(),
                    replier: reply.and_then(|n| n.author.clone()).unwrap_or_default(),
                    doc: c.doc,
                    resolved: c.resolved,
                    orphaned: c.orphaned,
                    label: anchor
                        .id
                        .map_or_else(|| anchor.ty.clone(), |id| format!("{} {id}", anchor.ty)),
                }
            })
            .collect();
        if doc.is_empty() {
            return view;
        }
        view.doc = doc.to_owned();
        let Ok((text, generation)) = self.session.text(doc) else {
            return view;
        };
        view.toolkit = crate::toolkit::offered(doc, text, "");
        view.text = text.to_owned();
        view.generation = generation;
        if let Ok(variants) = self
            .session
            .variants(doc, &Address::Path("root".to_owned()))
        {
            view.root_states = variants.states;
        }
        match self.session.tree(doc) {
            Ok((tree, _)) => {
                let handle_of = |path: &[Step]| {
                    tree.iter()
                        .find(|(_, n)| n.path.0 == path)
                        .map(|(h, _)| h.clone())
                };
                view.layers = tree
                    .iter()
                    .map(|(node, n)| {
                        let id = n.id.clone().unwrap_or_default();
                        let steps = &n.path.0;
                        let (parent, index) = match steps.split_last() {
                            Some((last, up)) => (
                                handle_of(up).unwrap_or_default(),
                                match last {
                                    Step::Child(i) => Some(*i),
                                    _ => None,
                                },
                            ),
                            None => (String::new(), None),
                        };
                        Layer {
                            node: node.clone(),
                            ty: n.ty.clone(),
                            label: if id.is_empty() {
                                n.ty.clone()
                            } else {
                                format!("{} {id}", n.ty)
                            },
                            id,
                            depth: n.depth,
                            parent,
                            index,
                            comments: 0,
                            held: String::new(),
                            hidden: false,
                            locked: self.locked.contains(node),
                        }
                    })
                    .collect();
            }
            Err(e) => view.problem = e.to_string(),
        }
        {
            let previews = preview::lock(&self.previews);
            for layer in &mut view.layers {
                layer.hidden = previews.is_hidden(doc, &layer.node);
            }
        }
        view.flow = self.flow(doc).unwrap_or_default();
        // A lease holds an object and all it holds, so a layer is held when
        // it or one it is written in is.
        if view.leases.iter().any(|l| l.doc == doc) {
            let index: std::collections::HashMap<String, usize> = view
                .layers
                .iter()
                .enumerate()
                .map(|(i, l)| (l.node.clone(), i))
                .collect();
            for i in 0..view.layers.len() {
                let mut at = Some(i);
                while let Some(j) = at {
                    let layer = &view.layers[j];
                    if let Some(l) = view
                        .leases
                        .iter()
                        .find(|l| l.doc == doc && l.node == layer.node)
                    {
                        view.layers[i].held = l.holder.clone();
                        break;
                    }
                    at = index.get(&layer.parent).copied();
                }
            }
        }
        for c in view
            .comments
            .iter()
            .filter(|c| c.doc == doc && !c.resolved && !c.node.is_empty())
        {
            if let Some(layer) = view.layers.iter_mut().find(|l| l.node == c.node) {
                layer.comments += 1;
            }
        }
        view.chosen = self
            .session
            .selection()
            .into_iter()
            .filter(|(d, _)| d == doc)
            .map(|(_, handle)| handle)
            .collect();
        let selected = view.chosen.first().cloned();
        if let Some(handle) = selected
            && let Ok((handle, node)) = self.session.resolve(doc, &Address::Node(handle))
        {
            view.selection = Span {
                start: utf16(&view.text, node.start),
                end: utf16(&view.text, node.end),
            };
            view.inspector = node
                .bindings
                .iter()
                .map(|b| Shown {
                    name: b.name.clone(),
                    value: b.value.clone(),
                    colour: b.colour,
                    expression: !b.literal,
                    not_text: false,
                    declared: b.declared,
                })
                .collect();
            // Declared without a value (`property var stack`): nothing is
            // written to show, and a row is how it gets one.
            for name in &node.properties {
                if !node.bindings.iter().any(|b| &b.name == name) {
                    view.inspector.push(Shown {
                        name: name.clone(),
                        value: String::new(),
                        colour: node.colours.contains(name),
                        expression: false,
                        not_text: node.not_text.contains(name),
                        declared: true,
                    });
                }
            }
            let says = crate::signals::described(self.session.store(), doc, &view.text, &node);
            // What its type takes, which the person placing it has not read.
            for name in says.takes {
                if !view.inspector.iter().any(|row| row.name == name) {
                    view.inspector.push(Shown {
                        not_text: says.not_text.contains(&name),
                        name,
                        value: String::new(),
                        colour: false,
                        expression: false,
                        declared: false,
                    });
                }
            }
            if let Ok(variants) = self.session.variants(doc, &Address::Node(handle.clone())) {
                view.states = variants.states;
            }
            if let Ok(Some(model)) = self.session.model(doc, &Address::Node(handle.clone())) {
                view.roles = model.roles;
            }
            view.signals = says.signals.unwrap_or_default();
            view.offers = says.offers;
            view.selected = handle;
        }
        view
    }

    /// The preview's problems, each on the object written on its line:
    /// what was logged, then what the last design audit found.
    pub(crate) fn problems(&mut self, lines: &[LogLine]) -> Vec<Problem> {
        let mut problems = self.logged_problems(lines);
        problems.extend(self.design_problems());
        problems
    }

    fn logged_problems(&mut self, lines: &[LogLine]) -> Vec<Problem> {
        let mut trees: std::collections::HashMap<String, Option<Vec<Written>>> =
            std::collections::HashMap::new();
        let (mocked, unplaced) = {
            let previews = preview::lock(&self.previews);
            let mocked = previews.open.as_ref().map(|open| open.mocked.clone());
            (mocked.unwrap_or_default(), previews.unplaced.clone())
        };
        lines
            .iter()
            .map(|l| {
                let (file, line, message) = self.placed(l, &mocked);
                // One whose line holds other text now would link the
                // object written there, not the one that logged it.
                let node = if file.is_empty() || line == 0 || unplaced.contains(l) {
                    String::new()
                } else {
                    let spans = trees
                        .entry(file.clone())
                        .or_insert_with(|| self.spans(&file));
                    spans
                        .as_deref()
                        .and_then(|spans| innermost(spans, line))
                        .unwrap_or_default()
                };
                Problem {
                    severity: if matches!(l.level.as_str(), "warning" | "warn") {
                        "warning"
                    } else {
                        "error"
                    }
                    .to_owned(),
                    message,
                    file,
                    line,
                    node,
                    ..Problem::default()
                }
            })
            .collect()
    }

    /// What the last design audit found, each on the object written where
    /// the app says it was made: after what was logged, which says why
    /// something does not show at all.
    fn design_problems(&mut self) -> Vec<Problem> {
        let Some(audit) = preview::lock(&self.previews).design.clone() else {
            return Vec::new();
        };
        self.audit_problems(audit)
    }

    /// `audit`'s findings, one problem each and in its order, each on the
    /// object written where the app says it was made. A caller that holds
    /// an audit places its findings with this rather than reading the
    /// preview's again, which a close between the two would have cleared.
    pub(crate) fn audit_problems(&mut self, audit: studio_core::quality::Audit) -> Vec<Problem> {
        let mut trees: std::collections::HashMap<String, Option<Vec<Written>>> =
            std::collections::HashMap::new();
        let store = self.session.store();
        let resolved: Vec<(String, u32)> = audit
            .findings
            .iter()
            .map(|f| {
                let file = f
                    .file
                    .clone()
                    .map_or_else(String::new, |file| store.resolved(&file).unwrap_or(file));
                (file, f.line.unwrap_or(0))
            })
            .collect();
        audit
            .findings
            .into_iter()
            .zip(resolved)
            .map(|(f, (file, line))| {
                let node = if file.is_empty() || line == 0 {
                    String::new()
                } else {
                    trees
                        .entry(file.clone())
                        .or_insert_with(|| self.spans(&file))
                        .as_deref()
                        .and_then(|spans| innermost(spans, line))
                        .unwrap_or_default()
                };
                Problem {
                    severity: f.severity,
                    message: f.message,
                    file,
                    line,
                    node,
                    code: f.code,
                    fix: f.fix,
                    points: f.points,
                }
            })
            .collect()
    }

    /// Where `said` is, its file as the store names the document, which is
    /// what a window opens and compares: a mock in its own directory, a
    /// link followed. A failure is looked for among the store's files too,
    /// as a project need be in no directory.
    fn placed(&self, said: &LogLine, mocked: &[Alias]) -> (String, u32, String) {
        let store = self.session.store();
        let found = if said.file.is_none() && said.compiler && said.level == "error" {
            place_among(&said.message, &|file| store.exists(&unmocked(file, mocked)))
        } else {
            None
        };
        let (file, line, message) = match found {
            Some((file, line, words)) => (Some(file), line, words),
            None => (said.file.clone(), said.line, said.message.as_str()),
        };
        let file = file.map_or_else(String::new, |file| {
            let file = unmocked(&file, mocked);
            store.resolved(&file).unwrap_or(file)
        });
        (file, line.unwrap_or(0), message.to_owned())
    }

    /// Each object of `doc` with the lines it is written on: handle, first
    /// line, last line, one-based. `None` for a file that is no document
    /// the session can read.
    fn spans(&mut self, doc: &str) -> Option<Vec<Written>> {
        let text = self.session.text(doc).ok()?.0.to_owned();
        let (tree, _) = self.session.tree(doc).ok()?;
        let line_of = |at: usize| text[..at.min(text.len())].matches('\n').count() + 1;
        Some(
            tree.iter()
                .map(|(h, n)| (h.clone(), line_of(n.start), line_of(n.end)))
                .collect(),
        )
    }

    /// `doc`'s root's states and the ways between them. Only interactions
    /// that set the root's state, or open a document, are its flow; one
    /// that sets another object's state is that object's.
    fn flow(&mut self, doc: &str) -> Option<Flow> {
        let root = Address::Path("root".to_owned());
        let (_, node) = self.session.resolve(doc, &root).ok()?;
        let variants = self.session.variants(doc, &root).ok()?;
        let interactions = self.session.interactions(doc, &root).ok()?;
        let (tree, _) = self.session.tree(doc).ok()?;
        let mut flow = Flow {
            states: std::iter::once(String::new())
                .chain(variants.states.into_iter().map(|s| s.name))
                .collect(),
            edges: Vec::new(),
        };
        for t in variants.transitions {
            flow.edges.push(Edge {
                kind: "transition".to_owned(),
                label: format!("{} to {}", t.from, t.to),
                from: t.from,
                to: t.to,
                trigger: String::new(),
                signal: String::new(),
            });
        }
        for i in interactions {
            let Interaction {
                trigger,
                trigger_id,
                signal,
                owner,
                state,
                open,
                ..
            } = i;
            let to = match (state, open) {
                (Some(state), _) if owner.is_some() && owner == node.id => state,
                (_, Some(open)) => open,
                _ => continue,
            };
            // A handler of the trigger's own is named by its signal; a
            // `TapHandler`'s is not.
            let own = tree.iter().any(|(h, n)| {
                *h == trigger && n.bindings.iter().any(|b| b.name == handler_name(&signal))
            });
            let name = trigger_id.unwrap_or_else(|| trigger.clone());
            let shown = if to.is_empty() { "base state" } else { &to };
            flow.edges.push(Edge {
                kind: "interaction".to_owned(),
                label: format!("{signal} {name} to {shown}"),
                from: "*".to_owned(),
                to,
                trigger,
                signal: if own { signal } else { String::new() },
            });
        }
        Some(flow)
    }

    /// The state of `doc`'s root that a window `width` wide turns on by
    /// its breakpoint. Only the condition `state_edit` writes for a
    /// breakpoint is read as one: any other `when` is the app's own logic,
    /// which only running it can answer.
    pub(crate) fn variant(&mut self, doc: &str, width: u32) -> Option<String> {
        let root = Address::Path("root".to_owned());
        let (_, node) = self.session.resolve(doc, &root).ok()?;
        let targets = self.session.breakpoints().ok()?;
        let condition = targets.condition(&targets.of_width(width).name, &node.id?)?;
        let variants = self.session.variants(doc, &root).ok()?;
        variants
            .states
            .into_iter()
            .find(|s| s.when.as_deref() == Some(condition.as_str()))
            .map(|s| s.name)
    }
}

/// The project's path of `file`: Ljós names a mocked module's files
/// `.aliases/<module>/`, wherever the project keeps them.
fn unmocked(file: &str, mocked: &[Alias]) -> String {
    file.strip_prefix(".aliases/")
        .and_then(|rest| rest.split_once('/'))
        .and_then(|(module, rest)| {
            let alias = mocked.iter().find(|a| a.module == module)?;
            Some(format!("{}/{rest}", alias.dir))
        })
        .unwrap_or_else(|| file.to_owned())
}

/// The object written on `line` that no other object written there is in:
/// the one that starts last among those around it.
fn innermost(spans: &[Written], line: u32) -> Option<String> {
    let line = line as usize;
    spans
        .iter()
        .filter(|(_, first, last)| *first <= line && line <= *last)
        .max_by_key(|(_, first, _)| *first)
        .map(|(h, ..)| h.clone())
}

/// The state `preview_state` is showing, which wins over a breakpoint's.
fn shown(previews: &preview::Previews) -> Option<String> {
    previews
        .open
        .as_ref()?
        .shown
        .as_ref()
        .map(|(_, s)| s.clone())
}

fn row(t: studio_core::theme::Token) -> TokenRow {
    let set = t.theme.is_some();
    let shown = |variant: &str| {
        t.theme
            .as_ref()
            .and_then(|theme| theme.get(variant))
            .or_else(|| t.module.get(variant))
            .and_then(Json::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let (light, dark, value) = if t.kind == "color" {
        (shown("light"), shown("dark"), String::new())
    } else {
        let value = t.theme.as_ref().unwrap_or(&t.module);
        (String::new(), String::new(), value.to_string())
    };
    TokenRow {
        token: t.token,
        kind: t.kind.to_owned(),
        light,
        dark,
        value,
        set,
    }
}

pub(crate) fn preview_of(previews: &preview::Previews) -> Option<Previewed> {
    let open = previews.open.as_ref()?;
    // The events since this preview started say how often it reloaded.
    let mut generation = 1;
    for event in previews.events.iter().rev() {
        match event {
            PreviewEvent::Reloaded { generation: g, .. } => {
                generation = g + 1;
                break;
            }
            PreviewEvent::Opened { .. } => break,
            _ => {}
        }
    }
    Some(Previewed {
        doc: open.doc.clone(),
        target: open.target.as_deref().map(frame_label).unwrap_or_default(),
        width: open.size.width,
        height: open.size.height,
        generation,
        clicks: open.clicks,
        state: match open.state {
            preview::State::Live => "live",
            preview::State::Mocked => "mocked",
        }
        .to_owned(),
        variant: String::new(),
        fit: match open.fit {
            preview::Fit::Screen => "screen",
            preview::Fit::Content => "content",
        }
        .to_owned(),
    })
}

/// A byte offset of `text` in UTF-16 units.
fn utf16(text: &str, byte: usize) -> usize {
    let mut end = byte.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].encode_utf16().count()
}

/// A path as a `file:` URL: what a path may hold and a URL may not is escaped,
/// and a drive's path starts with one more slash.
fn file_url(path: &std::path::Path) -> String {
    let path = path.to_string_lossy();
    // Only Windows's paths are divided by it; elsewhere a name may hold one.
    let path = if cfg!(windows) {
        path.replace('\\', "/")
    } else {
        path.into_owned()
    };
    let mut url = String::from("file://");
    if !path.starts_with('/') {
        url.push('/');
    }
    for byte in path.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' | b':' => {
                url.push(byte as char);
            }
            _ => url.push_str(&format!("%{byte:02X}")),
        }
    }
    url
}

#[cfg(test)]
mod tests {
    use super::file_url;
    use std::path::Path;

    #[test]
    fn a_path_is_written_as_a_url() {
        assert_eq!(
            file_url(Path::new("/a b/c#d?e.png")),
            "file:///a%20b/c%23d%3Fe.png"
        );
        #[cfg(windows)]
        assert_eq!(file_url(Path::new("C:\\p\\a.png")), "file:///C:/p/a.png");
        #[cfg(not(windows))]
        assert_eq!(file_url(Path::new("/a\\b.png")), "file:///a%5Cb.png");
    }
}
