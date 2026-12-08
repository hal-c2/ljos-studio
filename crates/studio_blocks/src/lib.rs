//! Studio's blocks: what Studio's shell binds (DESIGN.md, S3 "As built").
//!
//! `Studio.Workspace` publishes the session as plain JS values and takes
//! one action, `dispatch(tool, args)`, which is a Studio tool call through
//! [`StudioServer::call`], the same call an agent makes over MCP. So the
//! shell has no way into the session an agent lacks, and a gesture leaves
//! the same file text and history as the agent's call.
//!
//! `Studio.PreviewPicture` draws the latest picture of the preview a
//! workspace shows.
//!
//! `Studio.ShellStatus` tells the window why the last reload of its shell
//! failed, which a shell that is still running cannot know itself:
//! [`reloaded`] is the host's word for it (DESIGN.md, S4 "As built").
//!
//! [`register`] declares the types, on any Engine (a compile's throwaway
//! one too). [`serve`] hands the real Engine the session; a workspace made
//! without it refuses every gesture.

pub mod shell;

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::hash::Hasher;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use ljos::item::{self, DisplayListBuilder, ImageHandle, ItemPaint, TextEngine, kurbo};
use ljos::prelude::*;
use ljos::task::{self, Lane};
use ljos_mcp_core::{CallCtx, Cap, CapSet, McpSurface};
use serde_json::{Value as Json, json};
use studio_mcp::StudioServer;
use studio_mcp::view::{PictureOf, View};

/// Declares `Studio.Workspace`, `Studio.PreviewPicture` and
/// `Studio.ShellStatus`.
pub fn register(engine: &Engine) {
    engine.register_module(ljos::module!(
        "Studio" 1.0 => [Workspace, PreviewPicture, ShellStatus]
    ));
    item::register_paint_item::<PreviewPicture>(engine, read_picture);
}

/// Gives the workspaces of `engine` the session `server` serves, and has
/// them republish after every write to it, whoever made it: an agent on
/// another thread too. Call it on the Engine's thread, once.
pub fn serve(engine: &Engine, server: Arc<StudioServer>) {
    let context = engine.extension::<Context>();
    let writes = Arc::clone(&context.writes);
    let posted = Arc::new(AtomicBool::new(false));
    let post = Platform::of(engine).poster();
    // One job in the inbox at most, however many writes come before the UI
    // thread runs it: it reads the session as it is by then.
    let watcher: studio_mcp::Watcher = Arc::new(move || {
        writes.fetch_add(1, Ordering::SeqCst);
        if !posted.swap(true, Ordering::SeqCst) {
            let posted = Arc::clone(&posted);
            post.send(move |engine| {
                posted.store(false, Ordering::SeqCst);
                refresh_all(engine);
            });
        }
    });
    lock(&server.studio()).watch(watcher);
    let tools = tool_rows(&server);
    *context.server.borrow_mut() = Some(server);
    let made = context.workspaces.borrow().clone();
    for ws in made {
        let _ = Cx::new(engine, ws).set(Workspace::TOOLS, tools.clone());
    }
}

/// The tools a person may call, as `Workspace.tools` lists them.
fn tool_rows(server: &StudioServer) -> Json {
    let names = |schema: Option<&Json>| -> Vec<Json> {
        schema
            .and_then(Json::as_object)
            .map(|o| o.keys().map(|k| json!(k)).collect())
            .or_else(|| schema.and_then(Json::as_array).cloned())
            .unwrap_or_default()
    };
    server
        .tools()
        .visible(person().caps)
        .map(|d| {
            json!({
                "name": d.name,
                "description": d.description,
                "writes": !d.annotations.read_only,
                "args": names(d.input_schema.get("properties")),
                "needs": names(d.input_schema.get("required")),
            })
        })
        .collect()
}

/// The project's targets a preview opens on, widest first: the order
/// their frames sit side by side.
fn target_rows(view: &View) -> Json {
    view.targets
        .iter()
        .map(|t| json!({"name": t.name, "width": t.width, "height": t.height}))
        .collect()
}

/// What the workspaces of one Engine share.
#[derive(Default)]
struct Context {
    server: RefCell<Option<Arc<StudioServer>>>,
    workspaces: RefCell<Vec<ObjectId>>,
    /// How many times the session told of a change. A view read after the
    /// count was `n` shows every change up to `n`.
    writes: Arc<AtomicU64>,
    statuses: RefCell<Vec<ObjectId>>,
    /// When a lease shown ends and the workspaces read the session again;
    /// `None` when no wake waits.
    wake_at: std::cell::Cell<Option<Instant>>,
    /// What the last reload said, for a status made after it.
    reload_error: RefCell<String>,
}

/// The session a shell binds: its state as plain JS values, and one
/// action.
#[derive(LjosObject)]
#[ljos(
    module = "Studio",
    name = "Workspace",
    block,
    category = "Studio",
    summary = "A Studio session: documents, layers, inspector, palette, tokens, history and preview"
)]
pub struct Workspace {
    /// The project's documents, as paths from its root.
    #[ljos(readonly, notify)]
    pub documents: Json,
    /// The pictures in the project's `assets/`, for the Insert tab.
    #[ljos(readonly, notify)]
    pub assets: Json,
    /// Every file of the project, documents too: `path`, and whether it is
    /// `open` in an editor, `dirty` with edits not saved, changed on disk
    /// under them (`outside`), and its `stamp`, one more each time it took
    /// the disk's text.
    #[ljos(readonly, notify)]
    pub files: Json,
    /// Where the project is, as a person reads it.
    #[ljos(readonly, notify)]
    pub folder: String,
    /// The folders opened last, newest first.
    #[ljos(readonly, notify)]
    pub recent: Json,
    /// The preview's picture may be out of date after a click: the shell
    /// calls `lookAgain` every so often until this is false.
    #[ljos(readonly, notify)]
    pub settling: bool,
    /// A click on the canvas is a click on the running app. The shell sets it.
    #[ljos(notify)]
    pub playing: bool,
    /// How many pictures of the preview have been asked for.
    #[ljos(readonly, notify)]
    pub looks: i32,
    /// The project's directory has nothing in it yet.
    #[ljos(readonly, notify)]
    pub blank: bool,
    /// The document the window shows. The shell sets it; the rest of the
    /// state follows.
    #[ljos(notify, change = Self::doc_changed)]
    pub doc: String,
    /// `doc`'s generation, which an edit of its text is based on.
    #[ljos(readonly, notify)]
    pub generation: f64,
    #[ljos(readonly, notify)]
    pub text: String,
    /// One row per object, in order: `node`, `type`, `id`, `depth`,
    /// `label`, `parent` and `index`, its place as `node_move` counts,
    /// `comments`, how many open review comments are on it, and `held`,
    /// who else holds it (empty when nobody does).
    #[ljos(readonly, notify)]
    pub layers: Json,
    /// The handle of the selected object of `doc`; empty when none is.
    #[ljos(readonly, notify)]
    pub selected: String,
    /// The handles of every selected object of `doc`; `selected` is the first.
    #[ljos(readonly, notify)]
    pub chosen: Json,
    /// The selected object's place in `text` (`start`, `end`, in the
    /// characters a script counts).
    #[ljos(readonly, notify)]
    pub selection: Json,
    /// The selected object's bindings as written: `name`, `value`.
    #[ljos(readonly, notify)]
    pub inspector: Json,
    /// The selected object's states: `name`, `when`?, and `changes`, each
    /// `target`, `name`, `value` as written.
    #[ljos(readonly, notify)]
    pub states: Json,
    /// The roles of the data the selected object sees, which a delegate's
    /// bindings read as `model.<role>`.
    #[ljos(readonly, notify)]
    pub roles: Json,
    /// The selected object's signals, which a flow may handle: `name`,
    /// `arguments` (each `name`, `type`) and `change` for a property's
    /// change signal.
    #[ljos(readonly, notify)]
    pub signals: Json,
    /// What the selected object can be given: `name`, `type` and, for an
    /// enum, `values` as a file writes them.
    #[ljos(readonly, notify)]
    pub offers: Json,
    /// The open document's flow: `states`, the root's, the base state
    /// (`""`) first, and `edges`, each `kind` (`transition` or
    /// `interaction`), `from` (`*` for any), `to`, `label`, and an
    /// interaction's `trigger` and `signal` (empty for a `TapHandler`'s).
    #[ljos(readonly, notify)]
    pub flow: Json,
    /// The project's blocks, then Studio's starter sections it has not
    /// placed yet: `module`, `name`, `summary`, `category`, `slots`, `doc`,
    /// the document it is written in, and `starter`.
    #[ljos(readonly, notify)]
    pub palette: Json,
    /// The toolkit types the document can place, by module.
    #[ljos(readonly, notify)]
    pub toolkit: Json,
    /// The root's states, which stay editable while another object is selected.
    #[ljos(readonly, notify)]
    pub root_states: Json,
    /// What other writers hold (`node_select` with `hold`): `doc`, `node`,
    /// `holder`, `ends_in_ms`. A layer another holds, or that is in one,
    /// names the holder in `held`; the window's edit of it is refused.
    #[ljos(readonly, notify)]
    pub leases: Json,
    /// What is wrong in the running preview now: `severity` (`warning` or
    /// `error`), `message`, `file`, `line` (0 when not known) and `node`,
    /// the handle of the object written on that line (empty when not
    /// known). It empties as the problems are fixed.
    #[ljos(readonly, notify)]
    pub problems: Json,
    /// `problems` is full and the preview had more.
    #[ljos(readonly, notify)]
    pub problems_dropped: bool,
    /// What the person's undo and redo would take back and do again,
    /// latest last; an agent's edits are its own to undo.
    #[ljos(readonly, notify)]
    pub done: Json,
    #[ljos(readonly, notify)]
    pub undone: Json,
    /// The project's review comments: `id`, `doc`, `node` (empty once
    /// orphaned, or while its document was not read), `text`, `replies`,
    /// the latest `reply` and its `replier`, `resolved`, `orphaned` and
    /// `label`, its object as the layers panel names it. Each layer counts
    /// its open ones in `comments`.
    #[ljos(readonly, notify)]
    pub comments: Json,
    /// The preview of `doc`, or `null`: `target`, `width`, `height`,
    /// `state`, `variant` (the root's state its breakpoint turns on, or
    /// empty), `fit` (`screen`, or `content` when as tall as what it lays
    /// out), `generation` (what it shows: 1, and one more each reload
    /// it applied) and `picture` (the generation of the picture drawn; 0
    /// for none yet).
    #[ljos(readonly, notify)]
    pub preview: Json,
    /// Why the last gesture was refused; empty after one that was answered.
    #[ljos(readonly, notify)]
    pub error: String,
    /// Why `doc`'s objects are not listed: its text does not parse.
    #[ljos(readonly, notify)]
    pub problem: String,
    /// Whether the session can run previews.
    #[ljos(readonly, notify)]
    pub previews: bool,
    /// The theme file `Ljos.Design` reads for `doc`, from the project's
    /// root.
    #[ljos(readonly, notify)]
    pub theme: String,
    /// Every role of `Ljos.Design`: `token`, `kind`, `set` (the theme
    /// file sets it), a colour's `light` and `dark`, any other role's
    /// `value` as JSON writes it. Read again after every write, so a
    /// `theme_set` shows at once.
    #[ljos(readonly, notify)]
    pub tokens: Json,
    /// The tools a person's gestures may call, so a shell can offer every
    /// one by name (the command palette): `name`, `description`, `writes`
    /// (it may change the project), `args` (its arguments' names) and
    /// `needs` (those it cannot go without).
    #[ljos(readonly, notify)]
    pub tools: Json,
    #[ljos(skip)]
    queue: Rc<RefCell<Queue>>,
}

