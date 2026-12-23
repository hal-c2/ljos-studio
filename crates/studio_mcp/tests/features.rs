//! Studio's scenarios (`features/`): an agent drives `studio --mcp`'s tools
//! on a project in a temporary directory, and the scenarios assert what the
//! tools answer and what the files say, byte for byte (DESIGN.md: scenarios
//! assert file text).
//!
//! The vocabulary is Ljós's own for its MCP servers (`the agent calls the
//! tool …`, `the answer's "/pointer" is …`), so a scenario reads the same in
//! both repositories.
//!
//! Every answer is also held to the `outputSchema` the tool advertises: a
//! client SDK that validates rejects an answer that breaks it.

mod site;

use std::{collections::HashMap, sync::Arc};

use cucumber::{
    World,
    gherkin::{Step, StepType},
    given, then, when,
};
use ljos_mcp_core::{
    CallCtx, Cap, CapSet, McpSurface, SurfaceError, ToolImage, glue::http::HttpServer,
};
use serde_json::{Value, json};
use studio_core::preview::{
    Click, Declared, Extent, Input, LogLine, Picture, Placed, PreviewError, PreviewHost,
    PreviewSpec, Reload, RestWatch, Size,
};
use studio_mcp::{
    Studio, StudioServer, endpoint,
    timer::{ThreadTimer, Timer},
};
use studio_preview::NativeHost;

#[path = "support/schema.rs"]
mod schema;

#[derive(World)]
#[world(init = Self::new)]
struct StudioWorld {
    dir: tempfile::TempDir,
    /// Directories links lead out of the project to.
    outside: Vec<tempfile::TempDir>,
    /// Where previews keep their token files and logs: apart from the
    /// project, which the preview watches.
    state: tempfile::TempDir,
    server: Option<StudioServer>,
    /// The program previews run, when a scenario names one; else `LJOS`.
    program: Option<std::path::PathBuf>,
    caps: CapSet,
    answer: Option<Result<Value, SurfaceError>>,
    /// The pictures of the last answer.
    images: Vec<ToolImage>,
    /// Values kept from answers, written `$name` in later arguments.
    kept: HashMap<String, Value>,
    /// The endpoint a running Studio serves agents on.
    endpoint: Option<HttpServer>,
    /// What it answered last: status and body.
    reply: Option<(u16, String)>,
    /// How many reloads Studio had reported when the preview was last read.
    reloads_read: usize,
    /// How long the last tool call took to answer.
    took: std::time::Duration,
    /// Why Studio could not serve agents, when it could not.
    not_served: Option<String>,
    /// The time leases are kept by, which `seconds pass` moves on.
    clock: Arc<Clock>,
    /// Who hears when the next input has gone into the preview.
    input_heard: InputHeard,
    /// Of two calls at once: whether the second answered before the first,
    /// and what the preview said of its motion when it had.
    overlap: Option<(bool, Result<bool, String>)>,
    /// The hold of a build the scenario says is running.
    building: Option<studio_mcp::export::BeingBuilt>,
    deck_written: Option<studio_mcp::export::DeckBeingWritten>,
    /// Another Studio's hold on the place it exports to.
    theirs: Option<studio_mcp::export::OutReserved>,
    /// Another Studio in a process of its own, with a build under way.
    builds: Option<OtherStudio>,
    /// Folders beside the workspace, by name: another place a person keeps
    /// a project.
    beside: HashMap<String, tempfile::TempDir>,
}

/// Told, once an input is in, a way to see whether what it moved still moves.
type InputHeard =
    Arc<std::sync::Mutex<Option<std::sync::mpsc::Sender<Option<Box<dyn RestWatch>>>>>>;

/// Ljós's preview, which tells a scenario that asked when an input has gone
/// in: so the scenario can call another tool while the call that put it in
/// still runs.
struct Watched(NativeHost, InputHeard);

impl PreviewHost for Watched {
    fn calls_per_second(&self) -> u32 {
        self.0.calls_per_second()
    }

    fn restarts_on_switch(&self) -> bool {
        self.0.restarts_on_switch()
    }

    fn open(&mut self, spec: &PreviewSpec) -> Result<(), PreviewError> {
        self.0.open(spec)
    }

    fn reload(&mut self) -> Result<Reload, PreviewError> {
        self.0.reload()
    }

    fn alias(&mut self, module: &str, dir: Option<&str>) -> Result<Reload, PreviewError> {
        self.0.alias(module, dir)
    }

    fn resize(&mut self, size: Size) -> Result<(), PreviewError> {
        self.0.resize(size)
    }

    fn screenshot(&mut self, max_side: u32) -> Result<Picture, PreviewError> {
        self.0.screenshot(max_side)
    }

    fn outline(&mut self) -> Result<String, PreviewError> {
        self.0.outline()
    }

    fn read(
        &mut self,
        id: &str,
        names: &[String],
    ) -> Result<serde_json::Map<String, Value>, PreviewError> {
        self.0.read(id, names)
    }

    fn write(&mut self, id: &str, name: &str, value: Value) -> Result<(), PreviewError> {
        self.0.write(id, name, value)
    }

    fn logs(&mut self, since: u64) -> Result<(Vec<LogLine>, u64), PreviewError> {
        self.0.logs(since)
    }

    fn alive(&mut self) -> Result<(), PreviewError> {
        self.0.alive()
    }

    fn pick(&mut self, x: f64, y: f64) -> Result<Option<Declared>, PreviewError> {
        self.0.pick(x, y)
    }

    fn scene(
        &mut self,
        at: &Declared,
    ) -> Result<Option<studio_core::scene3d::Scene>, PreviewError> {
        self.0.scene(at)
    }

    fn placed(&mut self, ids: &[String], types: &[String]) -> Result<Vec<Placed>, PreviewError> {
        self.0.placed(ids, types)
    }

    fn click(&mut self, at: &Click) -> Result<(), PreviewError> {
        self.0.click(at)
    }

    fn input(&mut self, input: &Input) -> Result<(), PreviewError> {
        self.0.input(input)?;
        let heard = self
            .1
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(heard) = heard {
            let _ = heard.send(self.0.rest_watch());
        }
        Ok(())
    }

    fn type_text(&mut self, text: &str, id: Option<&str>) -> Result<(), PreviewError> {
        self.0.type_text(text, id)
    }

    fn extent(&mut self) -> Result<Extent, PreviewError> {
        self.0.extent()
    }

    fn audit(&mut self, matrix: &str) -> Result<Value, PreviewError> {
        self.0.audit(matrix)
    }

    fn switches_appearance(&self) -> bool {
        self.0.switches_appearance()
    }

    fn appearance(&mut self, dark: bool) -> Result<(), PreviewError> {
        self.0.appearance(dark)
    }

    fn close(&mut self) {
        self.0.close();
    }

    fn rest_watch(&self) -> Option<Box<dyn RestWatch>> {
        self.0.rest_watch()
    }
}

/// The real time, and as much more as the scenario says passed: a lease
/// that must lapse after five seconds, or live five minutes, is not waited
/// for. Wake-ups (the reload budget's) still come at real times.
#[derive(Debug, Default)]
struct Clock {
    real: ThreadTimer,
    passed: std::sync::Mutex<std::time::Duration>,
}

impl Clock {
    fn pass(&self, by: std::time::Duration) {
        *self
            .passed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) += by;
    }
}

impl Timer for Clock {
    fn now(&self) -> std::time::Duration {
        self.real.now()
            + *self
                .passed
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn wall(&self) -> std::time::Duration {
        self.real.wall()
    }

    fn after(&self, delay: std::time::Duration, then: Box<dyn FnOnce() + Send>) {
        self.real.after(delay, then);
    }

    fn wait(&self, delay: std::time::Duration) -> bool {
        self.real.wait(delay)
    }
}

impl std::fmt::Debug for StudioWorld {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StudioWorld")
            .field("dir", &self.dir.path())
            .field("answer", &self.answer)
            .finish_non_exhaustive()
    }
}

type StepResult = Result<(), String>;

