//! Deterministic deck export (PDF and PPTX) for Ljós Studio.
//!
//! Renders each screen and declared QML `State` offscreen through `ljos render`
//! (with bundled fonts, no network, and a fixed virtual clock `--now`), then
//! packages the resulting PNGs, slide titles, and speaker notes (state
//! changes, Studio prototype flows, and open review comments) into a
//! deterministic PDF 1.4 or OOXML PPTX file.
//!
//! Identical project inputs always yield byte-for-byte identical PDF and PPTX
//! outputs (fixed timestamps, fixed object/entry order, deterministic
//! compression, no wall-clock metadata).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;

use ljos_mcp_core::{ErrorCode, SurfaceError};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use studio_core::{Address, Session};

use crate::export::{BlockFile, FileEntry, LeftOut};

/// Fixed RFC 3339 wall clock passed to `ljos render --now` so any time-based
/// binding in QML renders identically across runs.
#[cfg(feature = "native")]
const FIXED_NOW: &str = "2026-01-01T00:00:00Z";
/// Virtual settle time (ms) passed to `ljos render --settle`.
#[cfg(feature = "native")]
const SETTLE_MS: &str = "100";
/// Per-slide subprocess timeout so a stuck or infinite-loop QML document never
/// hangs an export.
#[cfg(feature = "native")]
const RENDER_TIMEOUT_SECS: u64 = 30;
/// Default deck viewport size when `size` is omitted and the entry document
/// declares no literal integer `width` and `height`.
pub(crate) const DEFAULT_SIZE: (u32, u32) = (1280, 720);
/// Minimum and maximum allowed side length for deck slide viewports.
const MIN_SIDE: u32 = 64;
const MAX_SIDE: u32 = 4096;

/// One slide (or PDF page) in an exported deck.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
pub struct SlideEntry {
    /// 1-based slide / page index.
    pub index: usize,
    /// Project-relative QML document path (e.g. `Main.qml`).
    pub doc: String,
    /// Declared QML `State` name, or absent for the screen's base state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    /// Object `id` owning `state` when it is not the document's root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// Slide / page title.
    pub title: String,
    /// Speaker notes assembled from state changes, prototype flows, and open
    /// review comments (omitted when `notes: false` or empty).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

// How a PDF deck lays out its pages. A PPTX deck has notes pages of its
// own and takes no layout. Its words are `//`: `tools/list` carries the
// schema, and every session pays for its bytes.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum DeckLayout {
    // One slide filling each page, a few lines of its notes below it.
    #[default]
    Slides,
    // One slide to a page shown smaller, its notes whole beside it: what
    // an audience takes away or a speaker reads from.
    Handout,
}

/// What planning a deck discovers before anything is rendered or written.
#[derive(Clone, Debug)]
pub(crate) struct DeckPlan {
    pub slides: Vec<SlideEntry>,
    /// The screens the slides are of, in the deck's order.
    pub screens: Vec<String>,
    pub width: u32,
    pub height: u32,
    pub left_out: Vec<LeftOut>,
}