/// Each list starts empty, not null, so a shell's bindings read it before
/// the first view arrives as they read it after: a shell that throws while
/// it is made is not shown (`ShellLoader`).
impl Default for Workspace {
    fn default() -> Self {
        let none = || Json::Array(Vec::new());
        Self {
            documents: none(),
            tools: none(),
            assets: none(),
            files: none(),
            folder: String::new(),
            recent: none(),
            settling: false,
            playing: false,
            looks: 0,
            blank: false,
            doc: String::new(),
            generation: 0.0,
            text: String::new(),
            layers: none(),
            selected: String::new(),
            chosen: json!([]),
            selection: json!({"start": 0, "end": 0}),
            inspector: none(),
            states: none(),
            roles: none(),
            signals: none(),
            offers: none(),
            flow: json!({"states": [], "edges": []}),
            palette: none(),
            toolkit: none(),
            root_states: none(),
            done: none(),
            undone: none(),
            leases: none(),
            problems: none(),
            problems_dropped: false,
            preview: Json::Null,
            error: String::new(),
            problem: String::new(),
            previews: false,
            theme: String::new(),
            tokens: none(),
            comments: none(),
            queue: Rc::default(),
        }
    }
}

#[ljos_impl]
impl Workspace {
    /// A gesture's tool call was answered: the tool's name, its answer, and
    /// what it was asked, for a panel that must know the answer is to its call.
    #[ljos(signal)]
    fn answered(tool: String, answer: Json, asked: Json);

    /// A gesture's tool call was refused: the tool's name and the error
    /// (`code`, `message`, `details`) an agent would be given, and what it was
    /// asked.
    #[ljos(signal)]
    fn refused(tool: String, error: Json, asked: Json);

    /// Calls the Studio tool `tool` with `args`. Calls run in the order
    /// they were made, one at a time, off the UI thread; `answered` or
    /// `refused` tells how each went.
    #[ljos(invokable)]
    fn dispatch(cx: &Cx, tool: String, args: Json) -> Result<(), EngineError> {
        enqueue(
            cx.engine,
            cx.this,
            Job::Call {
                tool,
                args,
                follows: false,
            },
        );
        Ok(())
    }

    /// Whether `text` is a literal as QML reads one. The inspector asks before
    /// it writes, and a call could only answer after.
    #[ljos(invokable)]
    fn literal(_cx: &Cx, text: String) -> Result<bool, EngineError> {
        Ok(studio_core::is_literal_text(&text))
    }

    /// `dispatch` for a call that follows from what the person just did and
    /// is no gesture of its own: it leaves the refusal on the window's line,
    /// and says its own refusal only when that line is empty.
    #[ljos(invokable)]
    fn follow(cx: &Cx, tool: String, args: Json) -> Result<(), EngineError> {
        enqueue(
            cx.engine,
            cx.this,
            Job::Call {
                tool,
                args,
                follows: true,
            },
        );
        Ok(())
    }

    /// `dispatch` for a call that takes as long as a program it runs (a
    /// site's build): run aside from the queue, so the person's gestures
    /// are not held behind it. `answered` or `refused` tells how it went;
    /// what it wrote reaches the panels as any write does.
    #[ljos(invokable)]
    fn aside(cx: &Cx, tool: String, args: Json) -> Result<(), EngineError> {
        aside(cx.engine, cx.this, tool, args);
        Ok(())
    }

    /// The person chose `folder` in the window's folder dialog, so a call
    /// may open it: no tool call can say so itself.
    #[ljos(invokable, name = "chooseFolder")]
    fn choose_folder(cx: &Cx, folder: String) -> Result<(), EngineError> {
        if let Some(server) = cx.engine.extension::<Context>().server.borrow().as_ref() {
            server.choose_folder(&folder);
        }
        Ok(())
    }

    /// Fetches the preview's picture again while `settling`.
    #[ljos(invokable, name = "lookAgain")]
    fn look_again(cx: &Cx) -> Result<(), EngineError> {
        let Some(queue) = queue_of(cx.engine, cx.this) else {
            return Ok(());
        };
        let generation = {
            let q = queue.borrow();
            let waiting = q.jobs.iter().any(|j| matches!(j, Job::Picture { .. }));
            (q.settling.is_some() && !waiting).then_some(q.fetched)
        };
        if let Some(generation) = generation {
            enqueue(
                cx.engine,
                cx.this,
                Job::Picture {
                    generation,
                    looks: Vec::new(),
                },
            );
        }
        Ok(())
    }

    /// While on, the picture follows what the preview draws: an app that
    /// animates for ever stays current, and one at rest is asked nothing.
    #[ljos(invokable, name = "followPicture")]
    fn follow_picture(cx: &Cx, on: bool) -> Result<(), EngineError> {
        let Some(queue) = queue_of(cx.engine, cx.this) else {
            return Ok(());
        };
        queue.borrow_mut().follow_wanted = on;
        if on {
            follow(cx.engine, cx.this);
        } else {
            let mut q = queue.borrow_mut();
            if let Some(stop) = q.following.take() {
                stop.stop();
            }
        }
        Ok(())
    }