impl StudioWorld {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().expect("a temporary directory"),
            outside: Vec::new(),
            state: tempfile::tempdir().expect("a temporary directory"),
            server: None,
            program: None,
            caps: CapSet::of([Cap::Inspect, Cap::Mutate]),
            answer: None,
            images: Vec::new(),
            kept: HashMap::new(),
            endpoint: None,
            reply: None,
            reloads_read: 0,
            took: std::time::Duration::ZERO,
            not_served: None,
            clock: Arc::default(),
            input_heard: Arc::default(),
            overlap: None,
            building: None,
            deck_written: None,
            theirs: None,
            builds: None,
            beside: HashMap::new(),
        }
    }

    /// Where the endpoint keeps its token: a directory for the server to
    /// make, as Studio's state directory is the user's alone and a temporary
    /// directory is as open as the umask leaves it.
    fn endpoint_state(&self) -> std::path::PathBuf {
        self.state.path().join("endpoint")
    }

    fn server(&mut self) -> Result<&StudioServer, String> {
        if self.server.is_none() {
            // Previews run the `ljos` that `LJOS` names (`mise run features`
            // builds it from the Ljós checkout beside this one).
            // A directory for the host to make, as the program names one: a
            // temporary directory itself is as open as the umask leaves it.
            let state = self.state.path().join("preview");
            let clock: Arc<dyn Timer> = self.clock.clone();
            let program = self.program.clone();
            let deck_ljos = self.program.clone();
            let heard = self.input_heard.clone();
            let mut studio = Studio::open_with_timer(self.dir.path(), clock)
                .map_err(|e| e.to_string())?
                .with_previews(Arc::new(move |dir| {
                    Box::new(Watched(
                        NativeHost::new(
                            dir,
                            program.clone().unwrap_or_else(NativeHost::default_program),
                            &state,
                        ),
                        heard.clone(),
                    ))
                }));
            if let Some(ljos) = deck_ljos {
                studio = studio.with_ljos(ljos);
            }
            self.server = Some(StudioServer::new(studio));
        }
        Ok(self.server.as_ref().expect("just made"))
    }

    fn call(&mut self, tool: &str, args: Value) -> StepResult {
        self.call_as(None, tool, args)
    }

    /// A call by the client that named itself `client`; `None` is the
    /// scenario's own agent, which gave no name.
    fn call_as(&mut self, client: Option<String>, tool: &str, args: Value) -> StepResult {
        let caps = self.caps;
        let server = self.server()?;
        let started = std::time::Instant::now();
        let out = server.call(
            tool,
            &CallCtx {
                client,
                ..CallCtx::new(caps)
            },
            args,
        );
        let took = started.elapsed();
        let (out, images) = match out {
            Ok(reply) => (Ok(reply.structured), reply.images),
            Err(e) => (Err(e), Vec::new()),
        };
        // A refusal is an error result, which the output schema does not cover.
        // The whole shape: the one the list advertises is only its fields.
        if let (Ok(answer), Some(output)) = (&out, studio_mcp::schema::answer_schema(tool)) {
            let broken = schema::validate(&output, answer);
            if !broken.is_empty() {
                let broken: Vec<String> = broken.iter().map(ToString::to_string).collect();
                return Err(format!(
                    "`{tool}` answered against its outputSchema: {}\nanswer: {answer}",
                    broken.join("; ")
                ));
            }
        }
        self.answer = Some(out);
        self.images = images;
        self.took = took;
        Ok(())
    }

    /// What the open preview shows, as text; leaves the last answer be.
    fn preview_outline(&mut self) -> Result<String, String> {
        let caps = self.caps;
        let reply = self
            .server()?
            .call(
                "preview_screenshot",
                &CallCtx::new(caps),
                json!({ "format": "outline" }),
            )
            .map_err(|e| format!("the preview's outline was refused: {}", e.to_value()))?;
        reply.structured["outline"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| format!("no outline in {}", reply.structured))
    }

    /// Every event of the open preview, all pages; leaves the last answer be.
    fn preview_events(&mut self) -> Result<Vec<Value>, String> {
        let caps = self.caps;
        let server = self.server()?;
        let mut events = Vec::new();
        loop {
            let reply = server
                .call(
                    "preview_events",
                    &CallCtx::new(caps),
                    json!({ "since": events.len() }),
                )
                .map_err(|e| format!("the preview's events were refused: {}", e.to_value()))?;
            let page = reply.structured["events"]
                .as_array()
                .ok_or_else(|| format!("no events in {}", reply.structured))?;
            if page.is_empty() {
                return Ok(events);
            }
            events.extend(page.iter().cloned());
        }
    }

    /// The reloads Studio reported, and every event as one line each: what
    /// a step that read the preview says when it was not what it wanted.
    fn reloads(events: &[Value]) -> (usize, String) {
        let reloads = events.iter().filter(|e| is_reload(e)).count();
        let lines: Vec<String> = events.iter().map(Value::to_string).collect();
        (reloads, lines.join("\n"))
    }

    fn answer(&self) -> Result<&Value, String> {
        match &self.answer {
            None => Err("no tool was called".to_owned()),
            Some(Err(e)) => Err(format!("the tool refused: {}", e.to_value())),
            Some(Ok(v)) => Ok(v),
        }
    }

    fn refusal(&self) -> Result<Value, String> {
        match &self.answer {
            Some(Err(e)) => Ok(e.to_value()["error"].clone()),
            Some(Ok(v)) => Err(format!("the tool answered: {v}")),
            None => Err("no tool was called".to_owned()),
        }
    }

    /// Writes kept values in for `"$name"` (a whole JSON string).
    fn arguments(&self, text: &str) -> Result<Value, String> {
        let mut value: Value =
            serde_json::from_str(text).map_err(|e| format!("the arguments are not JSON: {e}"))?;
        self.substitute(&mut value)?;
        Ok(value)
    }

    fn substitute(&self, value: &mut Value) -> StepResult {
        match value {
            Value::String(s) if s.starts_with('$') => {
                *value = self
                    .kept
                    .get(&s[1..])
                    .cloned()
                    .ok_or_else(|| format!("nothing was kept as `{}`", &s[1..]))?;
            }
            Value::Array(items) => {
                for item in items {
                    self.substitute(item)?;
                }
            }
            Value::Object(map) => {
                for item in map.values_mut() {
                    self.substitute(item)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
}

fn docstring(step: &Step) -> Result<String, String> {
    let text = step
        .docstring
        .as_deref()
        .ok_or_else(|| "this step needs a doc string".to_owned())?;
    // The doc string's content type (`"""qml`) arrives as its first line.
    let text = match text.split_once('\n') {
        Some((first, rest)) if matches!(first.trim(), "qml" | "json" | "text") => rest,
        _ => text,
    };
    Ok(dedent(text))
}

/// The doc string without the indentation its lines share: the runner keeps
/// the scenario's own.
fn dedent(text: &str) -> String {
    let indent = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.len() - l.trim_start().len())
        .min()
        .unwrap_or(0);
    text.lines()
        .map(|l| l.get(indent..).unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

/// A file as a doc string writes it: its lines, each ending in a newline.
fn file_text(step: &Step) -> Result<String, String> {
    Ok(format!("{}\n", docstring(step)?))
}

fn at<'v>(value: &'v Value, pointer: &str) -> Result<&'v Value, String> {
    value
        .pointer(pointer)
        .ok_or_else(|| format!("nothing at `{pointer}` in {value}"))
}

fn json(text: &str) -> Result<Value, String> {
    serde_json::from_str(text).map_err(|e| format!("`{text}` is not JSON: {e}"))
}

#[given("an empty project")]
fn empty_project(_: &mut StudioWorld) {}

#[given(regex = r#"^the file "([^"]+)":$"#)]
#[when(regex = r#"^somebody writes the file "([^"]+)":$"#)]
fn the_file(w: &mut StudioWorld, name: String, step: &Step) -> StepResult {
    let path = w.dir.path().join(&name);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, file_text(step)?).map_err(|e| e.to_string())
}

/// Served as a build serves the site it made, at the project's real path.
#[given(regex = r#"^the site at "([^"]+)" is served$"#)]
fn site_served(w: &mut StudioWorld, site: String) -> StepResult {
    let at = w
        .dir
        .path()
        .canonicalize()
        .map_err(|e| e.to_string())?
        .join(&site);
    let url = studio_mcp::site_build::serve(&at).map_err(|e| e.to_string())?;
    w.kept.insert(format!("site {site}"), Value::String(url));
    Ok(())
}

#[then(regex = r#"^the site served from "([^"]+)" answers "([^"]+)"$"#)]
fn site_answers(w: &mut StudioWorld, site: String, status: String) -> StepResult {
    use std::io::{Read, Write};
    let url = w
        .kept
        .get(&format!("site {site}"))
        .and_then(Value::as_str)
        .ok_or_else(|| format!("`{site}` was not served"))?;
    let host = url
        .trim_start_matches("http://")
        .trim_end_matches('/')
        .to_owned();
    let mut stream = std::net::TcpStream::connect(&host).map_err(|e| e.to_string())?;
    stream
        .write_all(format!("GET / HTTP/1.1\r\nHost: {host}\r\n\r\n").as_bytes())
        .map_err(|e| e.to_string())?;
    let mut said = String::new();
    stream
        .read_to_string(&mut said)
        .map_err(|e| e.to_string())?;
    said.starts_with(&format!("HTTP/1.1 {status}\r\n"))
        .then_some(())
        .ok_or_else(|| format!("{url} answered:\n{said}"))
}

#[given(regex = r#"^the file "([^"]+)" holds bytes that are not UTF-8$"#)]
fn not_utf8(w: &mut StudioWorld, name: String) -> StepResult {
    std::fs::write(w.dir.path().join(&name), b"Item { \xff }\n").map_err(|e| e.to_string())
}

#[when(regex = r#"^the file "([^"]+)" is rewritten outside Studio:$"#)]
fn rewritten(w: &mut StudioWorld, name: String, step: &Step) -> StepResult {
    std::fs::write(w.dir.path().join(&name), file_text(step)?).map_err(|e| e.to_string())
}

#[when(regex = r#"^the file "([^"]+)" is deleted outside Studio$"#)]
fn deleted(w: &mut StudioWorld, name: String) -> StepResult {
    std::fs::remove_file(w.dir.path().join(&name)).map_err(|e| e.to_string())
}

#[when(regex = r#"^a directory is made at "([^"]+)" outside Studio$"#)]
fn directory_outside(w: &mut StudioWorld, name: String) -> StepResult {
    std::fs::create_dir_all(w.dir.path().join(name)).map_err(|e| e.to_string())
}

#[given(regex = r#"^the link "([^"]+)" leads to "([^"]+)"$"#)]
fn link_inside(w: &mut StudioWorld, name: String, to: String) -> StepResult {
    std::os::unix::fs::symlink(w.dir.path().join(to), w.dir.path().join(name))
        .map_err(|e| e.to_string())
}

#[given(
    regex = r#"^the link "([^"]+)" leads to a directory outside the project holding "([^"]+)"$"#
)]
fn link_outside(w: &mut StudioWorld, name: String, file: String) -> StepResult {
    let outside = tempfile::tempdir().map_err(|e| e.to_string())?;
    std::fs::write(outside.path().join(file), "Item {}\n").map_err(|e| e.to_string())?;
    // The link may be below directories the project does not have yet.
    let at = w.dir.path().join(name);
    if let Some(parent) = at.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::os::unix::fs::symlink(outside.path(), at).map_err(|e| e.to_string())?;
    w.outside.push(outside);
    Ok(())
}

#[given(regex = r#"^the link "([^"]+)" leads to the file "([^"]+)" outside the project$"#)]
fn link_file_outside(w: &mut StudioWorld, name: String, file: String) -> StepResult {
    let outside = tempfile::tempdir().map_err(|e| e.to_string())?;
    let target = outside.path().join(file);
    std::fs::write(&target, "Item {}\n").map_err(|e| e.to_string())?;
    std::os::unix::fs::symlink(target, w.dir.path().join(name)).map_err(|e| e.to_string())?;
    w.outside.push(outside);
    Ok(())
}

#[given(regex = r#"^the named pipe "([^"]+)"$"#)]
fn named_pipe(w: &mut StudioWorld, name: String) -> StepResult {
    let at = w.dir.path().join(name);
    if let Some(parent) = at.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    // A reader of it waits for a writer that never comes.
    let made = std::process::Command::new("mkfifo")
        .arg(&at)
        .status()
        .map_err(|e| format!("mkfifo: {e}"))?;
    made.success()
        .then_some(())
        .ok_or_else(|| format!("mkfifo {}: {made}", at.display()))
}

#[then("nothing was written outside the project")]
fn nothing_outside(w: &mut StudioWorld) -> StepResult {
    // Each place a link leads to holds the one file the scenario put there.
    for outside in &w.outside {
        let entries: Vec<_> = std::fs::read_dir(outside.path())
            .map_err(|e| e.to_string())?
            .flatten()
            .map(|e| e.path())
            .collect();
        let untouched = matches!(entries.as_slice(), [one]
            if std::fs::read_to_string(one).is_ok_and(|text| text == "Item {}\n"));
        if !untouched {
            return Err(format!("{entries:?}"));
        }
    }
    Ok(())
}

#[given(
    regex = r#"^"([^"]+)" links to a directory outside the project that holds the file "([^"]+)"$"#
)]
fn links_out(w: &mut StudioWorld, link: String, file: String) -> StepResult {
    link_outside(w, link, file)
}

#[given(regex = r#"^"([^"]+)" links to "([^"]+)" in the project$"#)]
fn links_in(w: &mut StudioWorld, link: String, target: String) -> StepResult {
    #[cfg(unix)]
    return std::os::unix::fs::symlink(w.dir.path().join(&target), w.dir.path().join(&link))
        .map_err(|e| e.to_string());
    #[cfg(not(unix))]
    return Err(format!("`{link}`: links are made on unix only"));
}

/// `levels` directories below `under`, `0` to `levels - 1`, each holding one
/// file (unless "holding no files") and, but the last, two links `left` and
/// `right` to the next: a diamond at every level, so every way down through
/// the links is another copy of all below.
#[given(
    regex = r#"^a diamond of directory links (\d+) levels deep in "([^"]+)"( holding no files)?$"#
)]
fn diamond(w: &mut StudioWorld, levels: usize, under: String, empty: String) -> StepResult {
    let under = w.dir.path().join(under);
    for level in 0..levels {
        let dir = under.join(level.to_string());
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        if empty.is_empty() {
            std::fs::write(dir.join("level.txt"), format!("{level}\n"))
                .map_err(|e| e.to_string())?;
        }
        if level + 1 == levels {
            continue;
        }
        #[cfg(unix)]
        for side in ["left", "right"] {
            std::os::unix::fs::symlink(under.join((level + 1).to_string()), dir.join(side))
                .map_err(|e| e.to_string())?;
        }
        #[cfg(not(unix))]
        return Err("links are made on unix only".to_owned());
    }
    Ok(())
}

#[then(regex = r#"^it answered within (\d+) seconds?$"#)]
fn answered_within(w: &mut StudioWorld, seconds: u64) -> StepResult {
    let limit = std::time::Duration::from_secs(seconds);
    (w.took <= limit)
        .then_some(())
        .ok_or_else(|| format!("it took {:?}", w.took))
}