/// One rendered slide ready to be encoded into PDF or PPTX.
#[cfg(feature = "native")]
#[derive(Clone, Debug)]
pub(crate) struct RenderedSlide {
    pub entry: SlideEntry,
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// Root types that hold data, timers, or logic rather than a visual screen.
const NON_VISUAL_ROOTS: &[&str] = &[
    "Action",
    "Binding",
    "Component",
    "Connections",
    "FontLoader",
    "ListElement",
    "JsonListModel",
    "ListModel",
    "MediaPlayer",
    "NumberAnimation",
    "ParallelAnimation",
    "PropertyAnimation",
    "PropertyChanges",
    "QtObject",
    "SequentialAnimation",
    "Settings",
    "Shortcut",
    "SoundEffect",
    "State",
    "StateGroup",
    "Timer",
    "Transition",
];

fn refused(code: ErrorCode, kind: &str, message: impl Into<String>) -> SurfaceError {
    SurfaceError::new(code, message).with_details(json!({ "kind": kind }))
}

/// Parses `"WxH"` (e.g. `"1280x720"`) with strict bounds.
pub(crate) fn parse_size(text: &str) -> Result<(u32, u32), SurfaceError> {
    let bad = || {
        refused(
            ErrorCode::InvalidArgument,
            "bad_size",
            format!(
                "`{text}` is not a valid deck size such as `1280x720` (each side {MIN_SIDE}..={MAX_SIDE})"
            ),
        )
    };
    let (w, h) = text.split_once(['x', 'X']).ok_or_else(bad)?;
    let side = |s: &str| {
        s.trim()
            .parse::<u32>()
            .ok()
            .filter(|v| (MIN_SIDE..=MAX_SIDE).contains(v))
            .ok_or_else(bad)
    };
    Ok((side(w)?, side(h)?))
}

/// Resolves the deck viewport size: explicit `size`, else the entry root's
/// literal integer `width` and `height` if both are in range, else `1280x720`.
fn resolve_size(
    session: &mut Session,
    entry: &str,
    given: Option<&str>,
) -> Result<(u32, u32), SurfaceError> {
    if let Some(size) = given {
        return parse_size(size);
    }
    if let Ok((tree, _)) = session.tree(entry)
        && let Some((_, root)) = tree.first()
    {
        let mut w = None;
        let mut h = None;
        for b in &root.bindings {
            if b.name == "width" {
                w = b.value.trim().parse::<u32>().ok();
            } else if b.name == "height" {
                h = b.value.trim().parse::<u32>().ok();
            }
        }
        if let (Some(w), Some(h)) = (w, h)
            && (MIN_SIDE..=MAX_SIDE).contains(&w)
            && (MIN_SIDE..=MAX_SIDE).contains(&h)
        {
            return Ok((w, h));
        }
    }
    Ok(DEFAULT_SIZE)
}

/// Human-readable slide title from a project-relative document path and
/// optional state/owner.
pub(crate) fn slide_title(doc: &str, owner: Option<&str>, state: Option<&str>) -> String {
    let base = studio_core::files::stem(doc);
    match (owner, state) {
        (None, None) => base.to_owned(),
        (None, Some(st)) => format!("{base} \u{2014} {st}"),
        (Some(id), Some(st)) => format!("{base} \u{2014} {id}: {st}"),
        (Some(id), None) => format!("{base} ({id})"),
    }
}

/// Resolves a flow's target against `from_doc`'s directory, as QML resolves
/// a relative URL against the document that names it: `./detail/Detail.qml`
/// from `screens/Main.qml` is `screens/detail/Detail.qml`. A target that
/// starts with `/` or names a scheme (`qrc:`, `file:`) is not joined.
fn resolve_flow_doc(from_doc: &str, target: &str) -> String {
    if target.starts_with('/') || target.contains(':') {
        return target.to_owned();
    }
    let parent = Path::new(from_doc)
        .parent()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default();
    let mut parts: Vec<&str> = parent.split('/').filter(|p| !p.is_empty()).collect();
    for part in target.split('/') {
        match part {
            "" | "." => {}
            // Above the project root: it names no screen of this project.
            ".." => {
                if parts.pop().is_none() {
                    return target.to_owned();
                }
            }
            part => parts.push(part),
        }
    }
    parts.join("/")
}

/// Plans all slides in deterministic order for a PDF or PPTX deck export.
#[allow(clippy::too_many_arguments)]
pub(crate) fn plan_deck(
    session: &mut Session,
    entry: &str,
    files: &[FileEntry],
    blocks: &[BlockFile],
    mut left_out: Vec<LeftOut>,
    screens: Option<&[String]>,
    size: Option<&str>,
    include_states: bool,
    include_notes: bool,
) -> Result<DeckPlan, SurfaceError> {
    // Entry must exist and parse cleanly as QML.
    session.tree(entry).map_err(crate::error)?;

    let (width, height) = resolve_size(session, entry, size)?;
    let viewport = format!("{width}x{height}");

    let block_files: BTreeSet<&str> = blocks.iter().map(|b| b.file.as_str()).collect();
    // A `.qml` file with a `.ljos` namesake beside it is not the type of
    // that name, which the `.ljos` one is (`files::left_out`): no screen.
    let shadowed = |doc: &str| {
        studio_core::files::split(doc).is_some_and(|(stem, dialect)| {
            dialect == studio_core::files::Dialect::Qml
                && files
                    .iter()
                    .any(|f| f.path == studio_core::files::Dialect::Ljos.file_name(stem))
        })
    };
    let project_qml: BTreeSet<String> = files
        .iter()
        .filter(|f| studio_core::files::is_component_file(&f.path))
        .map(|f| f.path.clone())
        .collect();

    let ordered_screens: Vec<String> = if let Some(explicit) = screens {
        if explicit.is_empty() {
            return Err(refused(
                ErrorCode::InvalidArgument,
                "no_screens",
                "`screens` must name at least one `.qml` or `.ljos` document",
            ));
        }
        let mut seen = BTreeSet::new();
        let mut list = Vec::with_capacity(explicit.len());
        for raw in explicit {
            let doc = session.canonical(raw).map_err(|_| {
                refused(
                    ErrorCode::InvalidArgument,
                    "no_entry",
                    format!("`{raw}` is not a document in this project"),
                )
            })?;
            if !project_qml.contains(&doc) {
                return Err(refused(
                    ErrorCode::InvalidArgument,
                    "no_entry",
                    format!("`{raw}` is not a document in this project"),
                ));
            }
            session.tree(&doc).map_err(crate::error)?;
            if seen.insert(doc.clone()) {
                list.push(doc);
            }
        }
        list
    } else {
        // Automatic screen discovery: visual QML documents outside blocks/mocks/build.
        let mut candidates = BTreeSet::new();
        for doc in &project_qml {
            if doc == entry {
                candidates.insert(doc.clone());
                continue;
            }
            if shadowed(doc) {
                let read =
                    studio_core::files::Dialect::Ljos.file_name(studio_core::files::stem(doc));
                let read = read.rsplit('/').next().unwrap_or(&read);
                left_out.push(LeftOut {
                    path: doc.clone(),
                    why: format!("`{read}` is read in its place"),
                });
                continue;
            }
            if block_files.contains(doc.as_str()) {
                left_out.push(LeftOut {
                    path: doc.clone(),
                    why: "block module component (pass in `screens` to include)".to_owned(),
                });
                continue;
            }
            match session.tree(doc) {
                Ok((tree, _)) => {
                    let is_non_visual = tree
                        .first()
                        .is_some_and(|(_, root)| NON_VISUAL_ROOTS.contains(&root.ty.as_str()));
                    if is_non_visual {
                        left_out.push(LeftOut {
                            path: doc.clone(),
                            why: "non-visual component (not a screen)".to_owned(),
                        });
                    } else {
                        candidates.insert(doc.clone());
                    }
                }
                Err(_) => {
                    left_out.push(LeftOut {
                        path: doc.clone(),
                        why: "QML document did not parse".to_owned(),
                    });
                }
            }
        }

        // Deterministic screen order: entry first, then BFS over Studio flows,
        // then any remaining screens in lexicographical order.
        let mut ordered = Vec::with_capacity(candidates.len());
        let mut visited = BTreeSet::new();
        let mut queue = VecDeque::new();
        if candidates.contains(entry) {
            visited.insert(entry.to_owned());
            queue.push_back(entry.to_owned());
        }
        while let Some(doc) = queue.pop_front() {
            ordered.push(doc.clone());
            if let Ok(mut interactions) = session.interactions(&doc, &Address::Path("root".into()))
            {
                interactions.sort_by(|a, b| {
                    (a.open.as_deref(), a.trigger_id.as_deref(), &a.signal).cmp(&(
                        b.open.as_deref(),
                        b.trigger_id.as_deref(),
                        &b.signal,
                    ))
                });
                for flow in interactions {
                    if let Some(target) = flow.open {
                        let next = resolve_flow_doc(&doc, &target);
                        if candidates.contains(&next) && visited.insert(next.clone()) {
                            queue.push_back(next);
                        }
                    }
                }
            }
        }
        for doc in candidates {
            if visited.insert(doc.clone()) {
                ordered.push(doc);
            }
        }
        ordered
    };

    left_out.sort_by(|a, b| a.path.cmp(&b.path).then(a.why.cmp(&b.why)));

    // Collect open review comments once per document (deterministic order by id).
    let mut comments_by_doc: BTreeMap<String, Vec<String>> = BTreeMap::new();
    if include_notes && let Ok(mut comments) = session.comments(None) {
        comments.sort_by(|a, b| a.comment.id.cmp(&b.comment.id));
        for view in comments {
            if view.comment.resolved || view.comment.thread.is_empty() {
                continue;
            }
            let first = &view.comment.thread[0];
            let author = first.author.as_deref().unwrap_or("reviewer");
            let mut line = format!(
                "Review ({}, {}): {}",
                view.comment.id,
                author,
                collapse_ws(&first.text)
            );
            for reply in &view.comment.thread[1..] {
                let ra = reply.author.as_deref().unwrap_or("reviewer");
                line.push_str(&format!(" | {ra}: {}", collapse_ws(&reply.text)));
            }
            comments_by_doc
                .entry(view.comment.doc.clone())
                .or_default()
                .push(line);
        }
    }

    let mut slides = Vec::new();
    for doc in &ordered_screens {
        let flow_lines = if include_notes {
            collect_flow_notes(session, doc)
        } else {
            Vec::new()
        };
        let review_lines = comments_by_doc.get(doc).cloned().unwrap_or_default();

        // Base state slide.
        let base_notes = if include_notes {
            Some(build_notes(
                doc,
                None,
                None,
                &viewport,
                None,
                &[],
                &flow_lines,
                &review_lines,
            ))
        } else {
            None
        };
        slides.push(SlideEntry {
            index: slides.len() + 1,
            doc: doc.clone(),
            state: None,
            owner: None,
            title: slide_title(doc, None, None),
            notes: base_notes,
        });

        if !include_states {
            continue;
        }

        // Declared QML states on root and any id-bearing child objects.
        let (tree, _) = session.tree(doc).map_err(crate::error)?;
        for (handle, node) in tree {
            let is_root = node.path.0.is_empty();
            let owner = if is_root {
                None
            } else if let Some(id) = node.id {
                Some(id)
            } else {
                continue;
            };
            let Ok(variants) = session.variants(doc, &Address::Node(handle)) else {
                continue;
            };
            for st in variants.states {
                if st.name.is_empty() {
                    continue;
                }
                let change_lines: Vec<String> = st
                    .changes
                    .iter()
                    .map(|c| {
                        format!(
                            "Change: {}.{} = {}",
                            c.target,
                            c.name,
                            collapse_ws(&c.value)
                        )
                    })
                    .collect();
                let notes = if include_notes {
                    Some(build_notes(
                        doc,
                        owner.as_deref(),
                        Some(&st.name),
                        &viewport,
                        st.when.as_deref(),
                        &change_lines,
                        &flow_lines,
                        &review_lines,
                    ))
                } else {
                    None
                };
                slides.push(SlideEntry {
                    index: slides.len() + 1,
                    doc: doc.clone(),
                    state: Some(st.name.clone()),
                    owner: owner.clone(),
                    title: slide_title(doc, owner.as_deref(), Some(&st.name)),
                    notes,
                });
            }
        }
    }

    Ok(DeckPlan {
        slides,
        screens: ordered_screens,
        width,
        height,
        left_out,
    })
}

fn collapse_ws(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn collect_flow_notes(session: &mut Session, doc: &str) -> Vec<String> {
    let Ok(mut flows) = session.interactions(doc, &Address::Path("root".into())) else {
        return Vec::new();
    };
    flows.sort_by(|a, b| {
        (
            a.trigger_id.as_deref().unwrap_or(""),
            &a.signal,
            a.open.as_deref().unwrap_or(""),
            a.state.as_deref().unwrap_or(""),
        )
            .cmp(&(
                b.trigger_id.as_deref().unwrap_or(""),
                &b.signal,
                b.open.as_deref().unwrap_or(""),
                b.state.as_deref().unwrap_or(""),
            ))
    });
    flows
        .into_iter()
        .filter_map(|f| {
            let from = f.trigger_id.unwrap_or(f.trigger);
            if let Some(open) = f.open {
                Some(format!("Flow: {from} ({}) -> open {open}", f.signal))
            } else if let Some(state) = f.state {
                let target = if state.is_empty() {
                    "base".to_owned()
                } else if let Some(owner) = f.owner {
                    format!("{owner}.{state}")
                } else {
                    state
                };
                Some(format!("Flow: {from} ({}) -> state {target}", f.signal))
            } else {
                None
            }
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn build_notes(
    doc: &str,
    owner: Option<&str>,
    state: Option<&str>,
    viewport: &str,
    when: Option<&str>,
    changes: &[String],
    flows: &[String],
    reviews: &[String],
) -> String {
    let state_label = match (owner, state) {
        (None, None) => "base".to_owned(),
        (None, Some(st)) => st.to_owned(),
        (Some(id), Some(st)) => format!("{id}.{st}"),
        (Some(id), None) => format!("{id} (base)"),
    };
    let mut lines = vec![format!(
        "Screen: {doc} | State: {state_label} | Viewport: {viewport}"
    )];
    if let Some(cond) = when {
        lines.push(format!("Condition: {}", collapse_ws(cond)));
    }
    lines.extend(changes.iter().cloned());
    lines.extend(flows.iter().cloned());
    lines.extend(reviews.iter().cloned());
    lines.join("\n")
}

/// Rewrites an in-memory QML source string so that `owner` (or root when
/// `None`) starts in `state_name`, stripping any `when:` conditions on that
/// object's states so breakpoint or interaction bindings cannot override the
/// exported state.
#[cfg(any(feature = "native", test))]
pub(crate) fn qml_for_state(
    doc: &str,
    source: &str,
    owner: Option<&str>,
    state_name: &str,
) -> Result<String, SurfaceError> {
    let store = studio_core::MemStore::new([(doc.to_owned(), source.to_owned())]);
    let mut session = Session::open(Box::new(store));
    let addr = match owner {
        Some(id) => Address::Id(id.to_owned()),
        None => Address::Path("root".to_owned()),
    };
    let variants = session.variants(doc, &addr).map_err(crate::error)?;
    let mut ops = Vec::new();
    for st in variants.states {
        if st.when.is_some() {
            ops.push(studio_core::Op::State {
                node: addr.clone(),
                edit: studio_core::StateEdit::When {
                    name: st.name,
                    when: None,
                },
            });
        }
    }
    let quoted = serde_json::to_string(state_name).expect("string serializes as JSON string");
    ops.push(studio_core::Op::SetBinding {
        node: addr,
        name: "state".to_owned(),
        value: quoted,
    });
    let generation = session.generation(doc).map_err(crate::error)?;
    session
        .edit_many(doc, Some(generation), &ops, "deck export", false)
        .map_err(crate::error)?;
    let (text, _) = session.text(doc).map_err(crate::error)?;
    Ok(text.to_owned())
}

/// Rewrites an in-memory QML source string so that every object declaring
/// named states starts in its default state: the `when:` conditions on
/// those states are stripped and `state` is cleared, so a binding that
/// holds at the export viewport cannot show a named state on the slide
/// labelled `base`. `None` when nothing selects a state on its own.
#[cfg(any(feature = "native", test))]
pub(crate) fn qml_for_base(doc: &str, source: &str) -> Result<Option<String>, SurfaceError> {
    let store = studio_core::MemStore::new([(doc.to_owned(), source.to_owned())]);
    let mut session = Session::open(Box::new(store));
    let (tree, _) = session.tree(doc).map_err(crate::error)?;
    let mut ops = Vec::new();
    for (_, node) in tree {
        let addr = Address::Path(node.path.to_string());
        let Ok(variants) = session.variants(doc, &addr) else {
            continue;
        };
        // An instance's `state` with no states of its own here configures
        // that component; it is part of the screen as designed.
        if !variants.states.iter().any(|st| !st.name.is_empty()) {
            continue;
        }
        let mut selects = node.bindings.iter().any(|b| b.name == "state");
        for st in variants.states {
            if st.name.is_empty() || st.when.is_none() {
                continue;
            }
            selects = true;
            ops.push(studio_core::Op::State {
                node: addr.clone(),
                edit: studio_core::StateEdit::When {
                    name: st.name,
                    when: None,
                },
            });
        }
        if selects {
            ops.push(studio_core::Op::SetBinding {
                node: addr,
                name: "state".to_owned(),
                value: "\"\"".to_owned(),
            });
        }
    }
    if ops.is_empty() {
        return Ok(None);
    }
    let generation = session.generation(doc).map_err(crate::error)?;
    session
        .edit_many(doc, Some(generation), &ops, "deck export", false)
        .map_err(crate::error)?;
    let (text, _) = session.text(doc).map_err(crate::error)?;
    Ok(Some(text.to_owned()))
}

// ============================================================================
// SHA-256 (FIPS 180-4, pure Rust, zero unsafe, zero external crates)
// ============================================================================

/// Computes lowercase hex SHA-256 of `data`.
#[cfg(any(feature = "native", test))]
pub(crate) fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity((data.len() + 9).div_ceil(64) * 64);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (i, word) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = String::with_capacity(64);
    for word in h {
        use std::fmt::Write;
        let _ = write!(&mut out, "{word:08x}");
    }
    out
}

// ============================================================================
// Native rendering & PDF / PPTX encoding
// ============================================================================

#[cfg(feature = "native")]
pub(crate) mod native {
    use super::*;

    use crate::export::LinkEntry;

    use std::fs;
    use std::io::{Read, Write};
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    use flate2::Compression;
    use flate2::write::{DeflateEncoder, ZlibEncoder};

    /// A clean temporary copy of the project's files to render a deck from,
    /// taken while the project is held so the slides show the files their
    /// plan was made from. It never touches the project or wakes its file
    /// watchers. The project's directory links (`links`) are made there too,
    /// so a screen reads a file through the same alias it does in the project.
    pub(crate) fn stage(
        root: &Path,
        project_files: &[FileEntry],
        links: &[LinkEntry],
    ) -> Result<tempfile::TempDir, SurfaceError> {
        let stage = tempfile::tempdir()
            .map_err(|e| SurfaceError::new(ErrorCode::Internal, format!("staging deck: {e}")))?;
        let stage_root = stage.path().join("project");
        fs::create_dir_all(&stage_root).map_err(|e| {
            SurfaceError::new(ErrorCode::Internal, format!("creating staging dir: {e}"))
        })?;
        crate::export::stage_links(root, &stage_root, project_files, links, copy_writable)?;
        for entry in project_files {
            copy_writable(&root.join(&entry.path), &stage_root.join(&entry.path))?;
        }
        Ok(stage)
    }

    /// Renders every planned slide offscreen from a [`stage`]d copy of the
    /// project using `ljos render`.
    pub(crate) fn render_slides(
        stage: &Path,
        plan: &DeckPlan,
        ljos: &Path,
    ) -> Result<Vec<RenderedSlide>, SurfaceError> {
        let stage_root = stage.join("project");
        let out_dir = stage.join("frames");
        fs::create_dir_all(&out_dir).map_err(|e| {
            SurfaceError::new(ErrorCode::Internal, format!("creating frame dir: {e}"))
        })?;

        let size_arg = format!("{}x{}", plan.width, plan.height);
        let mut rendered = Vec::with_capacity(plan.slides.len());

        for slide in &plan.slides {
            let failed = |e: SurfaceError| {
                if e.code == ErrorCode::Unavailable {
                    e
                } else {
                    SurfaceError::new(
                        e.code,
                        format!(
                            "rendering slide {} ({}): {}",
                            slide.index, slide.title, e.message
                        ),
                    )
                    .with_details(json!({
                        "kind": "render_failed",
                        "slide": slide.index,
                        "doc": slide.doc,
                        "state": slide.state,
                    }))
                }
            };
            let doc_path = stage_root.join(&slide.doc);
            let original = fs::read_to_string(&doc_path).map_err(|e| {
                SurfaceError::new(ErrorCode::Internal, format!("{}: {e}", doc_path.display()))
            })?;
            let staged = match &slide.state {
                Some(state_name) => Some(qml_for_state(
                    &slide.doc,
                    &original,
                    slide.owner.as_deref(),
                    state_name,
                )?),
                None => qml_for_base(&slide.doc, &original)?,
            };
            if let Some(text) = &staged {
                fs::write(&doc_path, text).map_err(|e| {
                    SurfaceError::new(ErrorCode::Internal, format!("{}: {e}", doc_path.display()))
                })?;
            }

            let png_path = out_dir.join(format!("slide-{:04}.png", slide.index));
            let result = run_ljos_render(ljos, &stage_root, &slide.doc, &size_arg, &png_path);

            // The next slide starts from the original staged QML; one that
            // could not be put back would render from damaged source.
            if staged.is_some()
                && let Err(e) = fs::write(&doc_path, &original)
            {
                return Err(match result {
                    Err(render) => failed(render),
                    Ok(_) => SurfaceError::new(
                        ErrorCode::Internal,
                        format!(
                            "restoring {} after slide {}: {e}",
                            doc_path.display(),
                            slide.index
                        ),
                    ),
                });
            }

            let png = result.map_err(failed)?;

            let (img_w, img_h) = png_dimensions(&png)?;
            rendered.push(RenderedSlide {
                entry: slide.clone(),
                png,
                width: img_w,
                height: img_h,
            });
        }

        Ok(rendered)
    }

    /// Copies `src` to `dst` as a new file of the staging copy's own: unlike
    /// `fs::copy` it leaves the source's mode behind, so a read-only screen
    /// can still be rewritten for a state slide.
    fn copy_writable(src: &Path, dst: &Path) -> Result<(), SurfaceError> {
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent).map_err(|e| {
                SurfaceError::new(ErrorCode::Internal, format!("{}: {e}", parent.display()))
            })?;
        }
        let mut from = fs::File::open(src).map_err(|e| {
            SurfaceError::new(ErrorCode::Internal, format!("{}: {e}", src.display()))
        })?;
        let mut to = fs::File::create(dst).map_err(|e| {
            SurfaceError::new(ErrorCode::Internal, format!("{}: {e}", dst.display()))
        })?;
        std::io::copy(&mut from, &mut to).map_err(|e| {
            SurfaceError::new(ErrorCode::Internal, format!("{}: {e}", src.display()))
        })?;
        Ok(())
    }

    fn run_ljos_render(
        ljos: &Path,
        stage_root: &Path,
        entry: &str,
        size: &str,
        out_png: &Path,
    ) -> Result<Vec<u8>, SurfaceError> {
        let mut child = Command::new(ljos)
            .arg("render")
            .arg(stage_root)
            .arg("--entry")
            .arg(entry)
            .arg("--size")
            .arg(size)
            .arg("--settle")
            .arg(SETTLE_MS)
            .arg("--now")
            .arg(FIXED_NOW)
            .arg("--out")
            .arg(out_png)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    refused(
                        ErrorCode::Unavailable,
                        "no_ljos",
                        format!(
                            "`{}` was not found: deck export needs `ljos` (set `LJOS` or pass `--ljos`)",
                            ljos.display()
                        ),
                    )
                } else {
                    SurfaceError::new(
                        ErrorCode::Unavailable,
                        format!("could not run `{}`: {e}", ljos.display()),
                    )
                    .with_details(json!({ "kind": "no_ljos" }))
                }
            })?;