    #[ljos(on_complete)]
    fn completed(cx: &Cx) -> Result<(), EngineError> {
        let context = cx.engine.extension::<Context>();
        context.workspaces.borrow_mut().push(cx.this);
        let tools = context.server.borrow().as_deref().map(tool_rows);
        if let Some(tools) = tools {
            cx.set(Workspace::TOOLS, tools)?;
            enqueue(cx.engine, cx.this, Job::Refresh);
        }
        Ok(())
    }

    fn doc_changed(cx: &Cx, _: PropIndex) {
        enqueue(cx.engine, cx.this, Job::Refresh);
    }
}

/// A workspace's calls waiting their turn, and what it last showed.
#[derive(Default)]
struct Queue {
    jobs: VecDeque<Job>,
    /// A job runs off the UI thread.
    busy: bool,
    /// The session's write count the published view was read at.
    published: u64,
    /// The preview generation the last picture was fetched for, drawn or
    /// not, so a picture that cannot be had is not asked for again until
    /// the preview changes.
    fetched: u64,
    /// The preview's size when last published: a new size is a new picture
    /// of the same generation.
    size: (u32, u32),
    /// The document of the preview when last published: each preview counts
    /// its own generations, so another document's number says nothing.
    previewed: String,
    image: Option<ImageHandle>,
    /// The generation `image` shows.
    picture: u64,
    /// What `image`'s pixels hash to, so a look that finds the same picture
    /// draws nothing.
    pixels: u64,
    /// How many different pictures have been drawn.
    shots: u64,
    /// The preview's clicks already looked at.
    clicks: u64,
    settling: Option<Settling>,
    /// Pictures asked for.
    looks: i32,
    /// Play mode wants the picture to follow the preview.
    follow_wanted: bool,
    /// What stops the thread waiting on the preview, while there is one.
    following: Option<Arc<Stop>>,
    /// The thread waiting on what the previewed app logs.
    logging: Option<Arc<Stop>>,
    /// A refresh wanted one while it waited: its preview may be another.
    log_wanted: bool,
    /// The lists last set, by the property's name.
    given: HashMap<&'static str, Json>,
    /// The last picture of the document on each target it was shown on, by
    /// the target's name, with the document's generation it was drawn at:
    /// what the canvas shows in a target's frame while the preview runs on
    /// another.
    kept: HashMap<String, (ImageHandle, u64)>,
}

impl Drop for Queue {
    /// `followPicture(false)` is not called on a Workspace going away, and
    /// its threads would go on waiting on the preview for it.
    fn drop(&mut self) {
        for stop in [self.following.take(), self.logging.take()]
            .into_iter()
            .flatten()
        {
            stop.stop();
        }
    }
}

/// Looking again after a click. Nothing tells Studio when the app has come to
/// rest outside play mode, where nothing follows it, so the picture is fetched
/// until it stops changing, a bounded number of times: a click on an app that
/// animates for ever must not cost a screenshot for ever.
struct Settling {
    looks_left: u32,
    same: u32,
}

impl Settling {
    /// A click may take a frame or two to show, so one unchanged picture does
    /// not mean it is over.
    const SAME: u32 = 3;
    const LOOKS: u32 = 30;
}

#[derive(Clone)]
enum Job {
    Call {
        tool: String,
        args: Json,
        follows: bool,
    },
    /// Read the session again.
    Refresh,
    /// Fetch the preview's picture.
    Picture {
        generation: u64,
        /// The follower's looks this picture answers. Theirs alone: one
        /// already being painted when they asked shows the app from before.
        /// A job dropped unrun drops them, and the follower stops waiting.
        looks: Vec<mpsc::Sender<()>>,
    },
}

/// What a job did, read off the UI thread.
enum Done {
    Call {
        tool: String,
        args: Json,
        follows: bool,
        answer: Result<Json, Json>,
        /// With the session's write count it was read at; none for a call
        /// that changes nothing shown.
        view: Option<(View, u64)>,
    },
    Refresh {
        view: View,
        seen: u64,
    },
    Picture {
        generation: u64,
        looks: Vec<mpsc::Sender<()>>,
        /// Width, height, pixels, and what the pixels hash to.
        picture: Result<(u32, u32, Vec<u8>, u64), String>,
        /// What it was taken of.
        shown: Option<PictureOf>,
    },
}

/// A call from the window: a person, who may do anything an agent may.
/// The name is what the session counts as one writer, so the window's
/// Undo takes the person's edits and an agent's lease holds against them.
fn person() -> CallCtx {
    CallCtx {
        client: Some(studio_mcp::PERSON.to_owned()),
        ..CallCtx::new(CapSet::of([Cap::Inspect, Cap::Mutate, Cap::Run, Cap::Fs]))
    }
}

fn enqueue(engine: &Engine, ws: ObjectId, job: Job) {
    let Some(queue) = queue_of(engine, ws) else {
        return;
    };
    admit(&queue, job, || pump(engine, ws));
}

/// Puts `job` in line, then `start`s the next job if none runs. A job joined
/// or already waiting starts it too: one the pool could not take waits in
/// an idle line for the next gesture, whatever that gesture is.
fn admit(queue: &RefCell<Queue>, job: Job, start: impl FnOnce()) {
    {
        let mut q = queue.borrow_mut();
        // A refresh reads the whole session, so one waiting is enough.
        let waiting_refresh =
            matches!(job, Job::Refresh) && q.jobs.iter().any(|j| matches!(j, Job::Refresh));
        if !waiting_refresh {
            if let Some(turned) = wheel_of(&job)
                && let Some(waiting) = waiting_wheel(&mut q.jobs, &job)
            {
                waiting["dx"] = json!(turned.dx + number(&waiting["dx"]));
                waiting["dy"] = json!(turned.dy + number(&waiting["dy"]));
            } else {
                q.jobs.push_back(job);
            }
        }
    }
    start();
}

/// A turn of the wheel the window sends: `preview_state` with a `scroll`
/// and nothing else.
struct Turned {
    x: f64,
    y: f64,
    dx: f64,
    dy: f64,
}

fn wheel_of(job: &Job) -> Option<Turned> {
    let Job::Call { tool, args, .. } = job else {
        return None;
    };
    let only_scroll = args.as_object().is_some_and(|a| a.len() == 1);
    if tool != "preview_state" || !only_scroll {
        return None;
    }
    let scroll = args.get("scroll")?;
    Some(Turned {
        x: scroll["x"].as_f64()?,
        y: scroll["y"].as_f64()?,
        dx: number(&scroll["dx"]),
        dy: number(&scroll["dy"]),
    })
}

/// The `scroll` of a turn still waiting at the same point that `job` can
/// join: turns that come while one is going in reach the app together, as
/// one, rather than each after the one before. Only a refresh or a picture
/// may be queued after it, so nothing the person did comes out of order.
fn waiting_wheel<'q>(jobs: &'q mut VecDeque<Job>, job: &Job) -> Option<&'q mut Json> {
    let (Some(turned), Job::Call { follows, .. }) = (wheel_of(job), job) else {
        return None;
    };
    let last = jobs.iter().rposition(|j| matches!(j, Job::Call { .. }))?;
    let joins = wheel_of(&jobs[last]).is_some_and(|w| w.x == turned.x && w.y == turned.y);
    match &mut jobs[last] {
        Job::Call {
            args,
            follows: theirs,
            ..
        } if joins && theirs == follows => args.get_mut("scroll"),
        _ => None,
    }
}

fn number(value: &Json) -> f64 {
    value.as_f64().unwrap_or(0.0)
}

fn queue_of(engine: &Engine, ws: ObjectId) -> Option<Rc<RefCell<Queue>>> {
    engine.with(ws, |w: &Workspace| Rc::clone(&w.queue)).ok()
}