#[then(regex = r#"^the directory outside the project holds only "([^"]*)"$"#)]
fn outside_holds(w: &mut StudioWorld, names: String) -> StepResult {
    let outside = w.outside.last().ok_or("no directory outside the project")?;
    let mut held: Vec<String> = std::fs::read_dir(outside.path())
        .map_err(|e| e.to_string())?
        .map(|e| e.map(|e| e.file_name().to_string_lossy().into_owned()))
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())?;
    held.sort();
    let want: Vec<&str> = names.split(", ").filter(|n| !n.is_empty()).collect();
    if held != want {
        return Err(format!("it holds {held:?}, not {want:?}"));
    }
    for name in &held {
        let text = std::fs::read_to_string(outside.path().join(name)).map_err(|e| e.to_string())?;
        if text != "Item {}\n" {
            return Err(format!("`{name}` was written: {text:?}"));
        }
    }
    Ok(())
}

#[given(regex = r#"^previews run the program "([^"]*)"$"#)]
fn previews_run(w: &mut StudioWorld, program: String) -> StepResult {
    // A server already made keeps the program it was made with, so the next
    // call makes another over the same files.
    w.server = None;
    w.program = Some(w.dir.path().join(program));
    Ok(())
}

#[given("the studio tools are connected")]
fn connected(w: &mut StudioWorld) -> StepResult {
    w.server().map(|_| ())
}

#[given(regex = r#"^the studio tools are connected with the capabilities "([^"]*)"$"#)]
fn connected_with(w: &mut StudioWorld, caps: String) -> StepResult {
    w.caps = CapSet::parse_list(&caps).map_err(|e| e.to_string())?;
    w.server().map(|_| ())
}

#[given(regex = r#"^the agent has called the tool "([^"]+)"$"#)]
#[when(regex = r#"^the agent calls the tool "([^"]+)"$"#)]
fn calls(w: &mut StudioWorld, tool: String) -> StepResult {
    w.call(&tool, Value::Object(Default::default()))
}

#[when(regex = r#"^the agent opens the project "([^"]+)" by its absolute path$"#)]
fn opens_by_absolute_path(w: &mut StudioWorld, name: String) -> StepResult {
    let path = w.dir.path().join(&name);
    let path = path.to_str().ok_or("the path is not text")?.to_owned();
    w.call("project_open", serde_json::json!({ "path": path }))
}

#[given(regex = r#"^the folder "([^"]+)" beside the workspace holds the file "([^"]+)":$"#)]
fn folder_beside(w: &mut StudioWorld, folder: String, name: String, step: &Step) -> StepResult {
    let text = file_text(step)?;
    if !w.beside.contains_key(&folder) {
        let made = tempfile::tempdir().map_err(|e| e.to_string())?;
        w.beside.insert(folder.clone(), made);
    }
    let path = w.beside[&folder].path().join(name);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, text).map_err(|e| e.to_string())
}

fn beside_path(w: &StudioWorld, folder: &str) -> Result<String, String> {
    let dir = w
        .beside
        .get(folder)
        .ok_or_else(|| format!("no folder {folder:?} beside the workspace"))?;
    dir.path()
        .to_str()
        .map(str::to_owned)
        .ok_or_else(|| "the path is not text".to_owned())
}

#[given(
    regex = r#"^the person has chosen the folder "([^"]+)" beside the workspace in Studio's window$"#
)]
fn person_chose_folder(w: &mut StudioWorld, folder: String) -> StepResult {
    let path = beside_path(w, &folder)?;
    w.server()?.choose_folder(&path);
    Ok(())
}

#[given(regex = r#"^the agent opens the folder "([^"]+)" beside the workspace$"#)]
#[when(regex = r#"^the agent opens the folder "([^"]+)" beside the workspace$"#)]
fn opens_folder_beside(w: &mut StudioWorld, folder: String) -> StepResult {
    let path = beside_path(w, &folder)?;
    w.call("project_open", serde_json::json!({ "folder": path }))
}

#[when(
    regex = r#"^the agent opens the folder "([^"]+)" beside the workspace and lists its files$"#
)]
fn opens_folder_and_lists(w: &mut StudioWorld, folder: String) -> StepResult {
    let path = beside_path(w, &folder)?;
    w.call(
        "project_open",
        serde_json::json!({ "folder": path, "files": "list" }),
    )
}

#[then(regex = r#"^the answer's "(/[^"]*)" names the folder "([^"]+)" beside the workspace$"#)]
fn names_folder_beside(w: &mut StudioWorld, pointer: String, folder: String) -> StepResult {
    let want = std::fs::canonicalize(beside_path(w, &folder)?).map_err(|e| e.to_string())?;
    let got = at(w.answer()?, &pointer)?
        .as_str()
        .ok_or_else(|| format!("`{pointer}` is not text"))?;
    let got = std::fs::canonicalize(got).map_err(|e| format!("{got}: {e}"))?;
    (got == want)
        .then_some(())
        .ok_or_else(|| format!("{} is not {}", got.display(), want.display()))
}

#[given(regex = r#"^the agent has called the tool "([^"]+)" with:$"#)]
#[when(regex = r#"^the agent calls the tool "([^"]+)" with:$"#)]
fn calls_with(w: &mut StudioWorld, tool: String, step: &Step) -> StepResult {
    let args = w.arguments(&docstring(step)?)?;
    w.call(&tool, args)?;
    // A `Given` sets the scene (an `And` under one too): a refusal there is
    // the scenario's mistake.
    if step.ty == StepType::Given {
        w.answer()?;
    }
    Ok(())
}

// `call_tool` is what MCP reaches, and a wait takes its own way through it.
#[when(regex = r#"^the agent asks the server to wait with:$"#)]
async fn asks_to_wait(w: &mut StudioWorld, step: &Step) -> StepResult {
    let args = w.arguments(&docstring(step)?)?;
    let caps = w.caps;
    let ctx = CallCtx::new(caps);
    let out = w.server()?.call_tool("preview_events", &ctx, args).await;
    w.answer = Some(out.map(|reply| reply.structured));
    Ok(())
}

#[given(regex = r#"^a second agent named "([^"]+)" has called the tool "([^"]+)" with:$"#)]
#[when(regex = r#"^a second agent named "([^"]+)" calls the tool "([^"]+)" with:$"#)]
fn second_calls_with(w: &mut StudioWorld, name: String, tool: String, step: &Step) -> StepResult {
    let args = w.arguments(&docstring(step)?)?;
    w.call_as(Some(name), &tool, args)?;
    if step.ty == StepType::Given {
        w.answer()?;
    }
    Ok(())
}

#[given(regex = r#"^the empty directory "([^"]+)"$"#)]
fn empty_directory(w: &mut StudioWorld, name: String) -> StepResult {
    std::fs::create_dir_all(w.dir.path().join(name)).map_err(|e| e.to_string())
}

#[given(regex = r#"^a site is being built from "([^"]+)"$"#)]
fn being_built(w: &mut StudioWorld, bundle: String) -> StepResult {
    let root = w.dir.path().canonicalize().map_err(|e| e.to_string())?;
    w.building = Some(studio_mcp::export::BeingBuilt::hold(root.join(bundle)));
    Ok(())
}

#[given(regex = r#"^a deck is being exported to "([^"]+)"$"#)]
fn deck_being_written(w: &mut StudioWorld, bundle: String) -> StepResult {
    let root = w.dir.path().canonicalize().map_err(|e| e.to_string())?;
    let held = studio_mcp::export::DeckBeingWritten::hold(&root, &root.join(bundle))
        .map_err(|e| e.message)?;
    w.deck_written = Some(held);
    Ok(())
}

// The hold opens its own lock files, and a lock is held per open file, so
// Studio's export meets it as it meets one taken in another process.
#[given(regex = r#"^another Studio is exporting to "([^"]+)"$"#)]
fn another_studio_exports(w: &mut StudioWorld, out: String) -> StepResult {
    let root = w.dir.path().canonicalize().map_err(|e| e.to_string())?;
    let held = studio_mcp::export::OutReserved::hold(&root, &[std::path::Path::new(&out)])
        .map_err(|e| e.message)?;
    w.theirs = Some(held);
    Ok(())
}

#[when(regex = r"^that Studio stops$")]
fn that_studio_stops(w: &mut StudioWorld) {
    w.theirs = None;
}

/// Names the project another Studio builds a site of: this runner started
/// with it is that Studio (see [`other_studio`]).
const OTHER_STUDIO: &str = "STUDIO_FEATURES_BUILDS";

/// Another Studio on the project, in a process of its own so that it can be
/// killed, and the builder it started. Neither outlives the scenario.
struct OtherStudio {
    studio: std::process::Child,
    builder: Option<rustix::process::Pid>,
}

impl OtherStudio {
    fn kill(&mut self) {
        let _ = self.studio.kill();
        let _ = self.studio.wait();
    }

    fn end_builder(&mut self) {
        if let Some(pid) = self.builder.take() {
            let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
        }
    }
}

impl Drop for OtherStudio {
    fn drop(&mut self) {
        self.kill();
        self.end_builder();
    }
}

/// What this runner does when started as another Studio: exports `entry` and
/// builds its site, through the tool an agent calls.
fn other_studio(project: &std::path::Path) {
    let server = StudioServer::new(Studio::open(project).expect("the project opens"));
    let caps = CapSet::of([Cap::Inspect, Cap::Mutate, Cap::Fs, Cap::Run]);
    let entry = std::env::args().nth(1).expect("the entry to export");
    let out = server.call(
        "export",
        &CallCtx::new(caps),
        json!({
            "entry": entry, "target": "web", "build": true,
            "ljos_web": "standin", "qmlc": "standin/qmlc",
        }),
    );
    // Only a builder that ended lets it answer, and none does by itself.
    panic!("the build ended: {:?}", out.map(|reply| reply.structured));
}

/// Waits for `ready` to answer, for as long as a busy machine may take.
fn wait_for<T>(what: &str, mut ready: impl FnMut() -> Result<T, String>) -> Result<T, String> {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        match ready() {
            Ok(value) => return Ok(value),
            Err(why) if std::time::Instant::now() > until => {
                return Err(format!("{what}: {why}, after 30 s"));
            }
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(20)),
        }
    }
}

#[given(regex = r#"^another Studio is building the site of "([^"]+)", its builder at work$"#)]
fn another_studio_builds(w: &mut StudioWorld, entry: String) -> StepResult {
    use std::os::unix::fs::PermissionsExt as _;
    // The builder: it says who it is, reads nothing and does not end.
    let node = w.state.path().join("working-node");
    let said = w.state.path().join("builder");
    let script = format!(
        "#!/bin/sh\necho $$ > '{}'\nexec sleep 300\n",
        said.display()
    );
    std::fs::write(&node, script).map_err(|e| e.to_string())?;
    std::fs::set_permissions(&node, std::fs::Permissions::from_mode(0o755))
        .map_err(|e| e.to_string())?;
    let studio = std::process::Command::new(std::env::current_exe().map_err(|e| e.to_string())?)
        .arg(entry)
        .env(OTHER_STUDIO, w.dir.path())
        .env("NODE", &node)
        .spawn()
        .map_err(|e| e.to_string())?;
    let other = w.builds.insert(OtherStudio {
        studio,
        builder: None,
    });
    let pid = wait_for("the other Studio's builder did not start", || {
        if let Ok(Some(status)) = other.studio.try_wait() {
            return Err(format!("that Studio ended ({status})"));
        }
        let pid = std::fs::read_to_string(&said).map_err(|e| e.to_string())?;
        pid.trim()
            .parse()
            .ok()
            .and_then(rustix::process::Pid::from_raw)
            .ok_or_else(|| format!("it said `{pid}`"))
    })?;
    other.builder = Some(pid);
    Ok(())
}