        let mut stdout_pipe = child.stdout.take();
        let mut stderr_pipe = child.stderr.take();
        let out_thread = std::thread::spawn(move || {
            let mut buf = String::new();
            if let Some(mut p) = stdout_pipe.take() {
                let _ = p.read_to_string(&mut buf);
            }
            buf
        });
        let err_thread = std::thread::spawn(move || {
            let mut buf = String::new();
            if let Some(mut p) = stderr_pipe.take() {
                let _ = p.read_to_string(&mut buf);
            }
            buf
        });

        let deadline = Instant::now() + Duration::from_secs(RENDER_TIMEOUT_SECS);
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => {
                    if Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        let _ = out_thread.join();
                        let _ = err_thread.join();
                        return Err(refused(
                            ErrorCode::Internal,
                            "render_timeout",
                            format!(
                                "`ljos render` timed out after {RENDER_TIMEOUT_SECS}s on `{entry}`"
                            ),
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(e) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = out_thread.join();
                    let _ = err_thread.join();
                    return Err(SurfaceError::new(
                        ErrorCode::Internal,
                        format!("waiting on `ljos render`: {e}"),
                    ));
                }
            }
        };

        let stdout = out_thread.join().unwrap_or_default();
        let stderr = err_thread.join().unwrap_or_default();

        if !status.success() {
            let reason = parse_render_error(&stdout)
                .or_else(|| {
                    let s = stderr.trim();
                    (!s.is_empty()).then(|| s.to_owned())
                })
                .unwrap_or_else(|| format!("`ljos render` exited with {status}"));
            return Err(SurfaceError::new(ErrorCode::Internal, reason));
        }