/// Starts the next job when none runs.
fn pump(engine: &Engine, ws: ObjectId) {
    let Some(queue) = queue_of(engine, ws) else {
        return;
    };
    let job = {
        let mut q = queue.borrow_mut();
        if q.busy {
            return;
        }
        let Some(job) = q.jobs.pop_front() else {
            return;
        };
        q.busy = true;
        job
    };
    let context = engine.extension::<Context>();
    let server = context.server.borrow().clone();
    let Some(server) = server else {
        queue.borrow_mut().busy = false;
        if let Job::Call { tool, args, .. } = job {
            let error = json!({"code": "unavailable", "message": "no Studio session is served"});
            let _ = Workspace::emit_refused(&Cx::new(engine, ws), tool, error, args);
        }
        return;
    };
    let writes = Arc::clone(&context.writes);
    let doc = engine.get(ws, Workspace::DOC).unwrap_or_default();
    // A person's gestures are the screen's work: the visible lane, ahead
    // of what prefetches.
    let kept = job.clone();
    let called = match &job {
        Job::Call { tool, args, .. } => Some((tool.clone(), args.clone())),
        _ => None,
    };
    let refreshing = matches!(job, Job::Refresh);
    let spawned = task::spawn_in(
        engine,
        Lane::Visible,
        move || run(&server, &writes, &doc, job),
        move |engine, done| {
            if !engine.is_alive(ws) {
                return;
            }
            if let Some(queue) = queue_of(engine, ws) {
                queue.borrow_mut().busy = false;
            }
            // A read that panics never catches up, and would ask again for ever.
            let again = done.is_ok() || !refreshing;
            match done {
                Ok(done) => finish(engine, ws, done),
                Err(panic) => {
                    let message = panic.message().to_owned();
                    let _ = engine.set(ws, Workspace::ERROR, message.clone());
                    // Whoever asked is still waiting for the answer.
                    if let Some((tool, args)) = called {
                        let error = json!({"code": "internal", "message": message});
                        let _ = Workspace::emit_refused(&Cx::new(engine, ws), tool, error, args);
                    }
                }
            }
            if again {
                refresh_if_behind(engine, ws);
            }
            pump(engine, ws);
        },
    );
    if spawned.is_err() {
        // The pool's queue is full: the job keeps its place, first, and
        // waits for the next gesture or write to ask again.
        let mut q = queue.borrow_mut();
        q.busy = false;
        q.jobs.push_front(kept);
    }
}

fn aside(engine: &Engine, ws: ObjectId, tool: String, args: Json) {
    let server = engine.extension::<Context>().server.borrow().clone();
    let Some(server) = server else {
        let error = json!({"code": "unavailable", "message": "no Studio session is served"});
        let _ = Workspace::emit_refused(&Cx::new(engine, ws), tool, error, args);
        return;
    };
    let (asked, called) = ((tool.clone(), args.clone()), (tool.clone(), args.clone()));
    let spawned = task::spawn_for(
        engine,
        format!("Studio's {tool}"),
        Some(ws),
        move || {
            server
                .call(&tool, &person(), args)
                .map(|reply| reply.structured)
                .map_err(|e| refusal(e.to_value()))
        },
        move |engine, done| {
            if !engine.is_alive(ws) {
                return;
            }
            let cx = Cx::new(engine, ws);
            let (tool, args) = called;
            let _ = match done {
                Ok(Ok(answer)) => Workspace::emit_answered(&cx, tool, answer, args),
                Ok(Err(error)) => Workspace::emit_refused(&cx, tool, error, args),
                Err(panic) => {
                    let error = json!({"code": "internal", "message": panic.message()});
                    Workspace::emit_refused(&cx, tool, error, args)
                }
            };
        },
    );
    if spawned.is_err() {
        let (tool, args) = asked;
        let error = json!({
            "code": "unavailable",
            "message": "Studio is busy with other work; try again in a moment",
        });
        let _ = Workspace::emit_refused(&Cx::new(engine, ws), tool, error, args);
    }
}

/// Runs a job off the UI thread.
fn run(server: &StudioServer, writes: &AtomicU64, doc: &str, job: Job) -> Done {
    let read = || {
        let studio = server.studio();
        let mut studio = lock(&studio);
        // Under the lock no write can come between the count and the view.
        let seen = writes.load(Ordering::SeqCst);
        (studio.view(doc), seen)
    };
    match job {
        Job::Call {
            tool,
            args,
            follows,
        } => {
            let answer = server
                .call(&tool, &person(), args.clone())
                .map(|reply| reply.structured)
                .map_err(|e| refusal(e.to_value()));
            // Reading where things are changes nothing a panel shows.
            let view = (!is_geometry(&tool, &args)).then(read);
            Done::Call {
                tool,
                args,
                follows,
                answer,
                view,
            }
        }
        Job::Refresh => {
            let (view, seen) = read();
            Done::Refresh { view, seen }
        }
        Job::Picture { generation, looks } => {
            let args = json!({"format": "png", "max_size": 1280});
            let mut shown = None;
            let picture = server
                .shown_picture(&person(), args)
                .map_err(|e| e.to_string())
                .and_then(|(reply, taken_of)| {
                    shown = taken_of;
                    let image = reply
                        .images
                        .into_iter()
                        .find(|i| i.mime == "image/png")
                        .ok_or_else(|| "the preview answered no PNG".to_owned())?;
                    // Here, not where it lands: hashing a window's pixels is
                    // milliseconds the engine's thread has no use for.
                    let (w, h, rgba) = decode(&image.data)?;
                    let pixels = hash_of(&rgba);
                    Ok((w, h, rgba, pixels))
                });
            Done::Picture {
                generation,
                looks,
                picture,
                shown,
            }
        }
    }
}

/// A refusal as the shell is given it: `code`, `message`, `details`. An
/// MCP error wraps them in `error`.
fn refusal(mut error: Json) -> Json {
    match error.get_mut("error") {
        Some(inner) => inner.take(),
        None => error,
    }
}

/// A PNG as straight RGBA, 8 bits a channel.
fn decode(data: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(data));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let size = reader
        .output_buffer_size()
        .ok_or_else(|| "the picture is too large".to_owned())?;
    let mut buf = vec![0; size];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    buf.truncate(info.buffer_size());
    let pixels = (info.width as usize) * (info.height as usize);
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => buf
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|&[r, g, b]| [r, g, b, 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => buf
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|&[g, a]| [g, g, g, a])
            .collect(),
        png::ColorType::Grayscale => buf.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::Indexed => return Err("an indexed picture was not expanded".to_owned()),
    };
    debug_assert_eq!(rgba.len(), pixels * 4);
    Ok((info.width, info.height, rgba))
}

/// A call that only reads where things are on the preview.
fn is_geometry(tool: &str, args: &Json) -> bool {
    (tool == "node_arrange" && args["action"] == "geometry")
        || (tool == "review" && args["action"] == "list" && args["boxes"] == true)
}

/// Publishes what a job did, on the UI thread.
fn finish(engine: &Engine, ws: ObjectId, done: Done) {
    let cx = Cx::new(engine, ws);
    match done {
        Done::Call {
            tool,
            args,
            follows,
            answer,
            view,
        } => {
            if let Ok(answer) = &answer {
                rebase(engine, ws, &tool, &args, answer);
            }
            if let Some((view, seen)) = view {
                publish(engine, ws, view, seen);
            }
            // What the canvas reads for itself is no gesture of the person's:
            // it neither clears the refusal of the drop before it nor raises one.
            // The export panel shows its own answers and refusals. A call made
            // with `follow` must not clear or replace the refusal of the gesture
            // it follows; with none on the line its own is the only word the
            // person gets.
            let gesture = !(is_geometry(&tool, &args) || tool == "export" || follows);
            match answer {
                Ok(answer) => {
                    if gesture {
                        let _ = cx.set(Workspace::ERROR, String::new());
                    }
                    let _ = Workspace::emit_answered(&cx, tool, answer, args);
                }
                Err(error) => {
                    let free = || {
                        engine
                            .get(ws, Workspace::ERROR)
                            .unwrap_or_default()
                            .is_empty()
                    };
                    if gesture || (follows && free()) {
                        let message = error["message"].as_str().unwrap_or_default().to_owned();
                        let _ = cx.set(Workspace::ERROR, message);
                    }
                    let _ = Workspace::emit_refused(&cx, tool, error, args);
                }
            }
        }
        Done::Refresh { view, seen } => publish(engine, ws, view, seen),
        Done::Picture {
            generation,
            looks,
            picture,
            shown,
        } => {
            let Some(queue) = queue_of(engine, ws) else {
                return;
            };
            for looked in looks {
                let _ = looked.send(());
            }
            let picture = picture.and_then(|(w, h, rgba, pixels)| {
                let image = ImageHandle::from_straight(w, h, rgba).map_err(|e| e.to_string())?;
                Ok((image, pixels, (w, h)))
            });
            let failed = picture.is_err();
            let mut changed = false;
            match picture {
                Ok((image, pixels, drawn)) => {
                    {
                        let mut q = queue.borrow_mut();
                        changed = q.pixels != pixels || q.picture != generation;
                        if changed {
                            q.image = Some(image.clone());
                            q.picture = generation;
                            q.pixels = pixels;
                            q.shots += 1;
                        }
                    }
                    let mut preview = engine.get(ws, Workspace::PREVIEW).unwrap_or_default();
                    let keep = shown.and_then(|shown| {
                        let q = queue.borrow();
                        let now = PictureOf {
                            doc: q.previewed.clone(),
                            target: preview["target"].as_str().unwrap_or_default().to_owned(),
                            text: engine.get(ws, Workspace::GENERATION).unwrap_or_default() as u64,
                        };
                        kept_slot(&q, &shown, &now, drawn, changed)
                    });
                    if let Some(fields) = preview.as_object_mut()
                        && (changed || keep.is_some())
                    {
                        let mut q = queue.borrow_mut();
                        if let Some((target, text)) = keep {
                            q.kept.insert(target, (image, text));
                        }
                        fields.insert("picture".to_owned(), json!(generation));
                        fields.insert("shots".to_owned(), json!(q.shots));
                        fields.insert("kept".to_owned(), kept_of(&q));
                        drop(q);
                        let _ = cx.set(Workspace::PREVIEW, preview);
                    }
                }
                Err(e) => {
                    let _ = cx.set(Workspace::ERROR, format!("no picture of the preview: {e}"));
                }
            }
            let looks = {
                let mut q = queue.borrow_mut();
                q.looks += 1;
                q.looks
            };
            let _ = cx.set(Workspace::LOOKS, looks);
            let mut q = queue.borrow_mut();
            if let Some(settling) = &mut q.settling {
                settling.same = if changed { 0 } else { settling.same + 1 };
                settling.looks_left = settling.looks_left.saturating_sub(1);
                if failed || settling.same >= Settling::SAME || settling.looks_left == 0 {
                    q.settling = None;
                    drop(q);
                    let _ = cx.set(Workspace::SETTLING, false);
                }
            }
        }
    }
}