#[when(regex = r"^that Studio is killed$")]
fn that_studio_is_killed(w: &mut StudioWorld) -> StepResult {
    w.builds.as_mut().ok_or("no other Studio builds")?.kill();
    Ok(())
}

// A killed process is gone a moment after the call that kills it answers,
// and only the system then waits for it: its locks tell that it is.
#[when(regex = r"^that Studio's builder ends$")]
fn that_studios_builder_ends(w: &mut StudioWorld) -> StepResult {
    let builds = w.builds.as_mut().ok_or("no other Studio builds")?;
    builds.end_builder();
    let held = w.dir.path().join(".studio");
    let mut locks = vec![held.join("site-work.lock")];
    for lock in std::fs::read_dir(held.join("exports")).map_err(|e| e.to_string())? {
        locks.push(lock.map_err(|e| e.to_string())?.path());
    }
    for lock in locks {
        wait_for("a lock outlived the builder", || {
            let file = std::fs::File::open(&lock).map_err(|e| e.to_string())?;
            file.try_lock()
                .map_err(|e| format!("{}: {e}", lock.display()))
        })?;
    }
    Ok(())
}

#[when(regex = r"^the build ends$")]
fn build_ends(w: &mut StudioWorld) {
    w.building = None;
}

#[when(regex = r"^(\d+) seconds pass with no call$")]
fn seconds_pass(w: &mut StudioWorld, seconds: u64) -> StepResult {
    w.clock.pass(std::time::Duration::from_secs(seconds));
    Ok(())
}

#[when(
    regex = r#"^"([^"]+)" calls the tool "([^"]+)" on "([^"]+)" every (\d+) seconds for (\d+) seconds$"#
)]
fn calls_every(
    w: &mut StudioWorld,
    name: String,
    tool: String,
    doc: String,
    every: u64,
    total: u64,
) -> StepResult {
    let mut passed = 0;
    while passed < total {
        let by = every.min(total - passed);
        w.clock.pass(std::time::Duration::from_secs(by));
        passed += by;
        w.call_as(Some(name.clone()), &tool, json!({ "doc": doc }))?;
        w.answer()
            .map_err(|e| format!("{passed} seconds in, {name}'s call: {e}"))?;
    }
    Ok(())
}

#[when(regex = r#"^a person types in the code view of "([^"]+)", replacing "(.*)" with "(.*)"$"#)]
fn person_types(w: &mut StudioWorld, doc: String, old: String, new: String) -> StepResult {
    let server = w.server()?;
    let studio = server.studio();
    let mut studio = studio.lock().map_err(|e| e.to_string())?;
    let (text, generation) = studio.session.text(&doc).map_err(|e| e.to_string())?;
    // A step writes `\"` for a quote and `\n` for a line break.
    let unquote = |t: &str| t.replace("\\\"", "\"").replace("\\n", "\n");
    let old = unquote(&old);
    let start = text
        .find(&old)
        .ok_or_else(|| format!("`{old}` is not in {doc}"))?;
    let range = start..start + old.len();
    // The window's writer, whoever called last.
    let now = studio.session.now_ms();
    studio.session.act_as(studio_mcp::PERSON, now);
    studio
        .session
        .replace_text(&doc, Some(generation), Some(range), &unquote(&new), false)
        .map_err(|e| e.to_string())?;
    Ok(())
}

// Over the served surface, on one thread, as `studio --mcp` calls it: a wait
// that blocked here would answer first, and only after its whole length.
#[then(
    regex = r#"^the tool "([^"]+)" answers while a wait past the answer's rests is parked, and the wait ends with the server$"#
)]
fn answers_past_a_wait(w: &mut StudioWorld, tool: String) -> StepResult {
    let rests = at(w.answer()?, "/rests")?.clone();
    let caps = w.caps;
    let server = w.server()?.clone();
    let ctx = CallCtx::new(caps);
    let (done, ended) = std::sync::mpsc::channel();
    // Its own thread, for a wait that keeps the runtime from dropping would
    // hang the scenario for the hour.
    std::thread::spawn(move || {
        let answer = (|| {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| e.to_string())?;
            runtime.block_on(async {
                // The app may move on: an answer is a new rest to wait past.
                let mut rests = rests;
                for wait_ms in [100, 3_600_000, 3_600_000, 3_600_000, 3_600_000] {
                    let mut wait = server.call_tool(
                        "preview_events",
                        &ctx,
                        json!({"wait_ms": wait_ms, "rests": rests}),
                    );
                    if wait_ms == 100 {
                        rests =
                            (&mut wait).await.map_err(|e| e.message)?.structured["rests"].clone();
                        continue;
                    }
                    let other = server.call_tool(&tool, &ctx, json!({}));
                    tokio::select! {
                        biased;
                        answer = &mut wait => {
                            rests = answer.map_err(|e| e.message)?.structured["rests"].clone();
                        }
                        other = other => return other.map(drop).map_err(|e| e.message),
                    }
                }
                Err("the wait was never parked".to_owned())
            })
        })();
        let _ = done.send(answer);
    });
    ended
        .recv_timeout(std::time::Duration::from_secs(30))
        .map_err(|_| "the server did not end with a wait parked".to_owned())?
}

/// The longest a frame waits for the next, in ms (60 Hz): a preview that
/// wakes as soon as that is drawing what still moves.
const FRAME_MS: u64 = 17;

/// Whether what the preview shows still moves: it is drawing frame after
/// frame, as now or at its next rest within a tenth of a second.
fn still_moves(watch: &dyn RestWatch) -> Result<bool, String> {
    let drawing =
        |rest: &studio_core::preview::Rest| rest.wake_in_ms.is_some_and(|ms| ms <= FRAME_MS);
    let now = watch.wait(None, 0).map_err(|e| e.to_string())?;
    if drawing(&now) {
        return Ok(true);
    }
    let next = watch
        .wait(Some(now.rests), 100)
        .map_err(|e| e.to_string())?;
    Ok(next.rests != now.rests && drawing(&next))
}

// The first call on a thread of its own, as a second client makes it.
#[when(
    regex = r#"^the agent calls the tool "([^"]+)" with the following, and the tool "([^"]+)" once its input is in:$"#
)]
fn calls_once_input_is_in(
    w: &mut StudioWorld,
    first: String,
    second: String,
    step: &Step,
) -> StepResult {
    let args = w.arguments(&docstring(step)?)?;
    let caps = w.caps;
    let server = w.server()?.clone();
    let (heard, input_in) = std::sync::mpsc::channel();
    *w.input_heard
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(heard);
    let (done, answered) = std::sync::mpsc::channel();
    let first_server = server.clone();
    let first_tool = first.clone();
    std::thread::spawn(move || {
        let out = first_server.call(&first_tool, &CallCtx::new(caps), args);
        let _ = done.send((std::time::Instant::now(), out));
    });
    let watch = input_in.recv_timeout(std::time::Duration::from_secs(30));
    w.input_heard
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
    let Ok(watch) = watch else {
        let out = answered
            .recv_timeout(std::time::Duration::from_secs(30))
            .map(|(_, out)| out.map(|reply| reply.structured).map_err(|e| e.to_value()));
        return Err(format!("`{first}` put no input in; it ended with {out:?}"));
    };
    server
        .call(&second, &CallCtx::new(caps), json!({}))
        .map_err(|e| format!("`{second}` was refused: {}", e.to_value()))?;
    let second_at = std::time::Instant::now();
    let moves = match watch.as_deref() {
        Some(watch) => still_moves(watch),
        None => Err("the preview cannot be watched".to_owned()),
    };
    let (first_at, out) = answered
        .recv_timeout(std::time::Duration::from_secs(60))
        .map_err(|_| format!("`{first}` did not answer within a minute"))?;
    let out = out.map(|reply| reply.structured);
    if let (Ok(answer), Some(output)) = (&out, studio_mcp::schema::answer_schema(&first)) {
        let broken = schema::validate(&output, answer);
        if !broken.is_empty() {
            let broken: Vec<String> = broken.iter().map(ToString::to_string).collect();
            return Err(format!(
                "`{first}` answered against its outputSchema: {}\nanswer: {answer}",
                broken.join("; ")
            ));
        }
    }
    w.answer = Some(out);
    w.images = Vec::new();
    w.overlap = Some((second_at < first_at, moves));
    Ok(())
}

#[then("the second tool answered before the first, while the page still moved")]
fn second_answered_first(w: &mut StudioWorld) -> StepResult {
    match w.overlap.take() {
        None => Err("no two calls were made at once".to_owned()),
        Some((false, moves)) => Err(format!(
            "the second tool answered only after the first (the page still moved then: {moves:?})"
        )),
        Some((true, Ok(true))) => Ok(()),
        Some((true, Ok(false))) => {
            Err("the second tool answered first, but the page had stopped by then".to_owned())
        }
        Some((true, Err(e))) => Err(format!(
            "the second tool answered first; whether the page moved is not known: {e}"
        )),
    }
}

#[given(regex = r#"^the agent keeps the answer's "(/[^"]*)" as "([^"]+)"$"#)]
#[when(regex = r#"^the agent keeps the answer's "(/[^"]*)" as "([^"]+)"$"#)]
#[then(regex = r#"^the agent keeps the answer's "(/[^"]*)" as "([^"]+)"$"#)]
fn keeps(w: &mut StudioWorld, pointer: String, name: String) -> StepResult {
    let value = at(w.answer()?, &pointer)?.clone();
    w.kept.insert(name, value);
    Ok(())
}

// The value is JSON, which never starts with the `a` of "absent".
#[then(regex = r#"^the answer's "(/[^"]*)" is ([^a].*)$"#)]
fn answer_is(w: &mut StudioWorld, pointer: String, want: String) -> StepResult {
    let mut want = json(&want)?;
    w.substitute(&mut want)?;
    let got = at(w.answer()?, &pointer)?;
    (*got == want)
        .then_some(())
        .ok_or_else(|| format!("`{pointer}` is {got}, not {want}"))
}

// The floor is a number, or a value kept as `$name`: where a layout puts
// one object is told against where it put another, not against a size the
// theme's tokens could move.
#[then(regex = r#"^the answer's "(/[^"]*)" is above (-?[0-9.]+|\$[A-Za-z_]+)$"#)]
fn answer_is_above(w: &mut StudioWorld, pointer: String, floor: String) -> StepResult {
    let floor = match floor.strip_prefix('$') {
        Some(name) => w
            .kept
            .get(name)
            .ok_or_else(|| format!("nothing was kept as `{name}`"))?
            .as_f64()
            .ok_or_else(|| format!("`{name}` was kept as no number"))?,
        None => floor
            .parse::<f64>()
            .map_err(|e| format!("`{floor}` is no number: {e}"))?,
    };
    let got = at(w.answer()?, &pointer)?;
    let number = got
        .as_f64()
        .ok_or_else(|| format!("`{pointer}` is {got}, not a number"))?;
    (number > floor)
        .then_some(())
        .ok_or_else(|| format!("`{pointer}` is {number}, not above {floor}"))
}

#[then(regex = r#"^the answer's "(/[^"]*)" is:$"#)]
fn answer_text_is(w: &mut StudioWorld, pointer: String, step: &Step) -> StepResult {
    let want = file_text(step)?;
    let got = at(w.answer()?, &pointer)?;
    // A string is compared as text; anything else as the JSON the docstring
    // holds, so a list of records reads as one.
    let same = match got.as_str() {
        Some(text) => text == want,
        None => {
            serde_json::from_str::<serde_json::Value>(&want).map_err(|e| {
                format!("`{pointer}` is not text, and the docstring is no JSON: {e}")
            })? == *got
        }
    };
    same.then_some(()).ok_or_else(|| {
        let shown = got.as_str().map_or_else(|| got.to_string(), str::to_owned);
        format!("`{pointer}` is:\n{shown}\nnot:\n{want}")
    })
}

