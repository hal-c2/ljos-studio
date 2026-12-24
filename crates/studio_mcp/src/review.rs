//! `review` (MCP.md): design review comments pinned on a document's
//! objects, kept in Studio's sidecar. Reading them is inspecting; writing
//! them changes no document, but it is a change all the same, so it needs
//! `mutate`.

use std::sync::{Arc, Mutex};

use crate::schema::Answers;
use ljos_mcp_core::{
    CallCtx, Cap, ErrorCode, SurfaceError, ToolAnnotations, ToolDef, ToolRegistry, denied, typed,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use studio_core::place::Rect;
use studio_core::quality::{Band, Dimension, FULL, pinned_code};
use studio_core::{Address, CommentView, Note, Session, Source};

use crate::place_tools::placed_of;
use crate::preview;
use crate::preview_tools::preview_error;
use crate::{Studio, error, lock};

const NAME: &str = "review";

#[derive(Clone, Copy, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Action {
    Add,
    Reply,
    Resolve,
    Reopen,
    Delete,
    List,
    Critique,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ReviewArgs {
    action: Action,
    /// The document (`add`, `critique`; `list` filters by it).
    doc: Option<String>,
    /// The object (`add`; `list` filters by it, with `doc`).
    node: Option<Address>,
    /// The comment's id (`reply`, `resolve`, `reopen`, `delete`).
    comment: Option<String>,
    /// What the comment or reply says; with `resolve`, what was done.
    text: Option<String>,
    /// Who says it; the caller's own name if absent.
    author: Option<String>,
    /// `list` the unresolved ones only.
    #[serde(default)]
    open: bool,
    /// `list` with each object's box in the preview of `doc`.
    #[serde(default)]
    boxes: bool,
}

#[derive(Serialize, JsonSchema)]
struct AnchorOut {
    /// True of the text the comment was last placed in.
    path: String,
    line: usize,
    #[serde(rename = "type")]
    ty: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<String>,
}

/// The object's text as it is now: what an edit of it alone replaces.
#[derive(Serialize, JsonSchema)]
struct SourceOut {
    line: usize,
    column: usize,
    end_line: usize,
    /// Byte range, true of `generation`.
    start: usize,
    end: usize,
    generation: u64,
}

impl From<Source> for SourceOut {
    fn from(s: Source) -> Self {
        Self {
            line: s.line,
            column: s.column,
            end_line: s.end_line,
            start: s.start,
            end: s.end,
            generation: s.generation,
        }
    }
}

#[derive(Serialize, JsonSchema)]
struct NoteOut {
    #[serde(skip_serializing_if = "Option::is_none")]
    author: Option<String>,
    text: String,
    /// Milliseconds since the Unix epoch.
    at: u64,
}

#[derive(Serialize, JsonSchema)]
struct CommentOut {
    id: String,
    doc: String,
    /// The object's handle; absent once it is orphaned.
    #[serde(skip_serializing_if = "Option::is_none")]
    node: Option<String>,
    /// Where the object is, or last was.
    anchor: AnchorOut,
    /// Absent while it is orphaned or the document does not parse.
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<SourceOut>,
    /// The object's box in the preview, in window pixels (`boxes`).
    #[serde(rename = "box", skip_serializing_if = "Option::is_none")]
    placed: Option<Rect>,
    /// The object was taken out; the comment is kept.
    orphaned: bool,
    resolved: bool,
    /// The documents whose critiques find what a pin says.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    critiqued: Vec<String>,
    /// The comment, then its replies.
    thread: Vec<NoteOut>,
}

impl From<CommentView> for CommentOut {
    fn from(v: CommentView) -> Self {
        let c = v.comment;
        Self {
            id: c.id,
            doc: c.doc,
            node: v.node,
            anchor: AnchorOut {
                path: c.anchor.path,
                line: c.anchor.line,
                ty: c.anchor.ty,
                id: c.anchor.id,
            },
            source: None,
            placed: None,
            orphaned: c.orphaned,
            resolved: c.resolved,
            critiqued: c.critiqued,
            thread: c
                .thread
                .into_iter()
                .map(|n| NoteOut {
                    author: n.author,
                    text: n.text,
                    at: n.at,
                })
                .collect(),
        }
    }
}

#[derive(Serialize, JsonSchema)]
struct ReviewOut {
    /// The comment added, changed or deleted.
    #[serde(skip_serializing_if = "Option::is_none")]
    comment: Option<CommentOut>,
    /// What `list` found, in the order the comments were made; a
    /// `critique`'s open pins.
    #[serde(skip_serializing_if = "Option::is_none")]
    comments: Option<Vec<CommentOut>>,
    /// How a `critique` scored the design.
    #[serde(skip_serializing_if = "Option::is_none")]
    critique: Option<CritiqueOut>,
}

fn needs<T>(what: Option<T>, name: &str, action: &str) -> Result<T, SurfaceError> {
    what.ok_or_else(|| SurfaceError::invalid_argument(format!("`{action}` needs `{name}`")))
}

/// `view` as the tool answers it, with where its object is written now.
fn out(session: &mut Session, view: CommentView) -> CommentOut {
    let source = view
        .node
        .as_deref()
        .and_then(|node| session.source_of(&view.comment.doc, node));
    CommentOut {
        source: source.map(SourceOut::from),
        ..view.into()
    }
}

fn list(studio: &mut Studio, a: &ReviewArgs) -> Result<Vec<CommentOut>, SurfaceError> {
    let session = &mut studio.session;
    let node = match (&a.doc, &a.node) {
        (Some(doc), Some(node)) => Some(session.resolve(doc, node).map_err(error)?.0),
        (None, Some(_)) => {
            return Err(SurfaceError::invalid_argument(
                "an object is named within a `doc`",
            ));
        }
        _ => None,
    };
    if a.boxes && a.doc.is_none() {
        return Err(SurfaceError::invalid_argument(
            "`boxes` are of a preview: it needs `doc`",
        ));
    }
    let mut comments: Vec<CommentOut> = session
        .comments(a.doc.as_deref())
        .map_err(error)?
        .into_iter()
        .filter(|c| node.is_none() || c.node == node)
        .filter(|c| !(a.open && c.comment.resolved))
        .map(|c| out(session, c))
        .collect();
    if let (true, Some(doc)) = (a.boxes, &a.doc) {
        let mut nodes = Vec::new();
        for handle in comments.iter().filter_map(|c| c.node.clone()) {
            // One that cannot be found now, as while the text does not
            // parse, has no box.
            if !nodes.iter().any(|(h, _)| *h == handle)
                && let Ok(node) = studio.session.resolve(doc, &Address::Node(handle))
            {
                nodes.push(node);
            }
        }
        // No preview of it showing, one that runs older text, or one that
        // cannot say where its objects are: the comments are listed all the
        // same, without boxes.
        if !nodes.is_empty()
            && let Ok(Some(placed)) = placed_of(studio, doc, &nodes)
        {
            for c in &mut comments {
                c.placed = c
                    .node
                    .as_ref()
                    .and_then(|h| placed.get(h))
                    .map(|p| p.window);
            }
        }
    }
    Ok(comments)
}

fn review(studio: &Mutex<Studio>, ctx: &CallCtx, a: ReviewArgs) -> Result<ReviewOut, SurfaceError> {
    if a.action != Action::List && !ctx.caps.contains(Cap::Mutate) {
        return Err(denied(NAME, Cap::Mutate, ctx));
    }
    let mut studio = lock(studio);
    if a.action == Action::List {
        return Ok(ReviewOut {
            comment: None,
            comments: Some(list(&mut studio, &a)?),
            critique: None,
        });
    }
    let at = u64::try_from(studio.timer.wall().as_millis()).unwrap_or(u64::MAX);
    if a.action == Action::Critique {
        let doc = needs(a.doc, "doc", "critique")?;
        let (critique, comments) = critique(&mut studio, &doc, at)?;
        return Ok(ReviewOut {
            comment: None,
            comments: Some(comments),
            critique: Some(critique),
        });
    }
    let session = &mut studio.session;
    // A comment says who made it as the history does, by the client's name.
    let caller = crate::author(ctx);
    let author = a.author.as_deref().unwrap_or(&caller);
    let changed = match a.action {
        Action::List | Action::Critique => unreachable!("answered above"),
        Action::Add => {
            let doc = needs(a.doc, "doc", "add")?;
            let node = needs(a.node, "node", "add")?;
            let text = needs(a.text, "text", "add")?;
            session.comment_add(&doc, &node, &text, Some(author), at)
        }
        Action::Reply => {
            let id = needs(a.comment, "comment", "reply")?;
            let text = needs(a.text, "text", "reply")?;
            session.comment_reply(&id, &text, Some(author), at)
        }
        Action::Resolve | Action::Reopen => {
            let resolved = a.action == Action::Resolve;
            let name = if resolved { "resolve" } else { "reopen" };
            let id = needs(a.comment, "comment", name)?;
            let said = a.text.map(|text| Note {
                author: Some(author.to_owned()),
                text,
                at,
            });
            session.comment_resolve(&id, resolved, said)
        }
        Action::Delete => session.comment_delete(&needs(a.comment, "comment", "delete")?),
    };
    let changed = changed.map_err(error)?;
    Ok(ReviewOut {
        comment: Some(out(session, changed)),
        comments: None,
        critique: None,
    })
}

/// Who a critique's pins are by: how the next critique knows its own.
pub(crate) const CRITIC: &str = "critique";

#[derive(Serialize, JsonSchema)]
struct ScoreOut {
    /// `hierarchy`, `spacing`, `contrast`, `consistency` or `accessibility`.
    name: Dimension,
    /// `good` (hints at most), `fair` (warnings), `poor` (an error) or
    /// `not_checked` (none of its rules ran).
    band: Band,
    errors: usize,
    warnings: usize,
    hints: usize,
    /// Its rules the audit did not check.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    not_checked: Vec<String>,
}

#[derive(Serialize, JsonSchema)]
struct CritiqueOut {
    /// The looks the audit checked: always `full`.
    matrix: String,
    /// Every dimension, in this order: hierarchy, spacing, contrast,
    /// consistency, accessibility.
    dimensions: Vec<ScoreOut>,
    /// Pins made for what this critique found.
    filed: usize,
    /// What it found that an open pin of a critique already says.
    kept: usize,
    /// Open pins of this document's critiques it no longer finds, resolved,
    /// in whatever file they are; one another document's critique finds too
    /// stays open. None when the audit left findings out, as a pin's may be
    /// among them.
    resolved: usize,
    /// Findings on no object of the project (made in Rust, or about motion,
    /// words or the app's health): in the problems, not pinned.
    unpinned: usize,
}

/// Runs Ljós's design audit on the preview of `doc` in every look and files
/// what it found on the objects written there, as comments by
/// [`CRITIC`]; resolves the open pins of `doc`'s critiques it no longer
/// finds, in whatever file they are.
fn critique(
    studio: &mut Studio,
    doc: &str,
    at: u64,
) -> Result<(CritiqueOut, Vec<CommentOut>), SurfaceError> {
    let audit = {
        let previews = studio.previews.clone();
        let mut previews = preview::caught_up(&previews);
        match &previews.open {
            Some(open) if open.doc == doc => {}
            _ => {
                return Err(SurfaceError::new(
                    ErrorCode::NotActionable,
                    format!(
                        "a critique runs Ljós's design audit in a preview of `{doc}`: open one with `preview_open`"
                    ),
                )
                .with_details(json!({ "kind": "no_preview" })));
            }
        }
        // The audit's lines are of the text the preview runs; placed in the
        // session's newer text they would pin other objects.
        if previews.behind() {
            return Err(SurfaceError::new(
                ErrorCode::NotActionable,
                format!("the preview shows an older `{doc}`: its last reload failed"),
            )
            .with_details(json!({ "kind": "preview_behind" })));
        }
        previews.audit(FULL).map_err(preview_error)?.clone()
    };
    // The audit's findings, in its order, each on the object written where
    // the app says it was made: placed from the audit taken above, as a
    // preview closed since has no audit to read, and pins it still finds
    // would be resolved.
    let problems = studio.audit_problems(audit.clone());
    let session = &mut studio.session;
    // Each is (file, node, rule, pin text).
    let mut wanted: Vec<(String, String, String, String)> = Vec::new();
    let mut unpinned = 0;
    for (finding, problem) in audit.findings.iter().zip(&problems) {
        if Dimension::of(&finding.code).is_none() || problem.node.is_empty() {
            unpinned += 1;
            continue;
        }
        // The same rule on one object in several looks is one pin.
        if !wanted.iter().any(|(file, node, code, _)| {
            *file == problem.file && *node == problem.node && *code == finding.code
        }) {
            wanted.push((
                problem.file.clone(),
                problem.node.clone(),
                finding.code.clone(),
                finding.pin_text(),
            ));
        }
    }
    // The findings' files are named with links followed; a critique asked
    // under a link's name would otherwise mend its pins as another file's.
    let canonical = session
        .store()
        .resolved(doc)
        .unwrap_or_else(|_| doc.to_owned());
    // A pin is known by its object's handle only where the audit found
    // something, so only those files' comments are placed.
    let found: std::collections::BTreeSet<&str> =
        wanted.iter().map(|(file, ..)| file.as_str()).collect();
    for file in found {
        session.comments(Some(file)).map_err(error)?;
    }
    // Every critique's open pins, in whatever file: what this one mends may
    // be in a component it finds nothing more in. Those say what they are of
    // without their files being read.
    let open: Vec<CommentView> = session
        .comments_listed()
        .map_err(error)?
        .into_iter()
        .filter(|c| {
            !c.comment.resolved
                && c.comment.thread.first().and_then(|n| n.author.as_deref()) == Some(CRITIC)
        })
        .collect();
    let (mut filed, mut kept, mut resolved) = (0, 0, 0);
    let mut pins: Vec<String> = Vec::new();
    for (file, node, code, text) in &wanted {
        let said = open.iter().find(|c| {
            c.comment.doc == *file
                && c.node.as_deref() == Some(node)
                && c.comment.thread.first().and_then(|n| pinned_code(&n.text))
                    == Some(code.as_str())
        });
        match said {
            Some(c) => {
                if !c.comment.critiqued.contains(&canonical) {
                    session
                        .comment_critiqued(&c.comment.id, &canonical, true)
                        .map_err(error)?;
                }
                kept += 1;
                pins.push(c.comment.id.clone());
            }
            None => {
                let made = session
                    .comment_pin(
                        file,
                        &Address::Node(node.clone()),
                        text,
                        Some(CRITIC),
                        Some(&canonical),
                        at,
                    )
                    .map_err(error)?;
                filed += 1;
                pins.push(made.comment.id);
            }
        }
    }
    // An audit that left findings out may still find what an open pin says
    // among them: only a whole one says a pin was mended.
    let whole = audit.left_out == 0;
    for CommentView { comment: c, .. } in &open {
        // A pin made before pins named their document says only where it is.
        let of_doc = match c.critiqued.as_slice() {
            [] => c.doc == canonical,
            critiqued => critiqued.contains(&canonical),
        };
        if !whole || !of_doc || pins.contains(&c.id) {
            continue;
        }
        if c.critiqued.len() > 1 {
            session
                .comment_critiqued(&c.id, &canonical, false)
                .map_err(error)?;
            continue;
        }
        session
            .comment_resolve(
                &c.id,
                true,
                Some(Note {
                    author: Some(CRITIC.to_owned()),
                    text: "The critique no longer finds this.".to_owned(),
                    at,
                }),
            )
            .map_err(error)?;
        resolved += 1;
    }
    let mut docs: Vec<String> = vec![canonical];
    for (file, ..) in &wanted {
        if !docs.contains(file) {
            docs.push(file.clone());
        }
    }
    let mut comments = Vec::new();
    for d in &docs {
        for c in session.comments(Some(d)).map_err(error)? {
            if pins.contains(&c.comment.id) {
                comments.push(out(session, c));
            }
        }
    }
    let dimensions = audit
        .scores()
        .into_iter()
        .map(|s| ScoreOut {
            name: s.dimension,
            band: s.band,
            errors: s.errors,
            warnings: s.warnings,
            hints: s.hints,
            not_checked: s.not_checked,
        })
        .collect();
    Ok((
        CritiqueOut {
            matrix: audit.matrix,
            dimensions,
            filed,
            kept,
            resolved,
            unpinned,
        },
        comments,
    ))
}

pub(crate) fn add(registry: ToolRegistry, studio: &Arc<Mutex<Studio>>) -> ToolRegistry {
    let studio = studio.clone();
    registry.with(
        ToolDef::new::<ReviewArgs>(
            NAME,
            "Pins on objects, in `.studio/`, never the QML. To act on open pins: `list` with `open`, edit only each pin's object (`node`, `source`), then `resolve` it with `text` saying what you did. A pin follows its object, orphaned if that is removed. `critique` audits `doc`'s preview and pins each finding.",
        )
        .answers::<ReviewOut>()
        .requires(Cap::Inspect)
        .annotated(ToolAnnotations {
            read_only: false,
            destructive: true,
            idempotent: false,
            open_world: false,
        }),
        typed(move |ctx, a: ReviewArgs| review(&studio, ctx, a)),
    )
}