        fs::read(out_png).map_err(|e| {
            SurfaceError::new(
                ErrorCode::Internal,
                format!("reading rendered PNG {}: {e}", out_png.display()),
            )
        })
    }

    fn parse_render_error(stdout: &str) -> Option<String> {
        let v: serde_json::Value = serde_json::from_str(stdout.trim()).ok()?;
        if let Some(err) = v.get("error").and_then(|e| e.as_str())
            && !err.is_empty()
        {
            return Some(err.to_owned());
        }
        None
    }

    fn png_dimensions(png_bytes: &[u8]) -> Result<(u32, u32), SurfaceError> {
        let decoder = png::Decoder::new(std::io::Cursor::new(png_bytes));
        let reader = decoder.read_info().map_err(|e| {
            SurfaceError::new(ErrorCode::Internal, format!("invalid rendered PNG: {e}"))
        })?;
        let info = reader.info();
        Ok((info.width, info.height))
    }

    /// Decodes a PNG into 8-bit RGB24 pixels composited over a solid white
    /// background (so transparent QML roots render crisply in PDF).
    fn png_to_rgb24(png_bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), SurfaceError> {
        let mut decoder = png::Decoder::new(std::io::Cursor::new(png_bytes));
        decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = decoder
            .read_info()
            .map_err(|e| SurfaceError::new(ErrorCode::Internal, format!("decoding PNG: {e}")))?;
        let mut buf = vec![0u8; reader.output_buffer_size().unwrap_or(0)];
        let info = reader.next_frame(&mut buf).map_err(|e| {
            SurfaceError::new(ErrorCode::Internal, format!("reading PNG frame: {e}"))
        })?;
        let pixels = &buf[..info.buffer_size()];
        let w = info.width;
        let h = info.height;
        let mut rgb = Vec::with_capacity((w as usize) * (h as usize) * 3);
        match info.color_type {
            png::ColorType::Rgb => rgb.extend_from_slice(pixels),
            png::ColorType::Rgba => {
                for px in pixels.as_chunks::<4>().0 {
                    let a = u16::from(px[3]);
                    let inv = 255 - a;
                    let r = ((u16::from(px[0]) * a + 255 * inv + 127) / 255) as u8;
                    let g = ((u16::from(px[1]) * a + 255 * inv + 127) / 255) as u8;
                    let b = ((u16::from(px[2]) * a + 255 * inv + 127) / 255) as u8;
                    rgb.push(r);
                    rgb.push(g);
                    rgb.push(b);
                }
            }
            png::ColorType::Grayscale => {
                for &g in pixels {
                    rgb.extend_from_slice(&[g, g, g]);
                }
            }
            png::ColorType::GrayscaleAlpha => {
                for px in pixels.as_chunks::<2>().0 {
                    let a = u16::from(px[1]);
                    let inv = 255 - a;
                    let v = ((u16::from(px[0]) * a + 255 * inv + 127) / 255) as u8;
                    rgb.extend_from_slice(&[v, v, v]);
                }
            }
            png::ColorType::Indexed => {
                return Err(SurfaceError::new(
                    ErrorCode::Internal,
                    "unexpected indexed PNG after EXPAND",
                ));
            }
        }
        Ok((w, h, rgb))
    }

    // ------------------------------------------------------------------------
    // Deterministic PDF 1.4 Writer
    // ------------------------------------------------------------------------

    /// How wide a handout page's slide is drawn, in points of the 960 pt
    /// page: a little over half, which leaves the notes a column of their own.
    const HANDOUT_SLIDE_W: f64 = 520.0;

    /// Encodes rendered slides into a deterministic 16:9 widescreen PDF 1.4
    /// document (`960 x 540` pt = `13.333" x 7.5"`).
    pub(crate) fn encode_pdf(
        deck_title: &str,
        slides: &[RenderedSlide],
        layout: DeckLayout,
    ) -> Result<Vec<u8>, SurfaceError> {
        const PAGE_W: f64 = 960.0;
        const PAGE_H: f64 = 540.0;

        let n = slides.len();
        let total_objs = 5 + 4 * n;
        let mut objects: Vec<Vec<u8>> = Vec::with_capacity(total_objs);
        // The footer shows a few lines of the notes; the whole of them goes
        // in a note annotation on the page, numbered after every page's own
        // three objects so those keep their numbers.
        let mut annotations: Vec<Vec<u8>> = Vec::new();

        // Obj 1: Catalog
        objects.push(b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());

        // Obj 2: Pages
        let kids: Vec<String> = (0..n).map(|k| format!("{} 0 R", 8 + 3 * k)).collect();
        objects.push(
            format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids.join(" "), n).into_bytes(),
        );

        // Obj 3: Helvetica
        objects.push(
            b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"
                .to_vec(),
        );
        // Obj 4: Helvetica-Bold
        objects.push(
            b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold /Encoding /WinAnsiEncoding >>"
                .to_vec(),
        );
        // Obj 5: Info (deterministic — no CreationDate / ModDate)
        objects.push(
            format!(
                "<< /Title {} /Creator (Ljos Studio) /Producer (Ljos Studio) >>",
                pdf_literal_string(deck_title)
            )
            .into_bytes(),
        );

        for (k, slide) in slides.iter().enumerate() {
            let im_id = 6 + 3 * k;
            let content_id = 7 + 3 * k;

            let (img_w, img_h, rgb) = png_to_rgb24(&slide.png)?;
            let mut z = ZlibEncoder::new(Vec::new(), Compression::default());
            z.write_all(&rgb).map_err(|e| {
                SurfaceError::new(ErrorCode::Internal, format!("compressing PDF image: {e}"))
            })?;
            let compressed_img = z.finish().map_err(|e| {
                SurfaceError::new(ErrorCode::Internal, format!("finishing PDF image: {e}"))
            })?;

            // Image XObject
            let mut im_obj = format!(
                "<< /Type /XObject /Subtype /Image /Width {img_w} /Height {img_h} \
                 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode /Length {} >>\n\
                 stream\n",
                compressed_img.len()
            )
            .into_bytes();
            im_obj.extend_from_slice(&compressed_img);
            im_obj.extend_from_slice(b"\nendstream");
            objects.push(im_obj);

            // Page content stream
            let content = match layout {
                DeckLayout::Slides => build_pdf_page_stream(PAGE_W, PAGE_H, slide, n, img_w, img_h),
                DeckLayout::Handout => {
                    build_pdf_handout_stream(PAGE_W, PAGE_H, slide, n, img_w, img_h)
                }
            };
            let mut zc = ZlibEncoder::new(Vec::new(), Compression::default());
            zc.write_all(&content).map_err(|e| {
                SurfaceError::new(ErrorCode::Internal, format!("compressing PDF page: {e}"))
            })?;
            let compressed_content = zc.finish().map_err(|e| {
                SurfaceError::new(ErrorCode::Internal, format!("finishing PDF page: {e}"))
            })?;
            let mut c_obj = format!(
                "<< /Filter /FlateDecode /Length {} >>\nstream\n",
                compressed_content.len()
            )
            .into_bytes();
            c_obj.extend_from_slice(&compressed_content);
            c_obj.extend_from_slice(b"\nendstream");
            objects.push(c_obj);

            let annots = match slide.entry.notes.as_deref().map(str::trim) {
                Some(notes) if !notes.is_empty() => {
                    annotations.push(pdf_note_annotation(notes, PAGE_W, PAGE_H));
                    format!(" /Annots [{} 0 R]", 5 + 3 * n + annotations.len())
                }
                _ => String::new(),
            };

            // Page object
            let page_obj = format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {PAGE_W:.0} {PAGE_H:.0}] \
                 /Resources << /Font << /F1 3 0 R /F2 4 0 R >> \
                 /XObject << /Im1 {im_id} 0 R >> >> \
                 /Contents {content_id} 0 R{annots} >>"
            )
            .into_bytes();
            objects.push(page_obj);
        }

        objects.extend(annotations);

        // Assemble PDF bytes with exact xref table.
        let mut out = Vec::new();
        out.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");

        let mut offsets = Vec::with_capacity(objects.len() + 1);
        offsets.push(0usize);
        for (idx, body) in objects.iter().enumerate() {
            offsets.push(out.len());
            let obj_num = idx + 1;
            out.extend_from_slice(format!("{obj_num} 0 obj\n").as_bytes());
            out.extend_from_slice(body);
            out.extend_from_slice(b"\nendobj\n");
        }

        let xref_offset = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n", offsets.len()).as_bytes());
        out.extend_from_slice(b"0000000000 65535 f \n");
        for &off in &offsets[1..] {
            out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R /Info 5 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n",
                offsets.len()
            )
            .as_bytes(),
        );
        Ok(out)
    }

    /// How far the note's icon stays from the page's top and right edges.
    const NOTE_INSET: f64 = 16.0;
    /// The side of the square the note's icon is drawn in.
    const NOTE_SIDE: f64 = 24.0;

    /// A closed note in the page's top right corner holding all of `notes`,
    /// as a viewer shows speaker notes: the text is UTF-16BE so any script
    /// survives, and no flag asks for it to be printed.
    fn pdf_note_annotation(notes: &str, page_w: f64, page_h: f64) -> Vec<u8> {
        use std::fmt::Write;
        let mut hex = String::from("FEFF");
        for unit in notes.encode_utf16() {
            let _ = write!(hex, "{unit:04X}");
        }
        format!(
            "<< /Type /Annot /Subtype /Text /Name /Comment /Open false \
             /Rect [{:.0} {:.0} {:.0} {:.0}] /T (Speaker notes) /Contents <{hex}> >>",
            page_w - NOTE_INSET - NOTE_SIDE,
            page_h - NOTE_INSET - NOTE_SIDE,
            page_w - NOTE_INSET,
            page_h - NOTE_INSET,
        )
        .into_bytes()
    }

    fn build_pdf_page_stream(
        page_w: f64,
        page_h: f64,
        slide: &RenderedSlide,
        total: usize,
        img_w: u32,
        img_h: u32,
    ) -> Vec<u8> {
        use std::fmt::Write;
        let mut s = String::new();
        pdf_page_header(&mut s, page_w, page_h, slide, total);
        let header_y = page_h - 48.0;

        let has_notes = slide
            .entry
            .notes
            .as_deref()
            .is_some_and(|n| !n.trim().is_empty());

        // Main screenshot area (aspect-ratio preserving, centered)
        let area_x = 28.0;
        let area_w = page_w - 56.0;
        let area_bottom = if has_notes { 68.0 } else { 24.0 };
        let area_top = header_y - 16.0;
        let area_h = (area_top - area_bottom).max(1.0);

        let iw = f64::from(img_w.max(1));
        let ih = f64::from(img_h.max(1));
        let scale = (area_w / iw).min(area_h / ih);
        let draw_w = iw * scale;
        let draw_h = ih * scale;
        let draw_x = area_x + (area_w - draw_w) / 2.0;
        let draw_y = area_bottom + (area_h - draw_h) / 2.0;

        // White backing + image XObject + subtle border frame
        let _ = writeln!(
            s,
            "1.000 1.000 1.000 rg {draw_x:.2} {draw_y:.2} {draw_w:.2} {draw_h:.2} re f"
        );
        let _ = writeln!(
            s,
            "q {draw_w:.2} 0 0 {draw_h:.2} {draw_x:.2} {draw_y:.2} cm /Im1 Do Q"
        );
        let _ = writeln!(
            s,
            "0.831 0.831 0.847 RG 0.75 w {draw_x:.2} {draw_y:.2} {draw_w:.2} {draw_h:.2} re S"
        );

        // Notes footer strip when speaker notes exist
        if let Some(notes) = slide.entry.notes.as_deref()
            && !notes.trim().is_empty()
        {
            let _ = writeln!(
                s,
                "0.957 0.957 0.961 rg 28.00 12.00 {:.2} 44.00 re f",
                page_w - 56.0
            );
            let _ = writeln!(
                s,
                "0.894 0.894 0.906 RG 0.50 w 28.00 12.00 {:.2} 44.00 re S",
                page_w - 56.0
            );
            // Measured in Helvetica's widths like the handout's column: a
            // count of letters lets a line of wide ones run off the page.
            // The text runs from 36 to `page_w - 36`, 8 pt inside the band
            // at 28 and `page_w - 28` on both sides.
            let wrapped = wrap_note_lines_to_width(notes, page_w - 72.0, 8.5, 3);
            for (idx, line) in wrapped.iter().enumerate() {
                let y = 44.0 - (idx as f64 * 11.5);
                let _ = writeln!(
                    s,
                    "BT /F1 8.5 Tf 0.322 0.322 0.357 rg 36.00 {y:.2} Td {} Tj ET",
                    pdf_literal_string(line)
                );
            }
        }

        s.into_bytes()
    }

    /// The page's canvas, header bar, slide title and counter, as both
    /// layouts draw them. The counter ends left of the note's icon, on a page
    /// without notes too, so it stays put from page to page, and the title is
    /// cut before it.
    fn pdf_page_header(
        s: &mut String,
        page_w: f64,
        page_h: f64,
        slide: &RenderedSlide,
        total: usize,
    ) {
        use std::fmt::Write;
        let _ = writeln!(s, "0.973 0.976 0.980 rg 0 0 {page_w:.2} {page_h:.2} re f");
        let header_y = page_h - 48.0;
        let _ = writeln!(
            s,
            "1.000 1.000 1.000 rg 0 {header_y:.2} {page_w:.2} 48.00 re f"
        );
        let _ = writeln!(
            s,
            "0.894 0.894 0.906 RG 0.75 w 0 {header_y:.2} m {page_w:.2} {header_y:.2} l S"
        );
        let counter = format!("{} / {total}", slide.entry.index);
        let counter_right = page_w - NOTE_INSET - NOTE_SIDE - 8.0;
        let counter_x = counter_right - helvetica_text_width(&counter, 10.0);
        let title_text = cut_bold_to_width(&slide.entry.title, counter_x - 12.0 - 28.0, 15.0);
        let _ = writeln!(
            s,
            "BT /F2 15 Tf 0.094 0.094 0.106 rg 28.00 {:.2} Td {} Tj ET",
            page_h - 30.0,
            pdf_literal_string(&title_text)
        );
        let _ = writeln!(
            s,
            "BT /F1 10 Tf 0.443 0.443 0.478 rg {counter_x:.2} {:.2} Td {} Tj ET",
            page_h - 29.0,
            pdf_literal_string(&counter)
        );
    }

    /// A handout page: the slide in the left column, at most `HANDOUT_SLIDE_W`
    /// wide and at the column's top, and its notes whole beside it, as many
    /// lines as the column holds. The note annotation still holds all of them.
    fn build_pdf_handout_stream(
        page_w: f64,
        page_h: f64,
        slide: &RenderedSlide,
        total: usize,
        img_w: u32,
        img_h: u32,
    ) -> Vec<u8> {
        use std::fmt::Write;
        let mut s = String::new();
        pdf_page_header(&mut s, page_w, page_h, slide, total);

        let top = page_h - 48.0 - 16.0;
        let bottom = 24.0;
        let area_x = 28.0;
        let area_w = HANDOUT_SLIDE_W;
        let area_h = (top - bottom).max(1.0);
        let iw = f64::from(img_w.max(1));
        let ih = f64::from(img_h.max(1));
        let scale = (area_w / iw).min(area_h / ih);
        let draw_w = iw * scale;
        let draw_h = ih * scale;
        let draw_x = area_x + (area_w - draw_w) / 2.0;
        let draw_y = top - draw_h;
        let _ = writeln!(
            s,
            "1.000 1.000 1.000 rg {draw_x:.2} {draw_y:.2} {draw_w:.2} {draw_h:.2} re f"
        );
        let _ = writeln!(
            s,
            "q {draw_w:.2} 0 0 {draw_h:.2} {draw_x:.2} {draw_y:.2} cm /Im1 Do Q"
        );
        let _ = writeln!(
            s,
            "0.831 0.831 0.847 RG 0.75 w {draw_x:.2} {draw_y:.2} {draw_w:.2} {draw_h:.2} re S"
        );

        // The notes column: a rule, a heading, then the notes in lines
        // measured in Helvetica's own widths, so wide letters stay inside it.
        let notes_x = area_x + area_w + 24.0;
        let _ = writeln!(
            s,
            "0.894 0.894 0.906 RG 0.50 w {:.2} {bottom:.2} m {:.2} {top:.2} l S",
            notes_x - 12.0,
            notes_x - 12.0
        );
        let _ = writeln!(
            s,
            "BT /F2 11 Tf 0.094 0.094 0.106 rg {notes_x:.2} {:.2} Td (Speaker notes) Tj ET",
            top - 11.0
        );
        const SIZE: f64 = 9.0;
        const LEADING: f64 = 12.0;
        let first = top - 11.0 - 20.0;
        let column_w = page_w - 28.0 - notes_x;
        let max_lines = ((first - bottom) / LEADING).floor().max(1.0) as usize + 1;
        let notes = slide.entry.notes.as_deref().map(str::trim).unwrap_or("");
        if notes.is_empty() {
            let _ = writeln!(
                s,
                "BT /F1 {SIZE:.1} Tf 0.443 0.443 0.478 rg {notes_x:.2} {first:.2} Td (No speaker notes) Tj ET"
            );
        } else {
            for (idx, line) in wrap_note_lines_to_width(notes, column_w, SIZE, max_lines)
                .iter()
                .enumerate()
            {
                let y = first - idx as f64 * LEADING;
                let _ = writeln!(
                    s,
                    "BT /F1 {SIZE:.1} Tf 0.322 0.322 0.357 rg {notes_x:.2} {y:.2} Td {} Tj ET",
                    pdf_literal_string(line)
                );
            }
        }
        s.into_bytes()
    }

    /// `text` where Helvetica-Bold draws it within `width` at `size` points,
    /// else its longest start that leaves room for the `...` it then ends in.
    fn cut_bold_to_width(text: &str, width: f64, size: f64) -> String {
        let drawn = |c: char| f64::from(helvetica_bold_width(c)) * size / 1000.0;
        if text.chars().map(drawn).sum::<f64>() <= width {
            return text.to_owned();
        }
        let mut left = width - 3.0 * drawn('.');
        let mut end = 0;
        for (idx, c) in text.char_indices() {
            left -= drawn(c);
            if left < 0.0 {
                break;
            }
            end = idx + c.len_utf8();
        }
        format!("{}...", text[..end].trim_end())
    }

    /// How wide `c` is in Helvetica-Bold, which `F2` names, as
    /// [`helvetica_width`] is for `F1`. Bold letters are wider, and not all by
    /// the same share.
    fn helvetica_bold_width(c: char) -> u32 {
        match c {
            '\'' => 238,
            ' ' | ',' | '.' | '/' | '\\' | 'I' | 'i' | 'j' | 'l' => 278,
            '\u{a0}' | '\u{b7}' | '\u{2018}' | '\u{2019}' => 278,
            'Ì'..='Ï' | 'ì'..='ï' => 278,
            '|' | '\u{a6}' => 280,
            '!' | '(' | ')' | '-' | ':' | ';' | '[' | ']' | '`' | 'f' | 't' => 333,
            '\u{a1}' | '\u{a8}' | '\u{ad}' | '\u{af}' => 333,
            '\u{b2}'..='\u{b4}' | '\u{b8}' | '\u{b9}' => 333,
            '\u{2022}' => 350,
            '\u{ba}' => 365,
            '\u{aa}' => 370,
            '*' | 'r' | '{' | '}' => 389,
            '\u{b0}' => 400,
            '"' => 474,
            'z' | '\u{201c}' | '\u{201d}' => 500,
            '#' | '$' | '0'..='9' | '_' | 'J' => 556,
            'a' | 'c' | 'e' | 'k' | 's' | 'v' | 'x' | 'y' => 556,
            '\u{a2}'..='\u{a5}' | '\u{a7}' | '\u{ab}' | '\u{b6}' | '\u{bb}' => 556,
            'à'..='å' | 'ç'..='ë' | 'ý' | 'ÿ' | '\u{2013}' => 556,
            '+' | '<' | '=' | '>' | '^' | '~' => 584,
            '\u{ac}' | '\u{b1}' | '\u{d7}' | '\u{f7}' => 584,
            '?' | 'F' | 'L' | 'T' | 'Z' => 611,
            'b' | 'd' | 'g' | 'h' | 'n' | 'o' | 'p' | 'q' | 'u' => 611,
            '\u{b5}' | '\u{bf}' | 'ß' | 'ð'..='ö' | 'ø'..='ü' | 'þ' => 611,
            'E' | 'P' | 'S' | 'V' | 'X' | 'Y' | 'È'..='Ë' | 'Ý' | 'Þ' => 667,
            '&' | 'A'..='D' | 'H' | 'K' | 'N' | 'R' | 'U' => 722,
            'À'..='Å' | 'Ç' | 'Ð' | 'Ñ' | 'Ù'..='Ü' => 722,
            '\u{a9}' | '\u{ae}' => 737,
            'G' | 'O' | 'Q' | 'w' | 'Ò'..='Ö' | 'Ø' => 778,
            'M' => 833,
            '\u{bc}'..='\u{be}' => 834,
            '%' | 'm' | 'æ' => 889,
            'W' => 944,
            '@' => 975,
            'Æ' | '\u{2014}' | '\u{2026}' => 1000,
            // `pdf_literal_string` draws anything WinAnsi lacks as `?`.
            _ => 611,
        }
    }

    /// How wide `c` is in Helvetica, in thousandths of the font size: the
    /// widths of the standard Type 1 font's metrics, which `F1` names. A
    /// Latin-1 letter with a mark takes its base letter's width.
    fn helvetica_width(c: char) -> u32 {
        match c {
            ' ' | '!' | ',' | '.' | '/' | ':' | ';' | '[' | '\\' | ']' | 'f' | 't' => 278,
            '\u{a0}' => 278,
            '"' => 355,
            '#' | '$' | '0'..='9' | '?' | '_' => 556,
            '%' => 889,
            '&' => 667,
            '\'' => 191,
            '(' | ')' | '-' | '`' | 'r' => 333,
            '*' => 389,
            '+' | '<' | '=' | '>' | '~' | '\u{d7}' | '\u{f7}' => 584,
            '@' => 1015,
            '^' => 469,
            '{' | '}' => 334,
            '|' => 260,
            'A' | 'B' | 'E' | 'K' | 'P' | 'S' | 'V' | 'X' | 'Y' => 667,
            'C' | 'D' | 'H' | 'N' | 'R' | 'U' => 722,
            'F' | 'T' | 'Z' => 611,
            'G' | 'O' | 'Q' => 778,
            'I' => 278,
            'J' => 500,
            'L' => 556,
            'M' => 833,
            'W' => 944,
            'a' | 'b' | 'd' | 'e' | 'g' | 'h' | 'n' | 'o' | 'p' | 'q' | 'u' => 556,
            'c' | 'k' | 's' | 'v' | 'x' | 'y' | 'z' => 500,
            'i' | 'j' | 'l' => 222,
            'm' => 833,
            'w' => 722,
            '\u{c6}' => 1000,
            '\u{e6}' => 889,
            '\u{df}' | '\u{f8}' => 611,
            '\u{d8}' => 778,
            '\u{2014}' | '\u{2026}' => 1000,
            '\u{2013}' | '\u{2022}' => 556,
            '\u{2018}' | '\u{2019}' => 222,
            '\u{201c}' | '\u{201d}' => 333,
            'À'..='Å' => 667,
            'Ç' => 722,
            'È'..='Ë' => 667,
            'Ì'..='Ï' => 278,
            'Ð' => 722,
            'Ñ' => 722,
            'Ò'..='Ö' => 778,
            'Ù'..='Ü' => 722,
            'Ý' => 667,
            'Þ' => 667,
            'à'..='å' => 556,
            'ç' => 500,
            'è'..='ë' => 556,
            'ì'..='ï' => 278,
            'ð' | 'ñ' | 'ò'..='ö' | 'ù'..='ü' | 'þ' => 556,
            'ý' | 'ÿ' => 500,
            // Latin-1's signs (© ¶ ½ …) are at most as wide as its fractions.
            '\u{a1}'..='\u{bf}' => 834,
            // `pdf_literal_string` draws anything WinAnsi lacks as `?`.
            _ => 556,
        }
    }

    /// How wide `text` is drawn in Helvetica at `size` points.
    pub(crate) fn helvetica_text_width(text: &str, size: f64) -> f64 {
        text.chars().map(helvetica_width).sum::<u32>() as f64 * size / 1000.0
    }

    /// The longest start of `text` that fits `width` at `size`, and the rest.
    /// Always takes one character, so a column narrower than a letter still
    /// moves on.
    fn split_to_width(text: &str, width: f64, size: f64) -> (&str, &str) {
        let mut used = 0.0;
        for (idx, c) in text.char_indices() {
            used += helvetica_width(c) as f64 * size / 1000.0;
            if used > width && idx > 0 {
                return text.split_at(idx);
            }
        }
        (text, "")
    }

    /// Wraps notes into at most `max_lines` lines no wider than `width` at
    /// `size` in Helvetica. A word wider than the line is split across lines
    /// rather than cut, so a long URL is kept whole; only the last line that
    /// fits ends in `...` when the notes run on past it.
    pub(crate) fn wrap_note_lines_to_width(
        notes: &str,
        width: f64,
        size: f64,
        max_lines: usize,
    ) -> Vec<String> {
        let mut lines: Vec<String> = Vec::new();
        let mut cut = false;
        'notes: for raw in notes.lines() {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            let mut cur = String::new();
            for word in trimmed.split_whitespace() {
                let joined = if cur.is_empty() {
                    word.to_owned()
                } else {
                    format!("{cur} {word}")
                };
                if helvetica_text_width(&joined, size) <= width {
                    cur = joined;
                    continue;
                }
                if !cur.is_empty() {
                    if lines.len() == max_lines {
                        cut = true;
                        break 'notes;
                    }
                    lines.push(std::mem::take(&mut cur));
                }
                let mut rest = word;
                while helvetica_text_width(rest, size) > width {
                    if lines.len() == max_lines {
                        cut = true;
                        break 'notes;
                    }
                    let (head, tail) = split_to_width(rest, width, size);
                    lines.push(head.to_owned());
                    rest = tail;
                }
                cur = rest.to_owned();
            }
            if !cur.is_empty() {
                if lines.len() == max_lines {
                    cut = true;
                    break;
                }
                lines.push(cur);
            }
        }
        if cut && let Some(last) = lines.last_mut() {
            while !last.is_empty() && helvetica_text_width(&format!("{last}..."), size) > width {
                last.pop();
            }
            let kept = last.trim_end().len();
            last.truncate(kept);
            last.push_str("...");
        }
        lines
    }

    /// Encodes a UTF-8 string as a PDF literal string using WinAnsiEncoding
    /// (escaping `(`, `)`, `\`, and mapping common Unicode punctuation).
    fn pdf_literal_string(text: &str) -> String {
        let mut out = String::with_capacity(text.len() + 2);
        out.push('(');
        for ch in text.chars() {
            let byte = match ch {
                '\u{2014}' => 0x97, // em-dash in WinAnsiEncoding
                '\u{2013}' => 0x96, // en-dash
                '\u{2026}' => 0x85, // ellipsis
                '\u{2018}' => 0x91,
                '\u{2019}' => 0x92,
                '\u{201C}' => 0x93,
                '\u{201D}' => 0x94,
                '\u{2022}' => 0x95, // bullet
                c if (0x20..=0x7E).contains(&(c as u32)) => c as u8,
                c if (0xA0..=0xFF).contains(&(c as u32)) => c as u8,
                _ => b'?',
            };
            match byte {
                b'(' => out.push_str("\\("),
                b')' => out.push_str("\\)"),
                b'\\' => out.push_str("\\\\"),
                b if (0x20..=0x7E).contains(&b) => out.push(b as char),
                b => {
                    use std::fmt::Write;
                    let _ = write!(&mut out, "\\{b:03o}");
                }
            }
        }
        out.push(')');
        out
    }

    // ------------------------------------------------------------------------
    // Deterministic ZIP Writer (for OOXML PPTX)
    // ------------------------------------------------------------------------

    struct ZipEntry {
        name: String,
        method: u16,
        crc32: u32,
        compressed_len: u32,
        uncompressed_len: u32,
        local_header_offset: u32,
    }

    /// An offset or size in a ZIP record, which holds 32 bits: an archive
    /// past that is refused rather than written with a size that wrapped.
    pub(super) fn zip_offset(len: usize) -> Result<u32, SurfaceError> {
        u32::try_from(len).map_err(|_| {
            SurfaceError::new(ErrorCode::Internal, "PPTX archive exceeds 4 GiB ZIP limit")
        })
    }

    struct DeterministicZip {
        buf: Vec<u8>,
        entries: Vec<ZipEntry>,
    }

    impl DeterministicZip {
        fn new() -> Self {
            Self {
                buf: Vec::new(),
                entries: Vec::new(),
            }
        }

        fn add_deflated(&mut self, name: &str, data: &[u8]) -> Result<(), SurfaceError> {
            let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
            enc.write_all(data).map_err(|e| {
                SurfaceError::new(ErrorCode::Internal, format!("deflating {name}: {e}"))
            })?;
            let compressed = enc.finish().map_err(|e| {
                SurfaceError::new(ErrorCode::Internal, format!("finishing {name}: {e}"))
            })?;
            self.write_entry(name, 8, data, &compressed)
        }

        fn add_stored(&mut self, name: &str, data: &[u8]) -> Result<(), SurfaceError> {
            self.write_entry(name, 0, data, data)
        }

        fn write_entry(
            &mut self,
            name: &str,
            method: u16,
            uncompressed: &[u8],
            payload: &[u8],
        ) -> Result<(), SurfaceError> {
            let local_header_offset = zip_offset(self.buf.len())?;
            let crc32 = crc32fast::hash(uncompressed);
            let compressed_len = u32::try_from(payload.len()).map_err(|_| {
                SurfaceError::new(ErrorCode::Internal, "ZIP entry exceeds 4 GiB limit")
            })?;
            let uncompressed_len = u32::try_from(uncompressed.len()).map_err(|_| {
                SurfaceError::new(ErrorCode::Internal, "ZIP entry exceeds 4 GiB limit")
            })?;
            let name_bytes = name.as_bytes();
            let name_len = u16::try_from(name_bytes.len())
                .map_err(|_| SurfaceError::new(ErrorCode::Internal, "ZIP entry path too long"))?;

            // Fixed DOS timestamp: 1980-01-01 00:00:00 (deterministic across runs)
            const DOS_TIME: u16 = 0x0000;
            const DOS_DATE: u16 = 0x0021;

            // Local file header
            self.buf.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            self.buf.extend_from_slice(&20u16.to_le_bytes()); // version needed (2.0)
            self.buf.extend_from_slice(&0u16.to_le_bytes()); // general purpose flags
            self.buf.extend_from_slice(&method.to_le_bytes());
            self.buf.extend_from_slice(&DOS_TIME.to_le_bytes());
            self.buf.extend_from_slice(&DOS_DATE.to_le_bytes());
            self.buf.extend_from_slice(&crc32.to_le_bytes());
            self.buf.extend_from_slice(&compressed_len.to_le_bytes());
            self.buf.extend_from_slice(&uncompressed_len.to_le_bytes());
            self.buf.extend_from_slice(&name_len.to_le_bytes());
            self.buf.extend_from_slice(&0u16.to_le_bytes()); // extra len
            self.buf.extend_from_slice(name_bytes);
            self.buf.extend_from_slice(payload);

            self.entries.push(ZipEntry {
                name: name.to_owned(),
                method,
                crc32,
                compressed_len,
                uncompressed_len,
                local_header_offset,
            });
            Ok(())
        }

        fn finish(mut self) -> Result<Vec<u8>, SurfaceError> {
            const DOS_TIME: u16 = 0x0000;
            const DOS_DATE: u16 = 0x0021;

            let cd_offset = zip_offset(self.buf.len())?;

            for e in &self.entries {
                let name_bytes = e.name.as_bytes();
                let name_len = name_bytes.len() as u16;
                self.buf.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
                self.buf.extend_from_slice(&20u16.to_le_bytes()); // version made by
                self.buf.extend_from_slice(&20u16.to_le_bytes()); // version needed
                self.buf.extend_from_slice(&0u16.to_le_bytes()); // flags
                self.buf.extend_from_slice(&e.method.to_le_bytes());
                self.buf.extend_from_slice(&DOS_TIME.to_le_bytes());
                self.buf.extend_from_slice(&DOS_DATE.to_le_bytes());
                self.buf.extend_from_slice(&e.crc32.to_le_bytes());
                self.buf.extend_from_slice(&e.compressed_len.to_le_bytes());
                self.buf
                    .extend_from_slice(&e.uncompressed_len.to_le_bytes());
                self.buf.extend_from_slice(&name_len.to_le_bytes());
                self.buf.extend_from_slice(&0u16.to_le_bytes()); // extra len
                self.buf.extend_from_slice(&0u16.to_le_bytes()); // comment len
                self.buf.extend_from_slice(&0u16.to_le_bytes()); // disk number start
                self.buf.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
                self.buf.extend_from_slice(&0u32.to_le_bytes()); // external attrs
                self.buf
                    .extend_from_slice(&e.local_header_offset.to_le_bytes());
                self.buf.extend_from_slice(name_bytes);
            }

            let cd_size = zip_offset(self.buf.len())? - cd_offset;
            let count = u16::try_from(self.entries.len()).map_err(|_| {
                SurfaceError::new(ErrorCode::Internal, "too many ZIP entries for PPTX")
            })?;

            // End of Central Directory record
            self.buf.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
            self.buf.extend_from_slice(&0u16.to_le_bytes()); // disk number
            self.buf.extend_from_slice(&0u16.to_le_bytes()); // cd start disk
            self.buf.extend_from_slice(&count.to_le_bytes());
            self.buf.extend_from_slice(&count.to_le_bytes());
            self.buf.extend_from_slice(&cd_size.to_le_bytes());
            self.buf.extend_from_slice(&cd_offset.to_le_bytes());
            self.buf.extend_from_slice(&0u16.to_le_bytes()); // comment len

            Ok(self.buf)
        }
    }

    // ------------------------------------------------------------------------
    // Deterministic OOXML PPTX Writer
    // ------------------------------------------------------------------------

    fn xml_escape(text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        for ch in text.chars() {
            match ch {
                '&' => out.push_str("&amp;"),
                '<' => out.push_str("&lt;"),
                '>' => out.push_str("&gt;"),
                '"' => out.push_str("&quot;"),
                '\'' => out.push_str("&apos;"),
                '\t' | '\n' | '\r' => out.push(ch),
                c if (c as u32) < 0x20 => {}
                c => out.push(c),
            }
        }
        out
    }

    /// Encodes rendered slides into a deterministic 16:9 widescreen OOXML
    /// `.pptx` archive (`13.333" x 7.5"` = `12192000 x 6858000` EMU).
    pub(crate) fn encode_pptx(
        deck_title: &str,
        slides: &[RenderedSlide],
    ) -> Result<Vec<u8>, SurfaceError> {
        const SLIDE_CX: i64 = 12_192_000;
        const SLIDE_CY: i64 = 6_858_000;
        const NOTES_CX: i64 = 6_858_000;
        const NOTES_CY: i64 = 9_144_000;

        let any_notes = slides.iter().any(|s| {
            s.entry
                .notes
                .as_deref()
                .is_some_and(|n| !n.trim().is_empty())
        });

        let mut zip = DeterministicZip::new();

        // 1. [Content_Types].xml
        let mut ct = String::from(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
             <Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\n\
               <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\n\
               <Default Extension=\"xml\" ContentType=\"application/xml\"/>\n\
               <Default Extension=\"png\" ContentType=\"image/png\"/>\n\
               <Override PartName=\"/ppt/presentation.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml\"/>\n\
               <Override PartName=\"/ppt/slideMasters/slideMaster1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml\"/>\n\
               <Override PartName=\"/ppt/slideLayouts/slideLayout1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml\"/>\n\
               <Override PartName=\"/ppt/theme/theme1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.theme+xml\"/>\n\
               <Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/>\n\
               <Override PartName=\"/docProps/app.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.extended-properties+xml\"/>\n",
        );
        if any_notes {
            ct.push_str(
                "  <Override PartName=\"/ppt/notesMasters/notesMaster1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.notesMaster+xml\"/>\n",
            );
        }
        for slide in slides {
            use std::fmt::Write;
            let i = slide.entry.index;
            let _ = writeln!(
                ct,
                "  <Override PartName=\"/ppt/slides/slide{i}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slide+xml\"/>"
            );
            if slide
                .entry
                .notes
                .as_deref()
                .is_some_and(|n| !n.trim().is_empty())
            {
                let _ = writeln!(
                    ct,
                    "  <Override PartName=\"/ppt/notesSlides/notesSlide{i}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.notesSlide+xml\"/>"
                );
            }
        }
        ct.push_str("</Types>\n");
        zip.add_deflated("[Content_Types].xml", ct.as_bytes())?;

        // 2. _rels/.rels
        let root_rels = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
            <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\n\
              <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"ppt/presentation.xml\"/>\n\
              <Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties\" Target=\"docProps/core.xml\"/>\n\
              <Relationship Id=\"rId3\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/extended-properties\" Target=\"docProps/app.xml\"/>\n\
            </Relationships>\n";
        zip.add_deflated("_rels/.rels", root_rels.as_bytes())?;

        // 3. docProps/core.xml & docProps/app.xml (deterministic fixed timestamp)
        let core_xml = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
             <cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" \
               xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
               xmlns:dcterms=\"http://purl.org/dc/terms/\" \
               xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\">\n\
               <dc:title>{}</dc:title>\n\
               <dc:creator>Ljos Studio</dc:creator>\n\
               <dcterms:created xsi:type=\"dcterms:W3CDTF\">{FIXED_NOW}</dcterms:created>\n\
               <dcterms:modified xsi:type=\"dcterms:W3CDTF\">{FIXED_NOW}</dcterms:modified>\n\
             </cp:coreProperties>\n",
            xml_escape(deck_title)
        );
        zip.add_deflated("docProps/core.xml", core_xml.as_bytes())?;

        let app_xml = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
             <Properties xmlns=\"http://schemas.openxmlformats.org/officeDocument/2006/extended-properties\">\n\
               <Application>Ljos Studio</Application>\n\
               <PresentationFormat>Widescreen</PresentationFormat>\n\
               <Slides>{}</Slides>\n\
             </Properties>\n",
            slides.len()
        );
        zip.add_deflated("docProps/app.xml", app_xml.as_bytes())?;

        // 4. ppt/presentation.xml & ppt/_rels/presentation.xml.rels
        let mut pres_rels = String::from(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
             <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\n\
               <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster\" Target=\"slideMasters/slideMaster1.xml\"/>\n\
               <Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme\" Target=\"theme/theme1.xml\"/>\n",
        );
        let mut next_rid = 3usize;
        let notes_master_rid = if any_notes {
            use std::fmt::Write;
            let rid = next_rid;
            next_rid += 1;
            let _ = writeln!(
                pres_rels,
                "  <Relationship Id=\"rId{rid}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/notesMaster\" Target=\"notesMasters/notesMaster1.xml\"/>"
            );
            Some(rid)
        } else {
            None
        };

        let mut sld_id_lst = String::new();
        for (idx, slide) in slides.iter().enumerate() {
            use std::fmt::Write;
            let rid = next_rid;
            next_rid += 1;
            let sld_id = 256 + idx;
            let i = slide.entry.index;
            let _ = writeln!(
                pres_rels,
                "  <Relationship Id=\"rId{rid}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide\" Target=\"slides/slide{i}.xml\"/>"
            );
            let _ = writeln!(
                sld_id_lst,
                "    <p:sldId id=\"{sld_id}\" r:id=\"rId{rid}\"/>"
            );
        }
        pres_rels.push_str("</Relationships>\n");

        let notes_master_elem = notes_master_rid
            .map(|rid| {
                format!(
                    "  <p:notesMasterIdLst>\n    <p:notesMasterId r:id=\"rId{rid}\"/>\n  </p:notesMasterIdLst>\n"
                )
            })
            .unwrap_or_default();

        let pres_xml = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
             <p:presentation xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
               xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
               xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\">\n\
               <p:sldMasterIdLst>\n\
                 <p:sldMasterId id=\"2147483648\" r:id=\"rId1\"/>\n\
               </p:sldMasterIdLst>\n\
             {notes_master_elem}\
               <p:sldIdLst>\n\
             {sld_id_lst}\
               </p:sldIdLst>\n\
               <p:sldSz cx=\"{SLIDE_CX}\" cy=\"{SLIDE_CY}\"/>\n\
               <p:notesSz cx=\"{NOTES_CX}\" cy=\"{NOTES_CY}\"/>\n\
             </p:presentation>\n"
        );
        zip.add_deflated("ppt/presentation.xml", pres_xml.as_bytes())?;
        zip.add_deflated("ppt/_rels/presentation.xml.rels", pres_rels.as_bytes())?;

        // 5. Slide master, slide layout, theme, and optional notes master
        zip.add_deflated(
            "ppt/slideMasters/slideMaster1.xml",
            SLIDE_MASTER_XML.as_bytes(),
        )?;
        zip.add_deflated(
            "ppt/slideMasters/_rels/slideMaster1.xml.rels",
            SLIDE_MASTER_RELS.as_bytes(),
        )?;
        zip.add_deflated(
            "ppt/slideLayouts/slideLayout1.xml",
            SLIDE_LAYOUT_XML.as_bytes(),
        )?;
        zip.add_deflated(
            "ppt/slideLayouts/_rels/slideLayout1.xml.rels",
            SLIDE_LAYOUT_RELS.as_bytes(),
        )?;
        zip.add_deflated("ppt/theme/theme1.xml", THEME_XML.as_bytes())?;
        if any_notes {
            zip.add_deflated(
                "ppt/notesMasters/notesMaster1.xml",
                NOTES_MASTER_XML.as_bytes(),
            )?;
            zip.add_deflated(
                "ppt/notesMasters/_rels/notesMaster1.xml.rels",
                NOTES_MASTER_RELS.as_bytes(),
            )?;
        }

        // 6. Slides, media PNGs, and speaker notes
        let total = slides.len();
        for slide in slides {
            let i = slide.entry.index;
            zip.add_stored(&format!("ppt/media/image{i}.png"), &slide.png)?;

            let has_notes = slide
                .entry
                .notes
                .as_deref()
                .is_some_and(|n| !n.trim().is_empty());

            // Compute centered aspect-ratio-preserving image placement in EMUs.
            let area_x: i64 = 365_760;
            let area_y: i64 = 777_240;
            let area_w: i64 = SLIDE_CX - 2 * area_x;
            let area_h: i64 = SLIDE_CY - area_y - 274_320;
            let iw = f64::from(slide.width.max(1));
            let ih = f64::from(slide.height.max(1));
            let scale = (area_w as f64 / iw).min(area_h as f64 / ih);
            let pic_w = (iw * scale).round() as i64;
            let pic_h = (ih * scale).round() as i64;
            let pic_x = area_x + (area_w - pic_w) / 2;
            let pic_y = area_y + (area_h - pic_h) / 2;

            let title_esc = xml_escape(&slide.entry.title);
            let slide_xml = format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
                 <p:sld xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
                   xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
                   xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\">\n\
                   <p:cSld>\n\
                     <p:bg>\n\
                       <p:bgPr>\n\
                         <a:solidFill><a:srgbClr val=\"F8F9FA\"/></a:solidFill>\n\
                         <a:effectLst/>\n\
                       </p:bgPr>\n\
                     </p:bg>\n\
                     <p:spTree>\n\
                       <p:nvGrpSpPr>\n\
                         <p:cNvPr id=\"1\" name=\"\"/>\n\
                         <p:cNvGrpSpPr/>\n\
                         <p:nvPr/>\n\
                       </p:nvGrpSpPr>\n\
                       <p:grpSpPr>\n\
                         <a:xfrm>\n\
                           <a:off x=\"0\" y=\"0\"/>\n\
                           <a:ext cx=\"0\" cy=\"0\"/>\n\
                           <a:chOff x=\"0\" y=\"0\"/>\n\
                           <a:chExt cx=\"0\" cy=\"0\"/>\n\
                         </a:xfrm>\n\
                       </p:grpSpPr>\n\
                       <p:sp>\n\
                         <p:nvSpPr>\n\
                           <p:cNvPr id=\"2\" name=\"Title\"/>\n\
                           <p:cNvSpPr txBox=\"1\"/>\n\
                           <p:nvPr/>\n\
                         </p:nvSpPr>\n\
                         <p:spPr>\n\
                           <a:xfrm>\n\
                             <a:off x=\"365760\" y=\"182880\"/>\n\
                             <a:ext cx=\"10000000\" cy=\"457200\"/>\n\
                           </a:xfrm>\n\
                           <a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom>\n\
                         </p:spPr>\n\
                         <p:txBody>\n\
                           <a:bodyPr wrap=\"square\" anchor=\"ctr\"/>\n\
                           <a:lstStyle/>\n\
                           <a:p>\n\
                             <a:r>\n\
                               <a:rPr lang=\"en-US\" sz=\"1800\" b=\"1\">\n\
                                 <a:solidFill><a:srgbClr val=\"18181B\"/></a:solidFill>\n\
                               </a:rPr>\n\
                               <a:t>{title_esc}</a:t>\n\
                             </a:r>\n\
                           </a:p>\n\
                         </p:txBody>\n\
                       </p:sp>\n\
                       <p:sp>\n\
                         <p:nvSpPr>\n\
                           <p:cNvPr id=\"3\" name=\"Slide Number\"/>\n\
                           <p:cNvSpPr txBox=\"1\"/>\n\
                           <p:nvPr/>\n\
                         </p:nvSpPr>\n\
                         <p:spPr>\n\
                           <a:xfrm>\n\
                             <a:off x=\"10400000\" y=\"182880\"/>\n\
                             <a:ext cx=\"1426240\" cy=\"457200\"/>\n\
                           </a:xfrm>\n\
                           <a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom>\n\
                         </p:spPr>\n\
                         <p:txBody>\n\
                           <a:bodyPr wrap=\"none\" anchor=\"ctr\"/>\n\
                           <a:lstStyle/>\n\
                           <a:p>\n\
                             <a:pPr algn=\"r\"/>\n\
                             <a:r>\n\
                               <a:rPr lang=\"en-US\" sz=\"1200\">\n\
                                 <a:solidFill><a:srgbClr val=\"71717A\"/></a:solidFill>\n\
                               </a:rPr>\n\
                               <a:t>{i} / {total}</a:t>\n\
                             </a:r>\n\
                           </a:p>\n\
                         </p:txBody>\n\
                       </p:sp>\n\
                       <p:pic>\n\
                         <p:nvPicPr>\n\
                           <p:cNvPr id=\"4\" name=\"Screen {i}\" descr=\"{title_esc}\"/>\n\
                           <p:cNvPicPr><a:picLocks noChangeAspect=\"1\"/></p:cNvPicPr>\n\
                           <p:nvPr/>\n\
                         </p:nvPicPr>\n\
                         <p:blipFill>\n\
                           <a:blip r:embed=\"rId2\"/>\n\
                           <a:stretch><a:fillRect/></a:stretch>\n\
                         </p:blipFill>\n\
                         <p:spPr>\n\
                           <a:xfrm>\n\
                             <a:off x=\"{pic_x}\" y=\"{pic_y}\"/>\n\
                             <a:ext cx=\"{pic_w}\" cy=\"{pic_h}\"/>\n\
                           </a:xfrm>\n\
                           <a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom>\n\
                           <a:ln w=\"9525\"><a:solidFill><a:srgbClr val=\"D4D4D8\"/></a:solidFill></a:ln>\n\
                         </p:spPr>\n\
                       </p:pic>\n\
                     </p:spTree>\n\
                   </p:cSld>\n\
                   <p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>\n\
                 </p:sld>\n"
            );
            zip.add_deflated(&format!("ppt/slides/slide{i}.xml"), slide_xml.as_bytes())?;

            let mut slide_rels = format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
                 <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\n\
                   <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout\" Target=\"../slideLayouts/slideLayout1.xml\"/>\n\
                   <Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" Target=\"../media/image{i}.png\"/>\n"
            );
            if has_notes {
                use std::fmt::Write;
                let _ = writeln!(
                    slide_rels,
                    "  <Relationship Id=\"rId3\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/notesSlide\" Target=\"../notesSlides/notesSlide{i}.xml\"/>"
                );
            }
            slide_rels.push_str("</Relationships>\n");
            zip.add_deflated(
                &format!("ppt/slides/_rels/slide{i}.xml.rels"),
                slide_rels.as_bytes(),
            )?;

            if let Some(notes) = slide.entry.notes.as_deref()
                && !notes.trim().is_empty()
            {
                let mut paras = String::new();
                for line in notes.lines() {
                    use std::fmt::Write;
                    let _ = writeln!(
                        paras,
                        "            <a:p><a:r><a:rPr lang=\"en-US\" sz=\"1200\"/><a:t>{}</a:t></a:r></a:p>",
                        xml_escape(line)
                    );
                }
                let notes_xml = format!(
                    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
                     <p:notes xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
                       xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
                       xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\">\n\
                       <p:cSld>\n\
                         <p:spTree>\n\
                           <p:nvGrpSpPr>\n\
                             <p:cNvPr id=\"1\" name=\"\"/>\n\
                             <p:cNvGrpSpPr/>\n\
                             <p:nvPr/>\n\
                           </p:nvGrpSpPr>\n\
                           <p:grpSpPr/>\n\
                           <p:sp>\n\
                             <p:nvSpPr>\n\
                               <p:cNvPr id=\"2\" name=\"Notes Placeholder\"/>\n\
                               <p:cNvSpPr><a:spLocks noGrp=\"1\"/></p:cNvSpPr>\n\
                               <p:nvPr><p:ph type=\"body\" idx=\"1\"/></p:nvPr>\n\
                             </p:nvSpPr>\n\
                             <p:spPr/>\n\
                             <p:txBody>\n\
                               <a:bodyPr/>\n\
                               <a:lstStyle/>\n\
                     {paras}\
                             </p:txBody>\n\
                           </p:sp>\n\
                         </p:spTree>\n\
                       </p:cSld>\n\
                       <p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>\n\
                     </p:notes>\n"
                );
                zip.add_deflated(
                    &format!("ppt/notesSlides/notesSlide{i}.xml"),
                    notes_xml.as_bytes(),
                )?;
                let notes_rels = format!(
                    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
                     <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\n\
                       <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/notesMaster\" Target=\"../notesMasters/notesMaster1.xml\"/>\n\
                       <Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide\" Target=\"../slides/slide{i}.xml\"/>\n\
                     </Relationships>\n"
                );
                zip.add_deflated(
                    &format!("ppt/notesSlides/_rels/notesSlide{i}.xml.rels"),
                    notes_rels.as_bytes(),
                )?;
            }
        }

        zip.finish()
    }

    const SLIDE_MASTER_XML: &str = "\
<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>
<p:sldMaster xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\">
  <p:cSld>
    <p:bg><p:bgRef idx=\"1001\"><a:schemeClr val=\"bg1\"/></p:bgRef></p:bg>
    <p:spTree>
      <p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
      <p:grpSpPr/>
    </p:spTree>
  </p:cSld>
  <p:clrMap bg1=\"lt1\" tx1=\"dk1\" bg2=\"lt2\" tx2=\"dk2\" accent1=\"accent1\" accent2=\"accent2\" accent3=\"accent3\" accent4=\"accent4\" accent5=\"accent5\" accent6=\"accent6\" hlink=\"hlink\" folHlink=\"folHlink\"/>
  <p:sldLayoutIdLst><p:sldLayoutId id=\"2147483649\" r:id=\"rId1\"/></p:sldLayoutIdLst>