#[then(regex = r#"^the answer's "(/[^"]*)" has (\d+) entr(?:y|ies)$"#)]
fn answer_has(w: &mut StudioWorld, pointer: String, count: usize) -> StepResult {
    let got = at(w.answer()?, &pointer)?;
    let len = got
        .as_array()
        .ok_or_else(|| format!("`{pointer}` is not a list: {got}"))?
        .len();
    (len == count)
        .then_some(())
        .ok_or_else(|| format!("`{pointer}` has {len} entries: {got}"))
}

/// One entry of a list is the docstring's JSON, wherever it is in the list:
/// what a scenario says of one member, not of the order of the rest.
#[then(regex = r#"^the answer's "(/[^"]*)" has the entry:$"#)]
fn answer_has_entry(w: &mut StudioWorld, pointer: String, step: &Step) -> StepResult {
    let want: Value = serde_json::from_str(&file_text(step)?)
        .map_err(|e| format!("the docstring is no JSON: {e}"))?;
    let got = at(w.answer()?, &pointer)?;
    let list = got
        .as_array()
        .ok_or_else(|| format!("`{pointer}` is not a list: {got}"))?;
    list.contains(&want)
        .then_some(())
        .ok_or_else(|| format!("`{pointer}` has no entry {want}: {got}"))
}

/// One entry of a list holds the docstring's fields with those values,
/// whatever else it holds: a finding of Ljós's audit names its rule and its
/// place, and says more in words that are Ljós's to choose.
#[then(regex = r#"^the answer's "(/[^"]*)" has an entry with:$"#)]
fn answer_has_entry_with(w: &mut StudioWorld, pointer: String, step: &Step) -> StepResult {
    let mut want: Value = serde_json::from_str(&file_text(step)?)
        .map_err(|e| format!("the docstring is no JSON: {e}"))?;
    w.substitute(&mut want)?;
    let got = at(w.answer()?, &pointer)?.clone();
    entry_with(&got, &pointer, &want)
}

#[then(regex = r#"^the refusal's "(/[^"]*)" has an entry with:$"#)]
fn refusal_has_entry_with(w: &mut StudioWorld, pointer: String, step: &Step) -> StepResult {
    let mut want: Value = serde_json::from_str(&file_text(step)?)
        .map_err(|e| format!("the docstring is no JSON: {e}"))?;
    w.substitute(&mut want)?;
    let error = w.refusal()?;
    let got = at(&error, &pointer)?.clone();
    entry_with(&got, &pointer, &want)
}

fn entry_with(got: &Value, pointer: &str, want: &Value) -> StepResult {
    let fields = want
        .as_object()
        .ok_or_else(|| format!("the docstring is no object: {want}"))?;
    let list = got
        .as_array()
        .ok_or_else(|| format!("`{pointer}` is not a list: {got}"))?;
    list.iter()
        .any(|entry| {
            fields
                .iter()
                .all(|(key, value)| entry.get(key) == Some(value))
        })
        .then_some(())
        .ok_or_else(|| format!("`{pointer}` has no entry with {want}: {got}"))
}

#[then(regex = r#"^the answer's "(/[^"]*)" is absent$"#)]
fn answer_absent(w: &mut StudioWorld, pointer: String) -> StepResult {
    match w.answer()?.pointer(&pointer) {
        None => Ok(()),
        Some(v) => Err(format!("`{pointer}` is {v}")),
    }
}

#[then(regex = r#"^the answer's "(/[^"]*)" contains "([^"]*)"$"#)]
fn answer_contains(w: &mut StudioWorld, pointer: String, text: String) -> StepResult {
    let got = at(w.answer()?, &pointer)?;
    match got.as_str() {
        Some(got) if got.contains(&text) => Ok(()),
        _ => Err(format!("`{pointer}` is {got}, without {text:?}")),
    }
}

#[then(regex = r#"^the answer's "(/[^"]*)" does not contain "([^"]*)"$"#)]
fn answer_lacks(w: &mut StudioWorld, pointer: String, text: String) -> StepResult {
    let got = at(w.answer()?, &pointer)?;
    match got.as_str() {
        Some(got) if !got.contains(&text) => Ok(()),
        _ => Err(format!("`{pointer}` is {got}, with {text:?}")),
    }
}

#[then(regex = r#"^the answer's "(/[^"]*)" lists "([^"]*)"$"#)]
fn answer_lists(w: &mut StudioWorld, pointer: String, names: String) -> StepResult {
    let got = at(w.answer()?, &pointer)?;
    let want: Vec<Value> = names
        .split(',')
        .map(|n| Value::String(n.trim().to_owned()))
        .filter(|v| v.as_str() != Some(""))
        .collect();
    (got.as_array() == Some(&want))
        .then_some(())
        .ok_or_else(|| format!("`{pointer}` is {got}"))
}

#[then(regex = r#"^the agent is refused with "([a-z_]+)"$"#)]
fn refused(w: &mut StudioWorld, code: String) -> StepResult {
    let error = w.refusal()?;
    (error["code"] == code.as_str())
        .then_some(())
        .ok_or_else(|| format!("refused with {error}"))
}

#[then(regex = r#"^the refusal's "(/[^"]*)" is (.+)$"#)]
fn refusal_is(w: &mut StudioWorld, pointer: String, want: String) -> StepResult {
    let want = json(&want)?;
    let error = w.refusal()?;
    let got = at(&error, &pointer)?;
    (*got == want)
        .then_some(())
        .ok_or_else(|| format!("`{pointer}` is {got}, not {want}"))
}

/// A refusal that names a path holds it as the system wrote it, which is
/// absolute and the scenario's directory is not known to it.
#[then(regex = r#"^the refusal's "(/[^"]*)" contains "([^"]*)"$"#)]
fn refusal_contains(w: &mut StudioWorld, pointer: String, text: String) -> StepResult {
    let error = w.refusal()?;
    let got = at(&error, &pointer)?;
    match got.as_str() {
        Some(got) if got.contains(&text) => Ok(()),
        _ => Err(format!("`{pointer}` is {got}, without {text:?}")),
    }
}

/// Ljós's messages name a column and a contrast that are its to choose;
/// a scenario pins what it means and leaves those to a pattern.
#[then(regex = r#"^the refusal's message matches "(.+)"$"#)]
fn refusal_matches(w: &mut StudioWorld, pattern: String) -> StepResult {
    let error = w.refusal()?;
    let message = error["message"].as_str().unwrap_or_default();
    let pattern = regex::Regex::new(&pattern).map_err(|e| e.to_string())?;
    pattern
        .is_match(message)
        .then_some(())
        .ok_or_else(|| format!("the message is {message:?}"))
}

#[then(regex = r#"^the file "([^"]+)" is:$"#)]
fn file_is(w: &mut StudioWorld, name: String, step: &Step) -> StepResult {
    let want = file_text(step)?;
    let got =
        std::fs::read_to_string(w.dir.path().join(&name)).map_err(|e| format!("`{name}`: {e}"))?;
    (got == want)
        .then_some(())
        .ok_or_else(|| format!("`{name}` is:\n{got}\nnot:\n{want}"))
}

#[then(regex = r"^the history has (\d+) entr(?:y|ies)$")]
fn history_has(w: &mut StudioWorld, want: usize) -> StepResult {
    w.call("history", serde_json::json!({ "action": "list" }))?;
    let answer = w.answer()?;
    let got = answer["done"].as_array().map_or(0, Vec::len);
    (got == want)
        .then_some(())
        .ok_or_else(|| format!("the history has {got} entries, not {want}: {answer}"))
}

#[then(regex = r#"^the file "([^"]+)" contains "(.*)"$"#)]
fn file_contains(w: &mut StudioWorld, name: String, want: String) -> StepResult {
    let want = want.replace("\\\"", "\"");
    let got =
        std::fs::read_to_string(w.dir.path().join(&name)).map_err(|e| format!("`{name}`: {e}"))?;
    got.contains(&want)
        .then_some(())
        .ok_or_else(|| format!("`{name}` does not contain {want:?}:\n{got}"))
}

#[then(regex = r#"^the file "([^"]+)" contains:$"#)]
fn file_contains_text(w: &mut StudioWorld, name: String, step: &Step) -> StepResult {
    let want = docstring(step)?;
    let want = want.as_str();
    let got =
        std::fs::read_to_string(w.dir.path().join(&name)).map_err(|e| format!("`{name}`: {e}"))?;
    got.contains(want)
        .then_some(())
        .ok_or_else(|| format!("`{name}` does not contain {want:?}:\n{got}"))
}

#[then(regex = r#"^the file "([^"]+)" does not contain "(.*)"$"#)]
fn file_lacks(w: &mut StudioWorld, name: String, want: String) -> StepResult {
    let got =
        std::fs::read_to_string(w.dir.path().join(&name)).map_err(|e| format!("`{name}`: {e}"))?;
    (!got.contains(&want))
        .then_some(())
        .ok_or_else(|| format!("`{name}` contains {want:?}:\n{got}"))
}

#[then(regex = r#"^the file "([^"]+)" does not exist$"#)]
fn file_absent(w: &mut StudioWorld, name: String) -> StepResult {
    (!w.dir.path().join(&name).exists())
        .then_some(())
        .ok_or_else(|| format!("`{name}` exists"))
}

#[then(regex = r#"^the file "([^"]+)" exists$"#)]
fn file_exists(w: &mut StudioWorld, name: String) -> StepResult {
    w.dir
        .path()
        .join(&name)
        .is_file()
        .then_some(())
        .ok_or_else(|| format!("`{name}` does not exist"))
}

#[given(regex = r#"^the directory "([^"]+)" is deleted$"#)]
fn directory_deleted(w: &mut StudioWorld, name: String) -> StepResult {
    std::fs::remove_dir_all(w.dir.path().join(&name)).map_err(|e| format!("`{name}`: {e}"))
}

/// A new server on the same directory: what a session kept in memory is
/// gone, what it wrote is read again.
#[given("the studio tools are reconnected")]
fn reconnected(w: &mut StudioWorld) -> StepResult {
    w.server = None;
    w.server().map(|_| ())
}