/// How long one wait on the preview lasts; a stop ends it earlier.
const FOLLOW_WAIT_MS: u64 = 30_000;
const LOOK_AT_MOST_EVERY_MS: u64 = 100;
/// The longest `app_watch` takes: a quiet app's log costs a call an hour.
const LOG_WAIT_MS: u64 = 3_600_000;

/// Ends a following thread's wait on the preview as soon as it is told, not
/// when the wait runs out: for an app at rest that is half a minute, in which
/// the thread would hold the session, and the preview's connection, for
/// nobody.
struct Stop {
    stopped: AtomicBool,
    /// Keeps a stop told before the wait began, so it is not missed.
    woken: tokio::sync::Notify,
}

impl Stop {
    fn new() -> Arc<Self> {
        Arc::new(Stop {
            stopped: AtomicBool::new(false),
            woken: tokio::sync::Notify::new(),
        })
    }

    fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        self.woken.notify_one();
    }

    fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }
}

/// `preview_events` waiting `args`, dropped unanswered if `stop` is told
/// first; `None` then, and when it could not be asked.
fn wait_on_preview(
    runtime: &tokio::runtime::Runtime,
    weak: &std::sync::Weak<StudioServer>,
    args: Json,
    stop: &Stop,
) -> Option<Json> {
    let server = weak.upgrade()?;
    let ctx = person();
    runtime.block_on(async {
        tokio::select! {
            reply = server.call_tool("preview_events", &ctx, args) => {
                reply.ok().map(|reply| reply.structured)
            }
            () = stop.woken.notified() => None,
        }
    })
}

/// Starts waiting on the preview, if wanted and not already waiting. Nothing
/// polls: the wait answers when the app has drawn.
fn follow(engine: &Engine, ws: ObjectId) {
    let Some(queue) = queue_of(engine, ws) else {
        return;
    };
    let context = engine.extension::<Context>();
    // It may not keep the session, and so the preview, past the window: it
    // holds the server only while it asks.
    let Some(weak) = context.server.borrow().as_ref().map(Arc::downgrade) else {
        return;
    };
    let stop = Stop::new();
    {
        let mut q = queue.borrow_mut();
        if !q.follow_wanted || q.following.is_some() {
            return;
        }
        q.following = Some(Arc::clone(&stop));
    }
    let post = Platform::of(engine).poster();
    let mine = Arc::clone(&stop);
    let spawned = std::thread::Builder::new()
        .name("studio-picture-watch".to_owned())
        .spawn(move || {
            // A wait here is dropped when told to stop, which needs a
            // reactor of its own to be driven on.
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .ok();
            let mut since = None;
            while let Some(runtime) = runtime.as_ref().filter(|_| !stop.is_stopped()) {
                let mut args = json!({"wait_ms": FOLLOW_WAIT_MS});
                if let Some(since) = since {
                    args["rests"] = json!(since);
                }
                let Some(reply) = wait_on_preview(runtime, &weak, args, &stop) else {
                    break;
                };
                let held = since;
                since = reply["rests"].as_u64();
                // A rest told of past one already held is a change, and the
                // last of them, an animation's end, has no wake after it.
                let moved = held.is_some() && since != held;
                // One that will wake is looked at when it has, and the look
                // makes it rest again with its next wake: this asks only as
                // often as the app itself moves, and no more than a person
                // can see. The wait is on the app: a new rest ends it early.
                if let Some(wake) = reply["wake_in_ms"].as_u64() {
                    std::thread::sleep(Duration::from_millis(LOOK_AT_MOST_EVERY_MS));
                    let rest = wake
                        .min(FOLLOW_WAIT_MS)
                        .saturating_sub(LOOK_AT_MOST_EVERY_MS);
                    if rest > 0 && !stop.is_stopped() {
                        let mut args = json!({"wait_ms": rest});
                        if let Some(since) = since {
                            args["rests"] = json!(since);
                        }
                        let Some(reply) = wait_on_preview(runtime, &weak, args, &stop) else {
                            break;
                        };
                        since = reply["rests"].as_u64();
                    }
                } else if !moved {
                    // An app that will not wake by itself shows what it shows.
                    continue;
                }
                if !stop.is_stopped() {
                    // The next look's wait starts when this picture has
                    // landed: a picture slower than the app moves would
                    // otherwise have the next asked before it is done, and
                    // the lane would never be free between them. Without
                    // a Workspace nothing holds the sender, and this ends.
                    let (landed, wait) = mpsc::channel();
                    post.send(move |engine| look(engine, ws, landed));
                    let _ = wait.recv_timeout(Duration::from_millis(FOLLOW_WAIT_MS));
                }
            }
            // No preview to wait on: the next one's refresh starts this again.
            post.send(move |engine| {
                if let Some(queue) = queue_of(engine, ws) {
                    let mut q = queue.borrow_mut();
                    if q.following.as_ref().is_some_and(|s| Arc::ptr_eq(s, &stop)) {
                        q.following = None;
                    }
                }
            });
        });
    if spawned.is_err() {
        // No thread to wait on: the next refresh tries again.
        let mut q = queue.borrow_mut();
        if q.following.as_ref().is_some_and(|s| Arc::ptr_eq(s, &mine)) {
            q.following = None;
        }
    }
}

/// How many times in a row the log's watcher tries again after a failure
/// that may pass, before it leaves it to the next refresh.
const LOG_TRIES: u32 = 6;

/// How long the log's watcher waits after its `failed`th failure in a row,
/// each twice the last; `None` once it has tried [`LOG_TRIES`] times.
fn retry_in(failed: u32) -> Option<Duration> {
    (failed <= LOG_TRIES).then(|| Duration::from_millis(LOOK_AT_MOST_EVERY_MS << failed))
}

/// A failure the next try may not meet: a call that did not get through,
/// or one the preview turned away for now.
fn passing(e: &studio_core::preview::PreviewError) -> bool {
    use studio_core::preview::PreviewError;
    matches!(e, PreviewError::Transport(_) | PreviewError::Refused { .. })
}