</p:sldMaster>
";

    const SLIDE_MASTER_RELS: &str = "\
<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>
<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">
  <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout\" Target=\"../slideLayouts/slideLayout1.xml\"/>
  <Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme\" Target=\"../theme/theme1.xml\"/>
</Relationships>
";

    const SLIDE_LAYOUT_XML: &str = "\
<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>
<p:sldLayout xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" type=\"blank\" preserve=\"1\">
  <p:cSld name=\"Blank\">
    <p:spTree>
      <p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
      <p:grpSpPr/>
    </p:spTree>
  </p:cSld>
  <p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>
</p:sldLayout>
";

    const SLIDE_LAYOUT_RELS: &str = "\
<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>
<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">
  <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster\" Target=\"../slideMasters/slideMaster1.xml\"/>
</Relationships>
";

    const NOTES_MASTER_XML: &str = "\
<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>
<p:notesMaster xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\">
  <p:cSld>
    <p:spTree>
      <p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
      <p:grpSpPr/>
    </p:spTree>
  </p:cSld>
  <p:clrMap bg1=\"lt1\" tx1=\"dk1\" bg2=\"lt2\" tx2=\"dk2\" accent1=\"accent1\" accent2=\"accent2\" accent3=\"accent3\" accent4=\"accent4\" accent5=\"accent5\" accent6=\"accent6\" hlink=\"hlink\" folHlink=\"folHlink\"/>
