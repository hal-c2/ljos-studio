//! `review` (MCP.md): design review comments pinned on a document's
//! objects, kept in Studio's sidecar. Reading them is inspecting; writing
//! them changes no document, but it is a change all the same, so it needs
//! `mutate`.

use std::sync::{Arc, Mutex};

use crate::schema::Answers;
use ljos_mcp_core::{
    CallCtx, Cap, SurfaceError, ToolAnnotations, ToolDef, ToolRegistry, denied, typed,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use studio_core::place::Rect;
use studio_core::{Address, CommentView, Note, Session, Source};

use crate::place_tools::placed_of;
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
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ReviewArgs {
    action: Action,
    /// The document (`add`; `list` filters by it).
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
    /// What `list` found, in the order the comments were made.
    #[serde(skip_serializing_if = "Option::is_none")]
    comments: Option<Vec<CommentOut>>,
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
        });
    }
    let at = u64::try_from(studio.timer.wall().as_millis()).unwrap_or(u64::MAX);
    let session = &mut studio.session;
    // A comment says who made it as the history does, by the client's name.
    let caller = crate::author(ctx);
    let author = a.author.as_deref().unwrap_or(&caller);
    let changed = match a.action {
        Action::List => unreachable!("answered above"),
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
    })
}

pub(crate) fn add(registry: ToolRegistry, studio: &Arc<Mutex<Studio>>) -> ToolRegistry {
    let studio = studio.clone();
    registry.with(
        ToolDef::new::<ReviewArgs>(
            NAME,
            "Comments pinned on objects, in `.studio/`, never the QML. To act on the open pins: `list` with `open`, edit only each one's object (`node`, `source`), then `resolve` it with `text` saying what you did. A pin follows its object; orphaned if that is removed.",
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