/// The bundle is copied somewhere apart from the project, so it can only
/// run on what it holds, and started as its manifest says.
#[then(
    regex = r#"^the bundle "([^"]+)", copied out of the project, runs headless and shows what the preview shows$"#
)]
fn bundle_runs(w: &mut StudioWorld, out: String) -> StepResult {
    use studio_core::preview::{PreviewHost, PreviewSpec, Target};

    w.answer()?;
    let want = w.preview_outline()?;
    let copy = tempfile::tempdir().map_err(|e| e.to_string())?;
    copy_dir(&w.dir.path().join(&out), copy.path())?;
    let manifest: studio_mcp::export::Manifest = serde_json::from_str(
        &std::fs::read_to_string(copy.path().join(studio_mcp::export::MANIFEST))
            .map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let state = tempfile::tempdir().map_err(|e| e.to_string())?;
    // A directory for the host to make: a temporary directory itself is as
    // open as the umask leaves it.
    let mut host = NativeHost::new(
        copy.path(),
        NativeHost::default_program(),
        state.path().join("preview"),
    );
    host.open(&PreviewSpec {
        entry: manifest.entry,
        // What `preview_open` runs at when no size is given.
        size: Target::Desktop.size(),
        aliases: Vec::new(),
        types: Vec::new(),
    })
    .map_err(|e| format!("the bundle does not start: {e}"))?;
    let got = host.outline().map_err(|e| e.to_string())?;
    (got == want)
        .then_some(())
        .ok_or_else(|| format!("the bundle shows:\n{got}\nthe preview:\n{want}"))
}

#[then(regex = r#"^the answer's "(/[^"]*)" names the ljos-web commit Studio is pinned to$"#)]
fn names_pinned_ljos_web(w: &mut StudioWorld, pointer: String) -> StepResult {
    // The pin's one place, read as the tasks and CI read it.
    let rev = std::fs::read_to_string(
        std::path::Path::new(&manifest_dir()).join("../../web/ljos-web.rev"),
    )
    .map_err(|e| e.to_string())?;
    let got = at(w.answer()?, &pointer)?;
    (got == rev.trim())
        .then_some(())
        .ok_or_else(|| format!("{got} is not the pin {}", rev.trim()))
}

/// The site bundle is copied out of the project, so the builder can only
/// build what it holds.
#[then(regex = r#"^a site builder held to the contract builds "([^"]+)", starting at "([^"]+)"$"#)]
fn site_builds(w: &mut StudioWorld, out: String, entry: String) -> StepResult {
    w.answer()?;
    let copy = tempfile::tempdir().map_err(|e| e.to_string())?;
    copy_dir(&w.dir.path().join(&out), copy.path())?;
    let site = site::build(copy.path(), &entry)?;
    site.documents
        .contains_key(&site.entry)
        .then_some(())
        .ok_or_else(|| format!("the site compiles no `{}`: {site:?}", site.entry))
}

fn copy_dir(from: &std::path::Path, to: &std::path::Path) -> StepResult {
    for entry in std::fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let target = to.join(entry.file_name());
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        // A bundle's links are relative to it, so they hold in the copy.
        if kind.is_symlink() {
            let link = std::fs::read_link(entry.path()).map_err(|e| e.to_string())?;
            #[cfg(unix)]
            std::os::unix::fs::symlink(link, &target).map_err(|e| e.to_string())?;
            #[cfg(not(unix))]
            return Err(format!("{}: links are copied on unix only", link.display()));
        } else if kind.is_dir() {
            std::fs::create_dir_all(&target).map_err(|e| e.to_string())?;
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

#[then(regex = r#"^the agent is offered the tools "([^"]*)"$"#)]
fn offered(w: &mut StudioWorld, names: String) -> StepResult {
    let caps = w.caps;
    let got: Vec<&str> = w.server()?.tools().visible(caps).map(|d| d.name).collect();
    let want: Vec<&str> = names
        .split(',')
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .collect();
    (got == want)
        .then_some(())
        .ok_or_else(|| format!("offered {got:?}"))
}

// As `tools/list` writes each tool; the listing is one answer and is paid for
// by every session.
#[then(regex = r#"^the list of tools is at most (\d+) bytes$"#)]
fn list_within(w: &mut StudioWorld, cap: usize) -> StepResult {
    let caps = w.caps;
    let tools: Vec<Value> = w
        .server()?
        .tools()
        .visible(caps)
        .map(|d| {
            json!({
                "name": d.name,
                "description": d.description,
                "annotations": d.annotations,
                "inputSchema": &*d.input_schema,
                "outputSchema": d.output_schema.as_deref(),
            })
        })
        .collect();
    let bytes = json!({ "tools": tools }).to_string().len();
    // A list over its cap names what to cut first.
    let mut sizes: Vec<(usize, &str)> = tools
        .iter()
        .map(|t| (t.to_string().len(), t["name"].as_str().unwrap_or("?")))
        .collect();
    sizes.sort_unstable_by(|a, b| b.cmp(a));
    (bytes <= cap).then_some(()).ok_or_else(|| {
        let largest: Vec<String> = sizes
            .iter()
            .map(|(n, name)| format!("{name} {n}"))
            .collect();
        format!(
            "the list is {bytes} bytes; per tool: {}",
            largest.join(", ")
        )
    })
}

/// A reload Studio reported, applied or not.
fn is_reload(event: &Value) -> bool {
    matches!(event["kind"].as_str(), Some("reloaded" | "reload_failed"))
}

/// The native preview is a process, with no page to open a socket; the step
/// says something only in the browser runner.
#[then(regex = r#"^the preview has opened no socket$"#)]
fn preview_opened_no_socket(_w: &mut StudioWorld) -> StepResult {
    Ok(())
}

#[then(regex = r#"^the preview shows "([^"]*)"$"#)]
fn preview_shows(w: &mut StudioWorld, text: String) -> StepResult {
    // Read first: what a burst of writes left out is reloaded before the
    // events answer, so the outline is read after every reload they name.
    let events = w.preview_events()?;
    let outline = w.preview_outline()?;
    let (reloads, lines) = StudioWorld::reloads(&events);
    w.reloads_read = reloads;
    outline
        .contains(&format!("\"{text}\""))
        .then_some(())
        .ok_or_else(|| {
            format!("the preview shows:\n{outline}\nafter these events of Studio's:\n{lines}")
        })
}

// What a write is waited on by: the reload Studio reports for it, which it
// asks of the preview before the write's answer. Not a time.
#[then(regex = r"^Studio has reported the preview reloaded since it was read$")]
fn reloaded_since_read(w: &mut StudioWorld) -> StepResult {
    let events = w.preview_events()?;
    let (reloads, lines) = StudioWorld::reloads(&events);
    let read = w.reloads_read;
    let last = events.iter().rev().find(|e| is_reload(e));
    match last {
        Some(event) if reloads > read && event["kind"] == "reloaded" => Ok(()),
        Some(event) if reloads > read => Err(format!(
            "the last reload Studio reported failed: {event}\nevents:\n{lines}"
        )),
        _ => Err(format!(
            "no reload since the preview was read ({read} then, {reloads} now; the last at \
             generation {}); events:\n{lines}",
            last.and_then(|e| e["generation"].as_u64())
                .map_or_else(|| "none".to_owned(), |g| g.to_string())
        )),
    }
}

/// A file written outside Studio reaches the preview through the preview's
/// own watch, which runs after the write returns, so the outline is read
/// again until the deadline.
#[then(regex = r#"^the preview shows "([^"]*)" within (\d+) seconds$"#)]
fn preview_shows_within(w: &mut StudioWorld, text: String, seconds: u64) -> StepResult {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(seconds);
    loop {
        let outline = w.preview_outline()?;
        if outline.contains(&format!("\"{text}\"")) {
            return Ok(());
        }
        if std::time::Instant::now() >= deadline {
            return Err(format!(
                "after {seconds} seconds the preview shows:\n{outline}"
            ));
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

#[then(regex = r#"^the answer has a PNG picture at most (\d+) pixels on its longest side$"#)]
fn png_picture(w: &mut StudioWorld, side: u32) -> StepResult {
    w.answer()?;
    let [image] = w.images.as_slice() else {
        return Err(format!("{} pictures", w.images.len()));
    };
    if image.mime != "image/png" {
        return Err(format!("a picture of type {}", image.mime));
    }
    let (width, height) = png_size(&image.data).ok_or("the picture is not a PNG")?;
    (width.max(height) <= side && width > 0 && height > 0)
        .then_some(())
        .ok_or_else(|| format!("the picture is {width}x{height}"))
}

#[then(regex = r#"^the answer's picture has (some|no) (red|green)$"#)]
fn picture_colour(w: &mut StudioWorld, some: String, colour: String) -> StepResult {
    w.answer()?;
    let [image] = w.images.as_slice() else {
        return Err(format!("{} pictures", w.images.len()));
    };
    let mut reader = png::Decoder::new(std::io::Cursor::new(&image.data))
        .read_info()
        .map_err(|e| e.to_string())?;
    let mut pixels = vec![0; reader.output_buffer_size().ok_or("too large")?];
    let info = reader.next_frame(&mut pixels).map_err(|e| e.to_string())?;
    let (at, others) = if colour == "red" {
        (0, [1, 2])
    } else {
        (1, [0, 2])
    };
    // Lighting shades a colour, so what counts is one channel well above the
    // others, not any exact value.
    let found = pixels[..info.buffer_size()]
        .chunks_exact(info.color_type.samples())
        .filter(|p| others.iter().all(|&o| p[at] as i32 > p[o] as i32 + 24))
        .count();
    ((found > 0) == (some == "some"))
        .then_some(())
        .ok_or_else(|| format!("{found} pixels of {colour}"))
}

/// A colour the preview drew, as near as rounding and blending leave it: a
/// palette role is drawn as one flat colour, so a fill or a glyph's inside
/// has it to within a few levels a channel.
#[then(regex = r##"^the answer's picture has (some|no) pixels of "#([0-9a-fA-F]{6})"$"##)]
fn picture_pixels_of(w: &mut StudioWorld, some: String, hex: String) -> StepResult {
    w.answer()?;
    let [image] = w.images.as_slice() else {
        return Err(format!("{} pictures", w.images.len()));
    };
    let want = u32::from_str_radix(&hex, 16).map_err(|e| e.to_string())?;
    let want = [(want >> 16) as u8, (want >> 8) as u8, want as u8];
    let mut reader = png::Decoder::new(std::io::Cursor::new(&image.data))
        .read_info()
        .map_err(|e| e.to_string())?;
    let mut pixels = vec![0; reader.output_buffer_size().ok_or("too large")?];
    let info = reader.next_frame(&mut pixels).map_err(|e| e.to_string())?;
    let found = pixels[..info.buffer_size()]
        .chunks_exact(info.color_type.samples())
        .filter(|p| (0..3).all(|c| p[c].abs_diff(want[c]) <= 4))
        .count();
    ((found > 0) == (some == "some"))
        .then_some(())
        .ok_or_else(|| format!("{found} pixels of #{hex}"))
}

/// Width and height from a PNG's header chunk, which comes first.
fn png_size(data: &[u8]) -> Option<(u32, u32)> {
    const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
    if !data.starts_with(SIGNATURE) || data.get(12..16)? != b"IHDR" {
        return None;
    }
    let word = |at: usize| Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?));
    Some((word(16)?, word(20)?))
}

/// Serves agents as a running Studio does, keeping the endpoint or the
/// error it answered instead.
fn start_serving(w: &mut StudioWorld, caps: &str) -> Result<Result<(), String>, String> {
    let caps = CapSet::parse_list(caps).map_err(|e| e.to_string())?;
    let studio = Studio::open(w.dir.path()).map_err(|e| e.to_string())?;
    let server = Arc::new(StudioServer::new(studio));
    Ok(
        match endpoint::serve_agents(&server, caps, &w.endpoint_state()) {
            Ok(http) => {
                w.endpoint = Some(http);
                Ok(())
            }
            Err(e) => Err(e.to_string()),
        },
    )
}

#[given(regex = r#"^Studio serves agents with the capabilities "([^"]*)"$"#)]
fn serves_agents(w: &mut StudioWorld, caps: String) -> StepResult {
    start_serving(w, &caps)?
}

#[given("the directory for the endpoint's token can be entered by others")]
fn token_dir_open(w: &mut StudioWorld) -> StepResult {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = w.endpoint_state();
    std::fs::create_dir(&dir).map_err(|e| e.to_string())?;
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755))
        .map_err(|e| e.to_string())
}

#[when(regex = r#"^Studio starts serving agents with the capabilities "([^"]*)"$"#)]
fn starts_serving(w: &mut StudioWorld, caps: String) -> StepResult {
    w.not_served = start_serving(w, &caps)?.err();
    Ok(())
}

#[then(regex = r#"^Studio cannot serve agents, saying "([^"]+)"$"#)]
fn cannot_serve(w: &mut StudioWorld, said: String) -> StepResult {
    if w.endpoint.is_some() {
        return Err("it serves agents".to_owned());
    }
    let why = w.not_served.as_deref().ok_or("no error was answered")?;
    why.contains(&said)
        .then_some(())
        .ok_or_else(|| format!("it said: {why}"))
}

#[then("no token file is written")]
fn no_token_file(w: &mut StudioWorld) -> StepResult {
    let path = w.endpoint_state().join(endpoint::TOKEN_FILE);
    (!path.exists())
        .then_some(())
        .ok_or_else(|| format!("{} exists", path.display()))
}

#[when(
    regex = r#"^a client calls the tool "([^"]+)" on the endpoint( with the token| with another token)?(?: and the (Origin|Host) "([^"]+)")?$"#
)]
fn client_calls(
    w: &mut StudioWorld,
    tool: String,
    token: String,
    header: String,
    value: String,
) -> StepResult {
    use std::io::{Read as _, Write as _};
    let http = w.endpoint.as_ref().ok_or("nothing serves agents")?;
    let addr = http.addr().ok_or("the endpoint has no address")?;
    let mut head = vec![
        "POST /mcp HTTP/1.1".to_owned(),
        "Connection: close".to_owned(),
        "Accept: application/json, text/event-stream".to_owned(),
        "Content-Type: application/json".to_owned(),
    ];
    head.push(if header == "Host" {
        format!("Host: {value}")
    } else {
        format!("Host: {addr}")
    });
    if header == "Origin" {
        head.push(format!("Origin: {value}"));
    }
    match token.trim() {
        "with the token" => head.push(format!("Authorization: Bearer {}", http.token().as_str())),
        "with another token" => head.push(format!("Authorization: Bearer {}", "0".repeat(64))),
        _ => {}
    }
    let body = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": { "name": tool, "arguments": {} },
    })
    .to_string();
    head.push(format!("Content-Length: {}", body.len()));
    let request = format!("{}\r\n\r\n{body}", head.join("\r\n"));
    let mut stream = std::net::TcpStream::connect(addr).map_err(|e| e.to_string())?;
    stream
        .write_all(request.as_bytes())
        .map_err(|e| e.to_string())?;
    let mut answer = String::new();
    stream
        .read_to_string(&mut answer)
        .map_err(|e| e.to_string())?;
    let (head, body) = answer
        .split_once("\r\n\r\n")
        .ok_or_else(|| format!("no HTTP answer: {answer}"))?;
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| format!("no status in {head}"))?;
    w.reply = Some((status, body.to_owned()));
    Ok(())
}