</p:notesMaster>
";

    const NOTES_MASTER_RELS: &str = "\
<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>
<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">
  <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme\" Target=\"../theme/theme1.xml\"/>
</Relationships>
";

    const THEME_XML: &str = "\
<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>
<a:theme xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" name=\"Ljos Studio\">
  <a:themeElements>
    <a:clrScheme name=\"Ljos\">
      <a:dk1><a:srgbClr val=\"18181B\"/></a:dk1>
      <a:lt1><a:srgbClr val=\"FFFFFF\"/></a:lt1>
      <a:dk2><a:srgbClr val=\"3F3F46\"/></a:dk2>
      <a:lt2><a:srgbClr val=\"F4F4F5\"/></a:lt2>
      <a:accent1><a:srgbClr val=\"2563EB\"/></a:accent1>
      <a:accent2><a:srgbClr val=\"0EA5E9\"/></a:accent2>
      <a:accent3><a:srgbClr val=\"10B981\"/></a:accent3>
      <a:accent4><a:srgbClr val=\"F59E0B\"/></a:accent4>
      <a:accent5><a:srgbClr val=\"EF4444\"/></a:accent5>
      <a:accent6><a:srgbClr val=\"8B5CF6\"/></a:accent6>
      <a:hlink><a:srgbClr val=\"2563EB\"/></a:hlink>
      <a:folHlink><a:srgbClr val=\"6366F1\"/></a:folHlink>
    </a:clrScheme>
    <a:fontScheme name=\"Ljos\">
      <a:majorFont><a:latin typeface=\"Helvetica\"/><a:ea typeface=\"\"/><a:cs typeface=\"\"/></a:majorFont>
      <a:minorFont><a:latin typeface=\"Helvetica\"/><a:ea typeface=\"\"/><a:cs typeface=\"\"/></a:minorFont>
    </a:fontScheme>
    <a:fmtScheme name=\"Ljos\">
      <a:fillStyleLst><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill></a:fillStyleLst>
      <a:lnStyleLst><a:ln w=\"9525\"><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill></a:ln><a:ln w=\"19050\"><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill></a:ln><a:ln w=\"28575\"><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill></a:ln></a:lnStyleLst>
      <a:effectStyleLst><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle></a:effectStyleLst>
      <a:bgFillStyleLst><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill></a:bgFillStyleLst>
    </a:fmtScheme>
  </a:themeElements>