/// Starts waiting on what the previewed app logs, if not already waiting: a
/// warning of a timer's or a click's is told by no write. Nothing polls,
/// the wait answers when the app has logged.
fn watch_log(engine: &Engine, ws: ObjectId) {
    let Some(queue) = queue_of(engine, ws) else {
        return;
    };
    let context = engine.extension::<Context>();
    let Some(weak) = context.server.borrow().as_ref().map(Arc::downgrade) else {
        return;
    };
    let stop = Stop::new();
    {
        let mut q = queue.borrow_mut();
        q.log_wanted = q.logging.is_some();
        if q.log_wanted {
            return;
        }
        q.logging = Some(Arc::clone(&stop));
    }
    let post = Platform::of(engine).poster();
    let mine = Arc::clone(&stop);
    // Not `studio-picture-`: those are the threads that follow a picture.
    let spawned = std::thread::Builder::new()
        .name("studio-log-watch".to_owned())
        .spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .ok();
            let mut since = None;
            let mut failed = 0;
            while let Some(runtime) = runtime.as_ref().filter(|_| !stop.is_stopped()) {
                // The server is held to begin a wait, never through one.
                let Some(Ok(waiting)) = weak
                    .upgrade()
                    .map(|server| server.logged(since, LOG_WAIT_MS))
                else {
                    break;
                };
                let answer = runtime.block_on(async {
                    tokio::select! {
                        answer = waiting => Some(answer),
                        () = stop.woken.notified() => None,
                    }
                });
                let read = match answer {
                    None => break,
                    Some(Ok(count)) if since == Some(count) => true,
                    Some(Ok(count)) => {
                        let Some(server) = weak.upgrade() else {
                            break;
                        };
                        // Counted only once read: a read that failed leaves
                        // the lines to read on the next try.
                        let read = server.pull_problems();
                        if read {
                            since = Some(count);
                        }
                        read
                    }
                    Some(Err(e)) if passing(&e) => false,
                    // Ended, closed, or a preview that cannot be watched.
                    Some(Err(_)) => break,
                };
                failed = if read { 0 } else { failed + 1 };
                // However often it logs, no more than a person can see.
                let pause = if read {
                    Some(Duration::from_millis(LOOK_AT_MOST_EVERY_MS))
                } else {
                    retry_in(failed)
                };
                let Some(pause) = pause else {
                    break;
                };
                let stopped = runtime.block_on(async {
                    tokio::select! {
                        () = tokio::time::sleep(pause) => false,
                        () = stop.woken.notified() => true,
                    }
                });
                if stopped {
                    break;
                }
            }
            // No preview to wait on. One that came meanwhile asked while
            // this waited; otherwise the next one's refresh starts it again.
            post.send(move |engine| {
                let again = queue_of(engine, ws).is_some_and(|queue| {
                    let mut q = queue.borrow_mut();
                    let mine = q.logging.as_ref().is_some_and(|s| Arc::ptr_eq(s, &stop));
                    if mine {
                        q.logging = None;
                    }
                    mine && std::mem::take(&mut q.log_wanted)
                });
                if again {
                    watch_log(engine, ws);
                }
            });
        });
    if spawned.is_err() {
        // No thread to wait on: the next refresh tries again.
        let mut q = queue.borrow_mut();
        if q.logging.as_ref().is_some_and(|s| Arc::ptr_eq(s, &mine)) {
            q.logging = None;
        }
    }
}

/// Asks for the picture again, unless an ask is already waiting.
fn look(engine: &Engine, ws: ObjectId, landed: mpsc::Sender<()>) {
    if !engine.is_alive(ws) {
        return;
    }
    let Some(queue) = queue_of(engine, ws) else {
        return;
    };
    let generation = {
        let mut q = queue.borrow_mut();
        let waiting = q.jobs.iter_mut().find_map(|j| match j {
            Job::Picture { looks, .. } => Some(looks),
            _ => None,
        });
        match waiting {
            Some(looks) => {
                looks.push(landed);
                return;
            }
            None => q.fetched,
        }
    };
    enqueue(
        engine,
        ws,
        Job::Picture {
            generation,
            looks: vec![landed],
        },
    );
}

fn hash_of(bytes: &[u8]) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    hasher.write(bytes);
    hasher.finish()
}

/// A person types on in the code view while their last edit is on its way:
/// the next edit is based on the generation the last one started from,
/// and the person's text already has the last one in it. When that edit
/// was answered, it was applied to exactly that generation (a stale one is
/// refused), so the edits waiting on it are based on its answer instead.
/// An edit based on anything else (an agent wrote in between) is left to
/// be refused, as it must be.
fn rebase(engine: &Engine, ws: ObjectId, tool: &str, args: &Json, answer: &Json) {
    if tool != "document_edit" {
        return;
    }
    let (Some(from), Some(to)) = (args["generation"].as_u64(), answer["generation"].as_u64())
    else {
        return;
    };
    let Some(queue) = queue_of(engine, ws) else {
        return;
    };
    for job in &mut queue.borrow_mut().jobs {
        if let Job::Call {
            tool, args: next, ..
        } = job
            && tool == "document_edit"
            && next["doc"] == args["doc"]
            && next["generation"].as_u64() == Some(from)
        {
            next["generation"] = json!(to);
        }
    }
}

/// Whether a picture `drawn` big is of a window `size` big: the picture
/// is scaled down to fit, by whole pixels.
fn same_shape(drawn: (u32, u32), size: (u32, u32)) -> bool {
    let (w, h) = (f64::from(drawn.0), f64::from(drawn.1));
    let (sw, sh) = (f64::from(size.0), f64::from(size.1));
    w > 0.0 && sw > 0.0 && ((w / h) - (sw / sh)).abs() <= 2.0 / h.min(w)
}

/// The target a picture is kept for, and the document's generation it is
/// labelled with, if it is kept: `shown` is what it was taken of, `now` the
/// document, target and generation the window shows. Labelled when it lands,
/// a picture taken before the preview moved to another document or target
/// would be kept for where it is now; the move asks for a picture of its
/// own, kept instead. Another document's first picture can be the same as
/// the last one's, pixel for pixel: unchanged, it is still kept for its
/// target, whose pictures went when that document was shown. A preview
/// fitted to its content changes shape on its target.
fn kept_slot(
    q: &Queue,
    shown: &PictureOf,
    now: &PictureOf,
    drawn: (u32, u32),
    changed: bool,
) -> Option<(String, u64)> {
    let target = &shown.target;
    (!target.is_empty()
        && shown.doc == now.doc
        && *target == now.target
        && same_shape(drawn, q.size)
        && (changed || q.kept.get(target).is_none_or(|(_, t)| *t != shown.text)))
    .then(|| (target.clone(), shown.text))
}

/// `preview.kept`: each target with a kept picture, and the document's
/// generation it was drawn at.
fn kept_of(q: &Queue) -> Json {
    q.kept
        .iter()
        .map(|(target, (_, text))| (target.clone(), json!(text)))
        .collect::<serde_json::Map<_, _>>()
        .into()
}