/// The JSON in the endpoint's last answer, which may come chunked.
fn reply_json(w: &StudioWorld) -> Result<(u16, Value), String> {
    let (status, body) = w.reply.as_ref().ok_or("the endpoint was not called")?;
    let start = body.find('{').ok_or_else(|| format!("no JSON in {body}"))?;
    let end = body
        .rfind('}')
        .ok_or_else(|| format!("no JSON in {body}"))?;
    let value = serde_json::from_str(&body[start..=end]).map_err(|e| format!("{e}: {body}"))?;
    Ok((*status, value))
}

#[then("the endpoint answers it")]
fn endpoint_answers(w: &mut StudioWorld) -> StepResult {
    let (status, value) = reply_json(w)?;
    (status == 200 && value["result"]["isError"] != true)
        .then_some(())
        .ok_or_else(|| format!("{status}: {value}"))
}

#[then(regex = r#"^the endpoint refuses it with (\d+) "([a-z_]+)"$"#)]
fn endpoint_refuses(w: &mut StudioWorld, want: u16, code: String) -> StepResult {
    let (status, value) = reply_json(w)?;
    (status == want && value["error"]["code"] == code.as_str())
        .then_some(())
        .ok_or_else(|| format!("{status}: {value}"))
}

#[then(regex = r#"^the endpoint's tool refuses it with "([a-z_]+)"$"#)]
fn endpoint_tool_refuses(w: &mut StudioWorld, code: String) -> StepResult {
    let (status, value) = reply_json(w)?;
    (status == 200
        && value["result"]["isError"] == true
        && value["result"].to_string().contains(&code))
    .then_some(())
    .ok_or_else(|| format!("{status}: {value}"))
}

#[then("the endpoint listens on loopback only")]
fn on_loopback(w: &mut StudioWorld) -> StepResult {
    let http = w.endpoint.as_ref().ok_or("nothing serves agents")?;
    let addr = http.addr().ok_or("the endpoint has no address")?;
    addr.ip()
        .is_loopback()
        .then_some(())
        .ok_or_else(|| format!("it listens on {addr}"))
}

#[then("the token file can be read by its owner alone")]
fn token_file_private(w: &mut StudioWorld) -> StepResult {
    use std::os::unix::fs::PermissionsExt as _;
    let http = w.endpoint.as_ref().ok_or("nothing serves agents")?;
    let path = w.endpoint_state().join(endpoint::TOKEN_FILE);
    let meta = std::fs::metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let mode = meta.permissions().mode() & 0o777;
    (mode == 0o600 && text.contains(http.token().as_str()))
        .then_some(())
        .ok_or_else(|| format!("mode {mode:o}, or another token in it"))
}

/// The crate's directory as cargo names it to the running test: the shared
/// compile cache may hand a binary built in another clone of the
/// repository, whose `env!` path is that clone's.
fn manifest_dir() -> String {
    std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| env!("CARGO_MANIFEST_DIR").to_owned())
}

// ── Deck export assertions (PDF & PPTX) ──────────────────────────────────────

#[then(regex = r#"^the PDF "([^"]+)" has (\d+) pages?$"#)]
fn pdf_has_pages(w: &mut StudioWorld, path: String, expected: usize) -> StepResult {
    let bytes = std::fs::read(w.dir.path().join(&path)).map_err(|e| format!("{path}: {e}"))?;
    if !bytes.starts_with(b"%PDF-1.4\n") {
        return Err(format!("{path} does not start with %PDF-1.4"));
    }
    let tail = String::from_utf8_lossy(&bytes[bytes.len().saturating_sub(64)..]);
    if !tail.contains("%%EOF") {
        return Err(format!("{path} does not end with %%EOF"));
    }
    let text = String::from_utf8_lossy(&bytes);
    let count_marker = format!("/Count {expected}");
    if !text.contains(&count_marker) {
        return Err(format!(
            "{path}: missing `{count_marker}` in Pages dictionary"
        ));
    }
    let page_objs = text.matches("/Type /Page ").count() + text.matches("/Type /Page\n").count();
    if page_objs != expected {
        return Err(format!(
            "{path}: expected {expected} `/Type /Page` objects, found {page_objs}"
        ));
    }
    Ok(())
}

/// The image streams of a PDF's pages, in page order.
fn pdf_images<'a>(bytes: &'a [u8], path: &str) -> Result<Vec<&'a [u8]>, String> {
    let needle = b"/Subtype /Image";
    let mut streams: Vec<&[u8]> = Vec::new();
    let mut pos = 0;
    while let Some(rel) = bytes[pos..].windows(needle.len()).position(|w| w == needle) {
        let idx = pos + rel;
        let stream_tag = b"stream\n";
        let end_tag = b"\nendstream";
        let start = bytes[idx..]
            .windows(stream_tag.len())
            .position(|w| w == stream_tag)
            .ok_or_else(|| format!("{path}: image XObject missing stream"))?
            + idx
            + stream_tag.len();
        let end = bytes[start..]
            .windows(end_tag.len())
            .position(|w| w == end_tag)
            .ok_or_else(|| format!("{path}: image XObject missing endstream"))?
            + start;
        streams.push(&bytes[start..end]);
        pos = end + end_tag.len();
    }
    Ok(streams)
}

#[then(regex = r#"^the PDF "([^"]+)" pages differ visually$"#)]
fn pdf_pages_differ_visually(w: &mut StudioWorld, path: String) -> StepResult {
    let bytes = std::fs::read(w.dir.path().join(&path)).map_err(|e| format!("{path}: {e}"))?;
    let streams = pdf_images(&bytes, &path)?;
    if streams.len() < 2 {
        return Err(format!(
            "{path}: expected at least 2 image XObjects, found {}",
            streams.len()
        ));
    }
    if streams[0] == streams[1] {
        return Err(format!(
            "{path}: page 1 and page 2 rendered identical image bytes"
        ));
    }
    Ok(())
}

// The colour most of the page's pixels are, within a step or two of
// rounding: the screen's fill, not its edges.
#[then(regex = r##"^the PDF "([^"]+)" page (\d+) is mostly "#([0-9a-f]{6})"$"##)]
fn pdf_page_mostly(w: &mut StudioWorld, path: String, page: usize, hex: String) -> StepResult {
    use std::io::Read;
    let bytes = std::fs::read(w.dir.path().join(&path)).map_err(|e| format!("{path}: {e}"))?;
    let streams = pdf_images(&bytes, &path)?;
    let stream = page
        .checked_sub(1)
        .and_then(|at| streams.get(at))
        .ok_or_else(|| format!("{path}: no page {page} of {}", streams.len()))?;
    let mut rgb = Vec::new();
    flate2::read::ZlibDecoder::new(*stream)
        .read_to_end(&mut rgb)
        .map_err(|e| format!("{path}: page {page}'s image: {e}"))?;
    let mut counts: HashMap<[u8; 3], usize> = HashMap::new();
    for px in rgb.as_chunks::<3>().0 {
        *counts.entry(*px).or_default() += 1;
    }
    let (most, _) = counts
        .into_iter()
        .max_by_key(|&(colour, n)| (n, colour))
        .ok_or_else(|| format!("{path}: page {page} has no pixels"))?;
    let want = u32::from_str_radix(&hex, 16).map_err(|e| e.to_string())?;
    let want = [(want >> 16) as u8, (want >> 8) as u8, want as u8];
    if most.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 2) {
        Ok(())
    } else {
        Err(format!(
            "{path}: page {page} is mostly #{:02x}{:02x}{:02x}, not #{hex}",
            most[0], most[1], most[2]
        ))
    }
}

/// What page `page` of a PDF draws: its content stream, inflated. The
/// writer puts each page's stream after its image, as the only stream whose
/// dictionary starts with its filter.
fn pdf_page_stream(bytes: &[u8], path: &str, page: usize) -> Result<String, String> {
    use std::io::Read;
    let head = b"<< /Filter /FlateDecode /Length ";
    let mut at = 0;
    let mut seen = 0;
    while let Some(rel) = bytes[at..].windows(head.len()).position(|w| w == head) {
        let start = at + rel;
        let open = bytes[start..]
            .windows(7)
            .position(|w| w == b"stream\n")
            .ok_or_else(|| format!("{path}: a page's stream does not open"))?
            + start
            + 7;
        let end = bytes[open..]
            .windows(10)
            .position(|w| w == b"\nendstream")
            .ok_or_else(|| format!("{path}: a page's stream does not end"))?
            + open;
        seen += 1;
        if seen == page {
            let mut drawn = String::new();
            flate2::read::ZlibDecoder::new(&bytes[open..end])
                .read_to_string(&mut drawn)
                .map_err(|e| format!("{path}: page {page}'s stream: {e}"))?;
            return Ok(drawn);
        }
        at = end;
    }
    Err(format!("{path}: no page {page} of {seen}"))
}

#[then(regex = r#"^the PDF "([^"]+)" page (\d+) says "(.+)"$"#)]
fn pdf_page_says(w: &mut StudioWorld, path: String, page: usize, text: String) -> StepResult {
    let bytes = std::fs::read(w.dir.path().join(&path)).map_err(|e| format!("{path}: {e}"))?;
    let drawn = pdf_page_stream(&bytes, &path, page)?;
    // As a PDF literal writes it, after the step's own `\"`.
    let literal = text
        .replace("\\\"", "\"")
        .replace('\\', "\\\\")
        .replace('(', "\\(")
        .replace(')', "\\)");
    drawn
        .contains(&format!("({literal}) Tj"))
        .then_some(())
        .ok_or_else(|| format!("{path}: page {page} draws\n{drawn}"))
}