</a:theme>
";
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn sha256_matches_nist_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn size_parsing_validates_bounds() {
        assert_eq!(parse_size("1280x720").unwrap(), (1280, 720));
        assert_eq!(parse_size("800X600").unwrap(), (800, 600));
        assert!(parse_size("32x32").is_err());
        assert!(parse_size("5000x5000").is_err());
        assert!(parse_size("wide").is_err());
    }

    #[test]
    fn qml_for_state_clears_when_and_sets_state() {
        let src = r#"import QtQuick

Rectangle {
    id: root
    states: [
        State {
            name: "compact"
            when: root.width < 600
        }
    ]
}
"#;
        let edited = qml_for_state("Main.qml", src, None, "compact").unwrap();
        assert!(edited.contains(r#"state: "compact""#), "{edited}");
        assert!(!edited.contains("when:"), "{edited}");
    }

    #[cfg(feature = "native")]
    fn sample_png(rgba: [u8; 4]) -> Vec<u8> {
        let mut buf = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut buf, 4, 4);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().unwrap();
            let pixels: Vec<u8> = std::iter::repeat_n(rgba, 16).flatten().collect();
            writer.write_image_data(&pixels).unwrap();
        }
        buf
    }

    #[cfg(feature = "native")]
    #[test]
    fn pdf_and_pptx_writers_are_valid_and_deterministic() {
        let slides = vec![
            RenderedSlide {
                entry: SlideEntry {
                    index: 1,
                    doc: "Main.qml".to_owned(),
                    state: None,
                    owner: None,
                    title: "Main".to_owned(),
                    notes: Some("Screen: Main.qml | State: base | Viewport: 4x4\nFlow: btn (clicked) -> state alert".to_owned()),
                },
                png: sample_png([255, 255, 255, 255]),
                width: 4,
                height: 4,
            },
            RenderedSlide {
                entry: SlideEntry {
                    index: 2,
                    doc: "Main.qml".to_owned(),
                    state: Some("alert".to_owned()),
                    owner: None,
                    title: slide_title("Main.qml", None, Some("alert")),
                    notes: Some("Screen: Main.qml | State: alert | Viewport: 4x4\nChange: root.color = \"#cc2222\"".to_owned()),
                },
                png: sample_png([204, 34, 34, 255]),
                width: 4,
                height: 4,
            },
        ];

        let pdf1 = native::encode_pdf("Main", &slides, DeckLayout::Slides).unwrap();
        let pdf2 = native::encode_pdf("Main", &slides, DeckLayout::Slides).unwrap();
        assert_eq!(
            pdf1, pdf2,
            "PDF encoding must be byte-for-byte deterministic"
        );
        assert!(pdf1.starts_with(b"%PDF-1.4\n"));
        assert!(pdf1.ends_with(b"%%EOF\n"));
        let pdf_text = String::from_utf8_lossy(&pdf1);
        assert!(pdf_text.contains("/Count 2"));
        assert_eq!(pdf_text.matches("/Type /Page ").count(), 2);
        assert!(!pdf_text.contains("/CreationDate"));

        let pptx1 = native::encode_pptx("Main", &slides).unwrap();
        let pptx2 = native::encode_pptx("Main", &slides).unwrap();
        assert_eq!(
            pptx1, pptx2,
            "PPTX encoding must be byte-for-byte deterministic"
        );
        assert!(pptx1.starts_with(b"PK\x03\x04"));
        let pptx_str = String::from_utf8_lossy(&pptx1);
        assert!(pptx_str.contains("[Content_Types].xml"));
        assert!(pptx_str.contains("ppt/slides/slide1.xml"));
        assert!(pptx_str.contains("ppt/slides/slide2.xml"));
        assert!(pptx_str.contains("ppt/notesSlides/notesSlide1.xml"));
        assert!(pptx_str.contains("ppt/notesSlides/notesSlide2.xml"));
        assert!(pptx_str.contains("ppt/media/image1.png"));
        assert!(pptx_str.contains("ppt/media/image2.png"));
    }

    #[test]
    fn a_flow_target_resolves_against_the_screen_that_names_it() {
        assert_eq!(
            resolve_flow_doc("screens/Main.qml", "./detail/Detail.qml"),
            "screens/detail/Detail.qml"
        );
        assert_eq!(
            resolve_flow_doc("screens/Main.qml", "Detail.qml"),
            "screens/Detail.qml"
        );
        assert_eq!(
            resolve_flow_doc("screens/Main.qml", "../Other.qml"),
            "Other.qml"
        );
        assert_eq!(resolve_flow_doc("Main.qml", "Detail.qml"), "Detail.qml");
        assert_eq!(
            resolve_flow_doc("Main.qml", "../Outside.qml"),
            "../Outside.qml"
        );
        assert_eq!(
            resolve_flow_doc("screens/Main.qml", "/abs/X.qml"),
            "/abs/X.qml"
        );
        assert_eq!(
            resolve_flow_doc("screens/Main.qml", "qrc:/X.qml"),
            "qrc:/X.qml"
        );
    }

    const STATEFUL: &str = r#"import QtQuick