fn publish(engine: &Engine, ws: ObjectId, view: View, seen: u64) {
    let Some(queue) = queue_of(engine, ws) else {
        return;
    };
    let cx = Cx::new(engine, ws);
    // The shell may have moved to another document while this was read.
    if engine.get(ws, Workspace::DOC).unwrap_or_default() != view.doc {
        return;
    }
    let (picture, fetched, shots) = {
        let mut q = queue.borrow_mut();
        q.published = q.published.max(seen);
        (q.picture, q.fetched, q.shots)
    };
    let mut preview = match &view.preview {
        Some(p) if p.doc == view.doc => json!({
            "target": p.target,
            "width": p.width,
            "height": p.height,
            "generation": p.generation,
            "state": p.state,
            "variant": p.variant,
            "fit": p.fit,
            "picture": picture,
            "shots": shots,
            "targets": target_rows(&view),
        }),
        _ => Json::Null,
    };
    // Only a preview of the document shown is what the frame's picture is
    // of. One an agent moved to another document is not taken as seen: had
    // its size and document been, the person opening that document later
    // would find nothing changed, and the other document's picture of the
    // same generation would be drawn as its own (ljos-studio#73).
    let shown = view.preview.as_ref().filter(|p| p.doc == view.doc);
    let size = shown.map_or((0, 0), |p| (p.width, p.height));
    let resized = queue_of(engine, ws)
        .is_some_and(|q| std::mem::replace(&mut q.borrow_mut().size, size) != size);
    let other_doc = queue_of(engine, ws).is_some_and(|q| {
        let doc = shown.map_or("", |p| p.doc.as_str());
        let mut q = q.borrow_mut();
        let other = q.previewed != doc;
        if other {
            doc.clone_into(&mut q.previewed);
            q.kept.clear();
        }
        other
    });
    if let Some(fields) = preview.as_object_mut() {
        fields.insert("kept".to_owned(), kept_of(&queue.borrow()));
    }
    let wanted = shown
        .map(|p| p.generation)
        .filter(|&g| resized || other_doc || (g != picture && g != fetched));
    // Before the documents: setting them runs the documents panel's first
    // look, which opens a lone document's preview only when `previews` is
    // already true. Set after, the first publish left the canvas empty.
    let _ = cx.set(Workspace::PREVIEWS, view.previews);
    let _ = cx.set(Workspace::BLANK, view.blank);
    let _ = cx.set(Workspace::PROBLEMS_DROPPED, view.problems_dropped);
    give(
        &cx,
        Workspace::DOCUMENTS,
        "DOCUMENTS",
        to_json(&view.documents),
        &queue,
    );
    give(
        &cx,
        Workspace::ASSETS,
        "ASSETS",
        to_json(&view.assets),
        &queue,
    );
    give(&cx, Workspace::FILES, "FILES", to_json(&view.files), &queue);
    let _ = cx.set(Workspace::FOLDER, view.folder);
    give(
        &cx,
        Workspace::RECENT,
        "RECENT",
        to_json(&view.recent),
        &queue,
    );
    let _ = cx.set(Workspace::GENERATION, view.generation as f64);
    let _ = cx.set(Workspace::TEXT, view.text);
    give(
        &cx,
        Workspace::LAYERS,
        "LAYERS",
        to_json(&view.layers),
        &queue,
    );
    let _ = cx.set(Workspace::SELECTED, view.selected);
    give(
        &cx,
        Workspace::CHOSEN,
        "CHOSEN",
        to_json(&view.chosen),
        &queue,
    );
    give(
        &cx,
        Workspace::SELECTION,
        "SELECTION",
        to_json(&view.selection),
        &queue,
    );
    give(
        &cx,
        Workspace::INSPECTOR,
        "INSPECTOR",
        to_json(&view.inspector),
        &queue,
    );
    give(
        &cx,
        Workspace::STATES,
        "STATES",
        to_json(&view.states),
        &queue,
    );
    give(&cx, Workspace::ROLES, "ROLES", to_json(&view.roles), &queue);
    give(
        &cx,
        Workspace::SIGNALS,
        "SIGNALS",
        to_json(&view.signals),
        &queue,
    );
    give(
        &cx,
        Workspace::OFFERS,
        "OFFERS",
        to_json(&view.offers),
        &queue,
    );
    give(&cx, Workspace::FLOW, "FLOW", to_json(&view.flow), &queue);
    give(
        &cx,
        Workspace::PALETTE,
        "PALETTE",
        to_json(&view.palette),
        &queue,
    );
    give(
        &cx,
        Workspace::TOOLKIT,
        "TOOLKIT",
        to_json(&view.toolkit),
        &queue,
    );
    give(
        &cx,
        Workspace::ROOT_STATES,
        "ROOT_STATES",
        to_json(&view.root_states),
        &queue,
    );
    give(&cx, Workspace::DONE, "DONE", to_json(&view.done), &queue);
    give(
        &cx,
        Workspace::UNDONE,
        "UNDONE",
        to_json(&view.undone),
        &queue,
    );
    give(
        &cx,
        Workspace::LEASES,
        "LEASES",
        to_json(&view.leases),
        &queue,
    );
    give(
        &cx,
        Workspace::PROBLEMS,
        "PROBLEMS",
        to_json(&view.problems),
        &queue,
    );
    if let Some(ms) = view.leases.iter().map(|l| l.ends_in_ms).min() {
        wake_after(engine, Duration::from_millis(ms));
    }
    give(
        &cx,
        Workspace::COMMENTS,
        "COMMENTS",
        to_json(&view.comments),
        &queue,
    );
    let _ = cx.set(Workspace::PREVIEW, preview);
    let _ = cx.set(Workspace::PROBLEM, view.problem);
    let _ = cx.set(Workspace::THEME, view.theme);
    give(
        &cx,
        Workspace::TOKENS,
        "TOKENS",
        to_json(&view.tokens),
        &queue,
    );
    // A click changes what the app shows and no generation says so. A new
    // preview counts from nothing again, which is no click.
    let clicks = view
        .preview
        .as_ref()
        .filter(|p| p.doc == view.doc)
        .map_or(0, |p| p.clicks);
    let clicked = {
        let mut q = queue.borrow_mut();
        let clicked = clicks > q.clicks;
        q.clicks = clicks;
        if clicked {
            q.settling = Some(Settling {
                looks_left: Settling::LOOKS,
                same: 0,
            });
        }
        clicked
    };
    if clicked {
        let _ = cx.set(Workspace::SETTLING, true);
    }
    follow(engine, ws);
    if view.preview.is_some() {
        watch_log(engine, ws);
    }
    // A picture is fetched once for each generation the preview applies.
    if let Some(generation) = wanted {
        let queued = queue
            .borrow()
            .jobs
            .iter()
            .any(|j| matches!(j, Job::Picture { generation: g, .. } if *g == generation));
        if !queued {
            queue.borrow_mut().fetched = generation;
            enqueue(
                engine,
                ws,
                Job::Picture {
                    generation,
                    looks: Vec::new(),
                },
            );
        }
    }
}

/// A lease ends without a write or a call to tell of it: every workspace
/// reads the session again once `after` went by. One wake waits at a
/// time, the earliest; a later one is asked for again by the refresh it
/// brings.
fn wake_after(engine: &Engine, after: Duration) {
    let context = engine.extension::<Context>();
    let at = Instant::now() + after;
    if context.wake_at.get().is_some_and(|w| w <= at) {
        return;
    }
    context.wake_at.set(Some(at));
    let post = Platform::of(engine).poster();
    let spawned = std::thread::Builder::new()
        .name("studio-lease-wake".to_owned())
        .spawn(move || {
            std::thread::sleep(after);
            post.send(move |engine| {
                let context = engine.extension::<Context>();
                if context.wake_at.get() != Some(at) {
                    return;
                }
                context.wake_at.set(None);
                let live: Vec<ObjectId> = {
                    let mut all = context.workspaces.borrow_mut();
                    all.retain(|&ws| engine.is_alive(ws));
                    all.clone()
                };
                for ws in live {
                    enqueue(engine, ws, Job::Refresh);
                }
            });
        });
    if spawned.is_err() {
        // No thread to wait on: the label stays until the next write or
        // gesture reads the session again.
        context.wake_at.set(None);
    }
}

/// After a write the session told of: every workspace that has not shown
/// it yet reads the session again.
fn refresh_all(engine: &Engine) {
    let context = engine.extension::<Context>();
    let writes = context.writes.load(Ordering::SeqCst);
    let live: Vec<ObjectId> = {
        let mut all = context.workspaces.borrow_mut();
        all.retain(|&ws| engine.is_alive(ws));
        all.clone()
    };
    for ws in live {
        // A job running or waiting may be what wrote, and reads after it: it
        // says when it is done whether that was enough.
        let (busy, empty) = queue_of(engine, ws).map_or((true, false), |q| {
            let q = q.borrow();
            (q.busy, q.jobs.is_empty())
        });
        if !busy && empty {
            refresh_if_behind_of(engine, ws, writes);
        } else if !busy {
            // Jobs that could not start: this is the next write to ask again.
            pump(engine, ws);
        }
    }
}

fn refresh_if_behind(engine: &Engine, ws: ObjectId) {
    let writes = engine.extension::<Context>().writes.load(Ordering::SeqCst);
    refresh_if_behind_of(engine, ws, writes);
}

fn refresh_if_behind_of(engine: &Engine, ws: ObjectId, writes: u64) {
    let behind = queue_of(engine, ws).is_some_and(|q| q.borrow().published < writes);
    if behind {
        enqueue(engine, ws, Job::Refresh);
    }
}

fn lock(
    studio: &std::sync::Mutex<studio_mcp::Studio>,
) -> std::sync::MutexGuard<'_, studio_mcp::Studio> {
    studio
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Sets a list a panel shows, if it is not what the panel has: a panel over a
/// list made anew makes its rows anew, and most publishes change one list.
fn give(cx: &Cx, prop: Prop<Json>, name: &'static str, value: Json, queue: &Rc<RefCell<Queue>>) {
    let mut q = queue.borrow_mut();
    if q.given.get(name) != Some(&value) {
        q.given.insert(name, value.clone());
        drop(q);
        let _ = cx.set(prop, value);
    }
}