// The width the page draws its slide at: the image's matrix.
#[then(regex = r#"^the PDF "([^"]+)" page (\d+) draws its slide at most (\d+) pt wide$"#)]
fn pdf_page_slide_width(w: &mut StudioWorld, path: String, page: usize, most: f64) -> StepResult {
    let bytes = std::fs::read(w.dir.path().join(&path)).map_err(|e| format!("{path}: {e}"))?;
    let drawn = pdf_page_stream(&bytes, &path, page)?;
    let line = drawn
        .lines()
        .find(|l| l.ends_with("cm /Im1 Do Q"))
        .ok_or_else(|| format!("{path}: page {page} draws no slide\n{drawn}"))?;
    let width: f64 = line
        .split(' ')
        .nth(1)
        .and_then(|n| n.parse().ok())
        .ok_or_else(|| format!("{path}: page {page} draws its slide with {line:?}"))?;
    (width <= most)
        .then_some(())
        .ok_or_else(|| format!("{path}: page {page} draws its slide {width} pt wide"))
}

/// Where page `page` of a PDF puts its note annotation, as its `/Rect`
/// (left, bottom, right, top), or an error for a page without one.
fn pdf_page_note_rect(bytes: &[u8], path: &str, page: usize) -> Result<[f64; 4], String> {
    let text = String::from_utf8_lossy(bytes);
    let dict = text
        .split("/Type /Page /Parent")
        .nth(page)
        .and_then(|d| d.split("endobj").next())
        .ok_or_else(|| format!("{path}: no page {page}"))?;
    let id = dict
        .split_once("/Annots [")
        .and_then(|(_, rest)| rest.split_once(" 0 R]"))
        .map(|(id, _)| id)
        .ok_or_else(|| format!("{path}: page {page} has no note"))?;
    let rect = text
        .split_once(&format!("\n{id} 0 obj\n"))
        .and_then(|(_, body)| body.split("endobj").next())
        .and_then(|body| body.split_once("/Rect ["))
        .and_then(|(_, rest)| rest.split_once(']'))
        .map(|(rect, _)| rect)
        .ok_or_else(|| format!("{path}: page {page}'s note {id} has no /Rect"))?;
    let sides: Vec<f64> = rect.split(' ').filter_map(|n| n.parse().ok()).collect();
    sides
        .try_into()
        .map_err(|_| format!("{path}: page {page}'s note has /Rect [{rect}]"))
}

// The counter's text box, from Helvetica's own metrics: digits are 556/1000
// em wide, the space and the slash 278, the ascender 718 and the descender 207.
#[then(regex = r#"^the PDF "([^"]+)" page (\d+) keeps its counter clear of its note's icon$"#)]
fn pdf_counter_clear_of_note(w: &mut StudioWorld, path: String, page: usize) -> StepResult {
    let bytes = std::fs::read(w.dir.path().join(&path)).map_err(|e| format!("{path}: {e}"))?;
    let drawn = pdf_page_stream(&bytes, &path, page)?;
    let opens = format!("({page} / ");
    let line = drawn
        .lines()
        .find(|l| l.contains(&opens) && l.ends_with(") Tj ET"))
        .ok_or_else(|| format!("{path}: page {page} draws no counter\n{drawn}"))?;
    let said = || format!("{path}: page {page} draws its counter with {line:?}");
    let words: Vec<&str> = line.split(' ').collect();
    // The number that stands `back` words before the operator `op`.
    let before = |op: &str, back: usize| -> Option<f64> {
        let at = words.iter().position(|word| *word == op)?;
        words.get(at.checked_sub(back)?)?.parse().ok()
    };
    let size = before("Tf", 1).ok_or_else(said)?;
    let left = before("Td", 2).ok_or_else(said)?;
    let base = before("Td", 1).ok_or_else(said)?;
    let counter = line
        .split_once('(')
        .and_then(|(_, rest)| rest.split_once(')'))
        .map(|(text, _)| text)
        .ok_or_else(said)?;
    let em: f64 = counter
        .chars()
        .map(|c| if c.is_ascii_digit() { 0.556 } else { 0.278 })
        .sum();
    let right = left + em * size;
    let (bottom, top) = (base - 0.207 * size, base + 0.718 * size);
    let note = pdf_page_note_rect(&bytes, &path, page)?;
    let apart = right <= note[0] || left >= note[2] || top <= note[1] || bottom >= note[3];
    apart.then_some(()).ok_or_else(|| {
        format!(
            "{path}: page {page}'s counter {counter:?} is drawn in \
             [{left:.2} {bottom:.2} {right:.2} {top:.2}], under its note's icon {note:?}"
        )
    })
}

/// Minimal independent ZIP parser verifying local headers, CRC-32, and deflate
/// streams for PPTX deck tests.
fn read_zip_entries(bytes: &[u8]) -> Result<std::collections::BTreeMap<String, Vec<u8>>, String> {
    use std::io::Read;
    let mut entries = std::collections::BTreeMap::new();
    let mut i = 0usize;
    while i + 4 <= bytes.len() && &bytes[i..i + 4] == b"PK\x03\x04" {
        if i + 30 > bytes.len() {
            return Err("truncated ZIP local header".to_owned());
        }
        let method = u16::from_le_bytes([bytes[i + 8], bytes[i + 9]]);
        let expected_crc = u32::from_le_bytes(bytes[i + 14..i + 18].try_into().unwrap());
        let comp_len = u32::from_le_bytes(bytes[i + 18..i + 22].try_into().unwrap()) as usize;
        let uncomp_len = u32::from_le_bytes(bytes[i + 22..i + 26].try_into().unwrap()) as usize;
        let name_len = u16::from_le_bytes([bytes[i + 26], bytes[i + 27]]) as usize;
        let extra_len = u16::from_le_bytes([bytes[i + 28], bytes[i + 29]]) as usize;
        let name_start = i + 30;
        let data_start = name_start + name_len + extra_len;
        let data_end = data_start + comp_len;
        if data_end > bytes.len() {
            return Err("truncated ZIP entry data".to_owned());
        }
        let name = std::str::from_utf8(&bytes[name_start..name_start + name_len])
            .map_err(|e| format!("non-UTF8 ZIP name: {e}"))?
            .to_owned();
        let raw = &bytes[data_start..data_end];
        let data = match method {
            0 => raw.to_vec(),
            8 => {
                let mut dec = flate2::read::DeflateDecoder::new(raw);
                let mut out = Vec::with_capacity(uncomp_len);
                dec.read_to_end(&mut out)
                    .map_err(|e| format!("deflate error in {name}: {e}"))?;
                out
            }
            other => return Err(format!("unsupported ZIP method {other} in {name}")),
        };
        if data.len() != uncomp_len {
            return Err(format!(
                "{name}: expected {uncomp_len} bytes, inflated {}",
                data.len()
            ));
        }
        let actual_crc = crc32fast::hash(&data);
        if actual_crc != expected_crc {
            return Err(format!(
                "{name}: CRC mismatch (expected {expected_crc:#x}, got {actual_crc:#x})"
            ));
        }
        entries.insert(name, data);
        i = data_end;
    }
    if i + 4 > bytes.len() || &bytes[i..i + 4] != b"PK\x01\x02" {
        return Err("missing ZIP central directory".to_owned());
    }
    Ok(entries)
}

#[then(regex = r#"^the PPTX "([^"]+)" has (\d+) slides?$"#)]
fn pptx_has_slides(w: &mut StudioWorld, path: String, expected: usize) -> StepResult {
    let bytes = std::fs::read(w.dir.path().join(&path)).map_err(|e| format!("{path}: {e}"))?;
    let entries = read_zip_entries(&bytes).map_err(|e| format!("{path}: {e}"))?;
    for req in ["[Content_Types].xml", "_rels/.rels", "ppt/presentation.xml"] {
        if !entries.contains_key(req) {
            return Err(format!("{path}: missing required OOXML part `{req}`"));
        }
    }
    let slide_count = entries
        .keys()
        .filter(|k| k.starts_with("ppt/slides/slide") && k.ends_with(".xml"))
        .count();
    if slide_count != expected {
        return Err(format!(
            "{path}: expected {expected} slides, found {slide_count}"
        ));
    }
    for idx in 1..=expected {
        let img_key = format!("ppt/media/image{idx}.png");
        let img = entries
            .get(&img_key)
            .ok_or_else(|| format!("{path}: missing `{img_key}`"))?;
        if !img.starts_with(b"\x89PNG\r\n\x1a\n") {
            return Err(format!("{path}: `{img_key}` is not a PNG"));
        }
    }
    Ok(())
}

#[then(regex = r#"^the PPTX "([^"]+)" slide (\d+) notes contain "([^"]*)"$"#)]
fn pptx_slide_notes_contain(
    w: &mut StudioWorld,
    path: String,
    slide: usize,
    needle: String,
) -> StepResult {
    let bytes = std::fs::read(w.dir.path().join(&path)).map_err(|e| format!("{path}: {e}"))?;
    let entries = read_zip_entries(&bytes).map_err(|e| format!("{path}: {e}"))?;
    let key = format!("ppt/notesSlides/notesSlide{slide}.xml");
    let raw = entries
        .get(&key)
        .ok_or_else(|| format!("{path}: missing `{key}`"))?;
    let text = String::from_utf8_lossy(raw)
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&");
    if !text.contains(&needle) {
        return Err(format!(
            "{path}: `{key}` did not contain `{needle}`:\n{text}"
        ));
    }
    Ok(())
}

#[then(regex = r#"^the files "([^"]+)" and "([^"]+)" have identical bytes$"#)]
fn files_have_identical_bytes(w: &mut StudioWorld, a: String, b: String) -> StepResult {
    let bytes_a = std::fs::read(w.dir.path().join(&a)).map_err(|e| format!("{a}: {e}"))?;
    let bytes_b = std::fs::read(w.dir.path().join(&b)).map_err(|e| format!("{b}: {e}"))?;
    if bytes_a != bytes_b {
        return Err(format!(
            "`{a}` ({} bytes) and `{b}` ({} bytes) differ",
            bytes_a.len(),
            bytes_b.len()
        ));
    }
    Ok(())
}

fn main() {
    if let Some(project) = std::env::var_os(OTHER_STUDIO) {
        return other_studio(project.as_ref());
    }
    // What the scenarios see of a build's toolchain is the same on every
    // machine: NODE is a stand-in that is there and does not start, so no
    // build here runs and none turns on the host's node. The environment
    // is the process's own, so the runner starts itself again with it.
    let node = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("standin-node");
    if std::env::var_os("NODE").as_deref() != Some(node.as_os_str()) {
        std::fs::write(&node, "not run\n").expect("the stand-in node");
        let status = std::process::Command::new(std::env::current_exe().expect("this runner"))
            .args(std::env::args_os().skip(1))
            .env("NODE", &node)
            .status()
            .expect("this runner, again");
        std::process::exit(status.code().unwrap_or(1));
    }
    scenarios();
}

#[tokio::main]
async fn scenarios() {
    let features = format!("{}/../../features", manifest_dir());
    let input = std::env::var("STUDIO_FEATURES").unwrap_or(features);
    StudioWorld::cucumber()
        // A preview is a whole application in a process of its own.
        .max_concurrent_scenarios(8)
        .fail_on_skipped()
        // A window's scenarios run in studio_blocks, which drives the shell;
        // the browser's storage only in a browser's build (`web/features.mjs`).
        .filter_run_and_exit(input, |feature, _, scenario| {
            !feature
                .tags
                .iter()
                .chain(&scenario.tags)
                .any(|t| t == "ui" || t == "web")
        })
        .await;
}