Rectangle {
    id: root
    width: 400
    states: [
        State {
            name: "alert"
            when: root.width < 600
        }
    ]
}
"#;

    #[test]
    fn the_base_slide_selects_no_state() {
        let edited = qml_for_base("Main.qml", STATEFUL)
            .unwrap()
            .expect("a rewrite");
        assert!(edited.contains(r#"state: """#), "{edited}");
        assert!(!edited.contains("when:"), "{edited}");
        let plain = "import QtQuick\n\nRectangle {\n    id: root\n}\n";
        assert_eq!(qml_for_base("Main.qml", plain).unwrap(), None);
    }

    #[cfg(feature = "native")]
    #[test]
    fn pdf_pages_carry_the_whole_notes() {
        let long: String = (1..=40)
            .map(|i| format!("Change {i}: item{i}.text = \"línea {i}\""))
            .collect::<Vec<_>>()
            .join("\n");
        let slides = vec![RenderedSlide {
            entry: SlideEntry {
                index: 1,
                doc: "Main.qml".to_owned(),
                state: None,
                owner: None,
                title: "Main".to_owned(),
                notes: Some(long.clone()),
            },
            png: sample_png([255, 255, 255, 255]),
            width: 4,
            height: 4,
        }];
        let pdf = native::encode_pdf("Main", &slides, DeckLayout::Slides).unwrap();
        let text = String::from_utf8_lossy(&pdf);
        let start = text.find("/Contents <FEFF").expect("a notes annotation") + 15;
        let end = start + text[start..].find('>').unwrap();
        let units: Vec<u16> = text[start..end]
            .as_bytes()
            .chunks(4)
            .map(|c| u16::from_str_radix(std::str::from_utf8(c).unwrap(), 16).unwrap())
            .collect();
        assert_eq!(String::from_utf16(&units).unwrap(), long);
        assert!(text.contains("/Annots [9 0 R]"), "{text}");
    }

    /// Every page content stream of a PDF, inflated: what each page draws.
    /// Read on the bytes: a lossy text of the PDF has its images' bytes
    /// replaced, so offsets found in it miss the streams after them.
    #[cfg(feature = "native")]
    fn page_streams(pdf: &[u8]) -> Vec<String> {
        use std::io::Read;
        const HEAD: &[u8] = b"<< /Filter /FlateDecode /Length ";
        let find = |from: usize, needle: &[u8]| {
            pdf[from..]
                .windows(needle.len())
                .position(|w| w == needle)
                .map(|i| from + i)
        };
        let mut pages = Vec::new();
        let mut at = 0;
        while let Some(head) = find(at, HEAD) {
            let digits = head + HEAD.len();
            let len_end = digits
                + pdf[digits..]
                    .iter()
                    .take_while(|b| b.is_ascii_digit())
                    .count();
            let len: usize = std::str::from_utf8(&pdf[digits..len_end])
                .unwrap()
                .parse()
                .unwrap();
            let start = find(len_end, b"stream\n").unwrap() + 7;
            let end = start + len;
            let mut out = String::new();
            flate2::read::ZlibDecoder::new(&pdf[start..end])
                .read_to_string(&mut out)
                .unwrap();
            pages.push(out);
            at = end;
        }
        pages
    }

    #[cfg(feature = "native")]
    #[test]
    fn a_handout_shows_the_slide_smaller_with_its_notes_beside_it() {
        let slide = |index: usize, notes: Option<&str>| RenderedSlide {
            entry: SlideEntry {
                index,
                doc: "Main.qml".to_owned(),
                state: None,
                owner: None,
                title: "Main".to_owned(),
                notes: notes.map(str::to_owned),
            },
            png: sample_png([255, 255, 255, 255]),
            width: 4,
            height: 4,
        };
        let slides = vec![
            slide(
                1,
                Some("Flow: nextBtn (tapped) -> open Detail.qml\nCheck contrast on the banner"),
            ),
            slide(2, None),
        ];
        let handout = native::encode_pdf("Main", &slides, DeckLayout::Handout).unwrap();
        assert_eq!(
            handout,
            native::encode_pdf("Main", &slides, DeckLayout::Handout).unwrap(),
            "a handout is byte-for-byte deterministic"
        );
        assert_ne!(
            handout,
            native::encode_pdf("Main", &slides, DeckLayout::Slides).unwrap()
        );
        let text = String::from_utf8_lossy(&handout);
        assert!(text.contains("/Count 2"), "{text}");
        let pages = page_streams(&handout);
        assert_eq!(pages.len(), 2);
        // The 4x4 slide is drawn 520 pt square at most: in the left column.
        let drawn = pages[0]
            .lines()
            .find(|l| l.ends_with("cm /Im1 Do Q"))
            .expect("the slide is drawn");
        let width: f64 = drawn.split(' ').nth(1).unwrap().parse().unwrap();
        assert!(width <= 520.0, "{drawn}");
        assert!(pages[0].contains("(Speaker notes) Tj"), "{}", pages[0]);
        assert!(
            pages[0].contains("(Flow: nextBtn \\(tapped\\) -> open Detail.qml) Tj"),
            "{}",
            pages[0]
        );
        assert!(
            pages[0].contains("(Check contrast on the banner) Tj"),
            "{}",
            pages[0]
        );
        assert!(pages[1].contains("(No speaker notes) Tj"), "{}", pages[1]);
        // The note annotation still holds the notes whole.
        assert!(text.contains("/Annots ["), "{text}");
    }

    #[cfg(feature = "native")]
    #[test]
    fn handout_notes_wrap_by_how_wide_helvetica_draws_them() {
        use native::{helvetica_text_width, wrap_note_lines_to_width};
        // Capital W is nearly twice Helvetica's average letter: twelve of
        // them in words still keep inside the column.
        let notes = ["WWWW"; 12].join(" ");
        let lines = wrap_note_lines_to_width(&notes, 150.0, 9.0, 10);
        assert!(lines.len() > 1, "{lines:?}");
        for line in &lines {
            assert!(helvetica_text_width(line, 9.0) <= 150.0, "{line:?}");
        }
        assert_eq!(lines.join(" "), notes, "no word is lost or cut");

        // A word wider than the column is split across lines, not cut.
        let url = format!("https://example.com/{}", "segment/".repeat(14));
        assert!(url.len() > 120);
        let lines = wrap_note_lines_to_width(&format!("See {url}"), 150.0, 9.0, 10);
        assert!(lines.len() > 2, "{lines:?}");
        for line in &lines {
            assert!(helvetica_text_width(line, 9.0) <= 150.0, "{line:?}");
        }
        assert_eq!(lines.concat(), format!("See{url}"), "{lines:?}");
        assert!(lines.iter().all(|l| !l.ends_with("...")), "{lines:?}");

        // Only notes past the last line end it with an ellipsis, still inside.
        let lines = wrap_note_lines_to_width(&format!("See {url}"), 150.0, 9.0, 2);
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[1].ends_with("..."), "{lines:?}");
        assert!(helvetica_text_width(&lines[1], 9.0) <= 150.0, "{lines:?}");
    }

    #[cfg(feature = "native")]
    #[test]
    fn slides_notes_band_wraps_by_how_wide_helvetica_draws_them() {
        use native::helvetica_text_width;
        // 128 capital Ws were 128 characters, inside the old count, yet drawn
        // about 1,027 pt wide at 8.5 pt: past the 960 pt page.
        let notes = "W".repeat(128);
        let slides = vec![RenderedSlide {
            entry: SlideEntry {
                index: 1,
                doc: "Main.qml".to_owned(),
                state: None,
                owner: None,
                title: "Main".to_owned(),
                notes: Some(notes.clone()),
            },
            png: sample_png([255, 255, 255, 255]),
            width: 4,
            height: 4,
        }];
        let pdf = native::encode_pdf("Main", &slides, DeckLayout::Slides).unwrap();
        let pages = page_streams(&pdf);
        let lines: Vec<&str> = pages[0]
            .lines()
            .filter(|l| l.starts_with("BT /F1 8.5 Tf"))
            .map(|l| {
                let start = l.find('(').unwrap() + 1;
                &l[start..l.rfind(") Tj").unwrap()]
            })
            .collect();
        assert!(lines.len() > 1, "{lines:?}");
        // The band's text starts at x = 36 and keeps 8 pt clear of its
        // right edge at 960 - 28.
        for line in &lines {
            assert!(helvetica_text_width(line, 8.5) <= 960.0 - 72.0, "{line:?}");
        }
        assert_eq!(lines.concat(), notes, "no letter is lost");
    }

    #[cfg(feature = "native")]
    #[test]
    fn a_title_of_wide_letters_ends_before_the_counter() {
        // The title's words and where they end, and where the counter starts.
        let header = |title: &str, layout: DeckLayout| -> (String, f64, f64) {
            let slides = vec![RenderedSlide {
                entry: SlideEntry {
                    index: 1,
                    doc: "Main.qml".to_owned(),
                    state: None,
                    owner: None,
                    title: title.to_owned(),
                    notes: None,
                },
                png: sample_png([255, 255, 255, 255]),
                width: 4,
                height: 4,
            }];
            let pdf = native::encode_pdf("Main", &slides, layout).unwrap();
            let page = page_streams(&pdf).remove(0);
            let line = |font: &str| -> (f64, String) {
                let line = page.lines().find(|l| l.starts_with(font)).unwrap();
                let words: Vec<&str> = line.split(' ').collect();
                let td = words.iter().position(|w| *w == "Td").unwrap();
                let said = &line[line.find('(').unwrap() + 1..line.rfind(") Tj").unwrap()];
                (words[td - 2].parse().unwrap(), said.to_owned())
            };
            let (x, said) = line("BT /F2 15 Tf");
            let (counter_x, counter) = line("BT /F1 10 Tf");
            assert_eq!(counter, "1 / 1");
            // Helvetica-Bold's own metrics: W is 944/1000 em, a period 278.
            let em: f64 = said
                .chars()
                .map(|c| if c == 'W' { 0.944 } else { 0.278 })
                .sum();
            (said, x + em * 15.0, counter_x)
        };
        for layout in [DeckLayout::Slides, DeckLayout::Handout] {
            // Sixty Ws are the most that fit; 86 were within the old count
            // of letters, yet drawn 1,218 pt wide on a 960 pt page.
            let fits = "W".repeat(60);
            let (said, right, counter_x) = header(&fits, layout);
            assert_eq!(said, fits, "a title that fits is whole");
            assert!(right + 12.0 <= counter_x, "{right} {counter_x}");
            for count in [61, 86, 200] {
                let (said, right, counter_x) = header(&"W".repeat(count), layout);
                assert!(said.ends_with("W..."), "{said}");
                assert!(right + 12.0 <= counter_x, "{right} {counter_x}: {said}");
                // No letter that had room is cut.
                assert!(right + 12.0 + 14.16 > counter_x, "{right} {counter_x}");
            }
        }
    }

    #[cfg(feature = "native")]
    #[test]
    fn a_zip_offset_past_32_bits_is_refused() {
        assert_eq!(native::zip_offset(u32::MAX as usize).unwrap(), u32::MAX);
        #[cfg(target_pointer_width = "64")]
        assert!(native::zip_offset(u32::MAX as usize + 1).is_err());
    }

    /// A stand-in for `ljos render`: it sources the staged project's
    /// `hook.sh`, then writes a small PNG to `--out`. Written once, so no
    /// test runs a file another thread still has open.
    #[cfg(all(feature = "native", unix))]
    pub(crate) fn fake_ljos() -> &'static Path {
        use std::os::unix::fs::PermissionsExt;
        static AT: std::sync::OnceLock<(tempfile::TempDir, std::path::PathBuf)> =
            std::sync::OnceLock::new();
        &AT.get_or_init(|| {
            let dir = tempfile::tempdir().unwrap();
            let at = dir.path().join("ljos");
            let png: String = sample_png([1, 2, 3, 255])
                .iter()
                .map(|b| format!("\\{b:03o}"))
                .collect();
            std::fs::write(
                &at,
                format!(
                    "#!/bin/sh\nstage=\"$2\"; entry=\"$4\"; out=\"${{12}}\"\n\
                     if [ -f \"$stage/hook.sh\" ]; then . \"$stage/hook.sh\" || exit 1; fi\n\
                     printf '{png}' > \"$out\"\n"
                ),
            )
            .unwrap();
            std::fs::set_permissions(&at, std::fs::Permissions::from_mode(0o755)).unwrap();
            (dir, at)
        })
        .1
    }

    /// A project of `Main.qml` (`STATEFUL`) and `hook.sh`.
    #[cfg(all(feature = "native", unix))]
    fn deck_project(hook: &str) -> (tempfile::TempDir, Vec<FileEntry>) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("Main.qml"), STATEFUL).unwrap();
        std::fs::write(dir.path().join("hook.sh"), hook).unwrap();
        let files = ["Main.qml", "hook.sh"]
            .map(|path| FileEntry {
                path: path.to_owned(),
                bytes: 0,
            })
            .to_vec();
        (dir, files)
    }

    #[cfg(feature = "native")]
    fn plan_of(states: &[Option<&str>]) -> DeckPlan {
        DeckPlan {
            slides: states
                .iter()
                .enumerate()
                .map(|(i, state)| SlideEntry {
                    index: i + 1,
                    doc: "Main.qml".to_owned(),
                    state: state.map(str::to_owned),
                    owner: None,
                    title: "Main".to_owned(),
                    notes: None,
                })
                .collect(),
            screens: vec!["Main.qml".to_owned()],
            width: 4,
            height: 4,
            left_out: Vec::new(),
        }
    }

    #[cfg(all(feature = "native", unix))]
    #[test]
    fn a_read_only_screen_still_renders_its_states() {
        use std::os::unix::fs::PermissionsExt;
        let (project, files) = deck_project("");
        let main = project.path().join("Main.qml");
        std::fs::set_permissions(&main, std::fs::Permissions::from_mode(0o444)).unwrap();
        let rendered = native::render_slides(
            native::stage(project.path(), &files, &[]).unwrap().path(),
            &plan_of(&[None, Some("alert")]),
            fake_ljos(),
        )
        .unwrap();
        assert_eq!(rendered.len(), 2);
        assert_eq!(std::fs::read_to_string(&main).unwrap(), STATEFUL);
    }

    #[cfg(all(feature = "native", unix))]
    #[test]
    fn each_slide_renders_the_state_it_names() {
        let log = tempfile::tempdir().unwrap();
        let at = log.path().join("seen");
        let hook = format!(
            "{{ echo '--- slide'; cat \"$stage/$entry\"; }} >> '{}'\n",
            at.display()
        );
        let (project, files) = deck_project(&hook);
        native::render_slides(
            native::stage(project.path(), &files, &[]).unwrap().path(),
            &plan_of(&[None, Some("alert")]),
            fake_ljos(),
        )
        .unwrap();
        let seen = std::fs::read_to_string(&at).unwrap();
        let slides: Vec<&str> = seen
            .split("--- slide\n")
            .filter(|s| !s.is_empty())
            .collect();
        assert_eq!(slides.len(), 2, "{seen}");
        assert!(
            slides[0].contains(r#"state: """#) && !slides[0].contains("when:"),
            "{seen}"
        );
        assert!(slides[1].contains(r#"state: "alert""#), "{seen}");
    }

    #[cfg(all(feature = "native", unix))]
    #[test]
    fn a_screen_reads_files_through_the_projects_links() {
        let (project, mut files) =
            deck_project("[ -f \"$stage/assets/logo.png\" ] || { echo no logo >&2; exit 1; }\n");
        std::fs::create_dir(project.path().join("pictures")).unwrap();
        std::fs::write(project.path().join("pictures/logo.png"), b"logo").unwrap();
        std::os::unix::fs::symlink("pictures", project.path().join("assets")).unwrap();
        files.push(FileEntry {
            path: "pictures/logo.png".to_owned(),
            bytes: 4,
        });
        let links = [crate::export::LinkEntry {
            path: "assets".to_owned(),
            to: "pictures".to_owned(),
        }];
        let rendered = native::render_slides(
            native::stage(project.path(), &files, &links)
                .unwrap()
                .path(),
            &plan_of(&[None]),
            fake_ljos(),
        );
        assert!(rendered.is_ok(), "{:?}", rendered.err());
    }

    #[cfg(all(feature = "native", unix))]
    #[test]
    fn a_deck_renders_the_files_it_was_staged_from() {
        let log = tempfile::tempdir().unwrap();
        let at = log.path().join("seen");
        let (project, files) =
            deck_project(&format!("cat \"$stage/$entry\" >> '{}'\n", at.display()));
        let staged = native::stage(project.path(), &files, &[]).unwrap();
        // A save after the plan, while the slides render.
        std::fs::write(project.path().join("Main.qml"), "saved later").unwrap();
        native::render_slides(staged.path(), &plan_of(&[Some("alert")]), fake_ljos()).unwrap();
        let seen = std::fs::read_to_string(&at).unwrap();
        assert!(seen.contains(r#"state: "alert""#), "{seen}");
        assert!(!seen.contains("saved later"), "{seen}");
    }

    #[cfg(all(feature = "native", unix))]
    #[test]
    fn a_screen_that_cannot_be_put_back_fails_the_deck() {
        // The render leaves a directory where the staged screen was, so the
        // original cannot be written back over the state slide's rewrite,
        // whatever the permissions of whoever runs the test (root ignores a
        // read-only mode).
        let (project, files) = deck_project("rm \"$stage/$entry\" && mkdir \"$stage/$entry\"\n");
        let rendered = native::render_slides(
            native::stage(project.path(), &files, &[]).unwrap().path(),
            &plan_of(&[Some("alert")]),
            fake_ljos(),
        );
        let err = rendered.expect_err("a slide whose source was not restored");
        assert!(err.message.contains("restoring"), "{}", err.message);
    }
}