/// A view's part as the JSON a script reads.
fn to_json(v: &impl serde::Serialize) -> Json {
    serde_json::to_value(v).unwrap_or_default()
}

/// Why the last reload of the window's shell failed; empty once one was
/// applied or the error went away.
///
/// A reload that does not compile leaves the running shell as it was, so
/// only the host that watches the files knows: it calls [`reloaded`].
#[derive(Default, LjosObject)]
#[ljos(module = "Studio", name = "ShellStatus")]
pub struct ShellStatus {
    /// `file:line:column: message`, as Ljós reports it.
    #[ljos(readonly, notify)]
    pub reload_error: String,
}

#[ljos_impl]
impl ShellStatus {
    #[ljos(on_complete)]
    fn completed(cx: &Cx) -> Result<(), EngineError> {
        let context = cx.engine.extension::<Context>();
        context.statuses.borrow_mut().push(cx.this);
        let error = context.reload_error.borrow().clone();
        let _ = cx.set(ShellStatus::RELOAD_ERROR, error);
        Ok(())
    }
}

/// Tells every `Studio.ShellStatus` of `engine` how the last reload of
/// the shell went: `Some` with Ljós's message when it failed, `None` when
/// it was applied or its error went away. Call it on the Engine's thread.
pub fn reloaded(engine: &Engine, error: Option<String>) {
    let context = engine.extension::<Context>();
    let error = error.unwrap_or_default();
    *context.reload_error.borrow_mut() = error.clone();
    let live: Vec<ObjectId> = {
        let mut all = context.statuses.borrow_mut();
        all.retain(|&s| engine.is_alive(s));
        all.clone()
    };
    for status in live {
        // Read-only to QML: only the host says how a reload went.
        let _ = Cx::new(engine, status).set(ShellStatus::RELOAD_ERROR, error.clone());
    }
}

/// Tells every `Studio.ShellStatus` of `engine` the error Ljós holds as
/// standing once a reload or a theme was taken, or that none stands.
/// Ljós knows which: a theme that loads takes away its own error and not
/// a shell's, and a shell that is mended leaves a theme that is still
/// wrong told. Call it on the Engine's thread after each report.
pub fn reload_settled(engine: &Engine) {
    reloaded(engine, engine.last_reload_error().map(|f| f.to_string()));
}

/// The latest picture of the preview a workspace shows, scaled to the
/// item.
#[derive(Default, LjosObject)]
#[ljos(module = "Studio", name = "PreviewPicture", extends = Item)]
pub struct PreviewPicture {
    #[ljos(base)]
    pub item: Item,
    /// The `Workspace` whose preview it draws.
    #[ljos(notify, object = "Workspace")]
    pub workspace: Option<ObjectId>,
    /// Empty for the preview as it runs; a target's name for the last
    /// picture drawn on that target (`preview.kept`).
    #[ljos(notify)]
    pub target: String,
}

#[derive(Debug)]
struct Picture(Option<ImageHandle>);

impl ItemPaint for Picture {
    fn paint(&self, size: kurbo::Size, _: &mut TextEngine, out: &mut DisplayListBuilder) {
        if let Some(image) = &self.0 {
            out.image(
                image.clone(),
                kurbo::Rect::from_origin_size((0.0, 0.0), size),
            );
        }
    }
}

fn read_picture(engine: &Engine, obj: ObjectId) -> Rc<dyn ItemPaint> {
    // Both reads are tracked: the item paints again when its workspace or
    // that workspace's preview changes, and not otherwise.
    let ws = item::prop(engine, obj, PreviewPicture::WORKSPACE);
    let target = item::prop(engine, obj, PreviewPicture::TARGET);
    let image = ws.and_then(|ws| {
        let preview = item::prop(engine, ws, Workspace::PREVIEW);
        if !target.is_empty() {
            preview["kept"].get(&target)?;
            return queue_of(engine, ws)?
                .borrow()
                .kept
                .get(&target)
                .map(|(image, _)| image.clone());
        }
        let picture = preview["picture"].as_u64().unwrap_or(0);
        let (image, drawn) = queue_of(engine, ws)
            .map(|q| {
                let q = q.borrow();
                (q.image.clone(), q.picture)
            })
            .unwrap_or_default();
        // The image is the one the published picture names.
        (picture == drawn && picture != 0)
            .then_some(image)
            .flatten()
    });
    Rc::new(Picture(image))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A follower waits on these for its picture. One still in line when the
    /// Workspace goes never runs, and would otherwise hold the follower for
    /// the whole of its wait. A running one holds the lane until it lands, so
    /// no scenario can tell this from the thread having been told to stop.
    /// A watch that failed once is not left to the next refresh: a quiet
    /// window would not see a warning logged meanwhile.
    #[test]
    fn a_log_watch_that_fails_for_now_tries_again_and_then_gives_up() {
        use studio_core::preview::PreviewError;
        assert!(passing(&PreviewError::Transport("reset".to_owned())));
        assert!(passing(&PreviewError::Refused {
            code: "busy".to_owned(),
            message: "later".to_owned(),
        }));
        assert!(!passing(&PreviewError::Ended("exited".to_owned())));
        assert!(!passing(&PreviewError::NotOpen));
        let pauses: Vec<_> = (1..=LOG_TRIES).map(|n| retry_in(n).unwrap()).collect();
        assert!(pauses.windows(2).all(|w| w[1] == w[0] * 2));
        assert!(pauses[0] > Duration::from_millis(LOOK_AT_MOST_EVERY_MS));
        assert_eq!(retry_in(LOG_TRIES + 1), None);
    }

    #[test]
    fn a_queue_going_lets_go_of_the_looks_in_line() {
        let (landed, wait) = mpsc::channel();
        let mut queue = Queue::default();
        queue.jobs.push_back(Job::Picture {
            generation: 0,
            looks: vec![landed],
        });
        drop(queue);
        assert_eq!(wait.try_recv(), Err(mpsc::TryRecvError::Disconnected));
    }

    fn shown(doc: &str, target: &str, text: u64) -> PictureOf {
        PictureOf {
            doc: doc.to_owned(),
            target: target.to_owned(),
            text,
        }
    }

    /// A picture is kept for the target it was taken on, labelled with the
    /// text it showed. One that lands after the window moved to another
    /// document or target, of the same shape, is not kept for where the
    /// window is then (review comment 7079316842): the move asks for a
    /// picture of its own.
    #[test]
    #[allow(clippy::field_reassign_with_default)]
    fn a_picture_is_kept_only_for_what_it_was_taken_of() {
        // Not built with `..Default::default()`: a queue's drop stops its
        // follower, so its fields cannot be moved out of one.
        let mut q = Queue::default();
        q.previewed = "Copy.qml".to_owned();
        q.size = (1280, 800);
        let now = shown("Copy.qml", "Desktop", 7);
        let drawn = (1280, 800);
        assert_eq!(
            kept_slot(&q, &shown("Main.qml", "Desktop", 7), &now, drawn, true),
            None,
            "another document's picture was kept"
        );
        assert_eq!(
            kept_slot(&q, &shown("Copy.qml", "Tablet", 7), &now, drawn, true),
            None,
            "another target's picture was kept"
        );
        assert_eq!(
            kept_slot(&q, &shown("Copy.qml", "Desktop", 6), &now, drawn, true),
            Some(("Desktop".to_owned(), 6)),
            "not labelled with the text it showed"
        );
    }

    fn turn(dy: f64) -> Job {
        Job::Call {
            tool: "preview_state".to_owned(),
            args: json!({"scroll": {"x": 600, "y": 400, "dx": 0, "dy": dy}}),
            follows: false,
        }
    }

    /// A job the pool could not take waits first in an idle line for the next
    /// gesture to start it. A turn of the wheel that joins it, or a refresh
    /// already waiting, is such a gesture too, or the line stalls.
    #[test]
    fn what_joins_a_job_waiting_in_an_idle_line_starts_it() {
        let queue = RefCell::new(Queue::default());
        queue.borrow_mut().jobs.push_back(turn(-1.0));
        let mut started = false;
        admit(&queue, turn(-2.0), || started = true);
        assert!(
            started,
            "a joining turn of the wheel did not start the line"
        );
        assert_eq!(queue.borrow().jobs.len(), 1);

        queue.borrow_mut().jobs.push_back(Job::Refresh);
        let mut started = false;
        admit(&queue, Job::Refresh, || started = true);
        assert!(started, "a second refresh did not start the line");
        assert_eq!(queue.borrow().jobs.len(), 2);
    }
}
