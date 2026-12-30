//! The talk with an external plugin in the open folder: what it is told and what it answers. There
//! is one for each plugin with panels, and its panels (`plugin_panel.rs`) show what is here.
//!
//! 1. A panel shows: the files of the plugin are read in the background and it gets the folder. Its
//!    answer has the content of the panel.
//! 2. The files change while a panel shows, or the user looks again: the folder once more.
//! 3. The user clicks on something that is for the plugin: an event.
//! 4. Any answer may ask its servers for something (#242). ted makes each request, and the plugin
//!    gets the response. This goes on while its panels are hidden, and ends with the folder.
//!
//! 5. The user runs a command (#244), maybe with no panel shown. If the plugin may see the open file
//!    (#245), it goes with the command, and any answer from then on can change it, unless its text
//!    has changed meanwhile.
//! 6. A panel asked for a look every so often (#247): a tick, only while it shows and the window is
//!    active.
//!
//! The messages go one at a time and in order, so an answer is never older than the one shown.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use ted_plugins::{
    ActiveFile, Answer, Folder, Item, Message, Notice, NoticeKind, PanelContent, PluginClient,
    PluginError, Request, Requests, Run,
};
use ted_tasks::{find_in_folder, find_program, forget_search_path, search_path};
use ted_workspace::{FolderWatcher, NamedFiles};
use telaio_editor::views::editor::{EditorEvent, EditorView};

use crate::state::launch::display_name;
use crate::state::plugin_edits;

/// How many rows of a long list are asked for at once.
pub(crate) const ROW_BLOCK: usize = 100;
/// How many blocks of a long list are kept.
const MAX_BLOCKS: usize = 60;
/// The shortest and the longest time between two looks of a panel, in seconds.
const MIN_TICK: u64 = 5;
const MAX_TICK: u64 = 24 * 60 * 60;
/// The biggest file a command gets, in bytes.
const MAX_FILE: usize = 16 * 1024 * 1024;
/// How long the files have to stay still before they are read again.
const CHANGES_PAUSE: Duration = Duration::from_millis(200);

/// `path` from the folder `root` and with `/`, as the plugins have it. `None` out of it.
pub(super) fn path_in(root: &Path, path: &Path) -> Option<String> {
    let parts = (path.strip_prefix(root).ok()?.iter()).map(|part| part.to_string_lossy());
    Some(parts.collect::<Vec<_>>().join("/"))
}

/// The `programs` that come with the folder `root`, and where: in the folders of `files` and the ones
/// above them. Blocking.
fn programs_in_folder(
    root: &Path,
    programs: &[String],
    files: &[(String, String)],
) -> Vec<(String, String)> {
    if programs.is_empty() {
        return Vec::new();
    }
    let mut dirs = BTreeSet::from([""]);
    for (path, _) in files {
        dirs.extend(path.match_indices('/').map(|(at, _)| &path[..at]));
    }
    let mut found = Vec::new();
    for program in programs {
        for dir in &dirs {
            // From the folder itself, so one over it does not count.
            let path = root.join(dir);
            let here = find_in_folder(program, root, &path)
                .is_some_and(|file| file.parent() == Some(path.as_path()));
            if here {
                found.push((program.clone(), dir.to_string()));
            }
        }
    }
    found
}

/// What came of a long list. Its blocks are the rows from their number by [`ROW_BLOCK`].
#[derive(Default)]
struct LongList {
    blocks: HashMap<usize, Rc<Vec<Item>>>,
    /// The ones that are not older than the panel.
    fresh: HashSet<usize>,
    /// The ones seen now.
    wanted: Range<usize>,
}

/// The panel that looks again by itself.
struct Ticker {
    every: Duration,
    /// When its time started.
    since: Instant,
    /// Waiting for it, while the panel shows and the window is active.
    waiting: Option<Task<()>>,
}

/// What a plugin asks of the window.
pub(crate) enum SessionEvent {
    Notice(Notice),
    /// Show this panel of the plugin.
    ShowPanel(String),
    /// Run this, for the panel or the command `from`.
    Run {
        from: String,
        run: Run,
    },
}

impl EventEmitter<SessionEvent> for PluginSession {}

pub(crate) struct PluginSession {
    plugin: PluginClient,
    /// `None` with a file alone: only its commands are used then.
    root: Option<PathBuf>,
    excludes: Vec<String>,
    /// The panels that show now.
    shown: Vec<String>,
    /// The ones with buttons in the gutter of an open file, shown or not (#252).
    gutter: Vec<String>,
    /// The open files looked for because the plugin did not have them.
    looked: HashSet<String>,
    /// What each panel shows, by its id.
    contents: HashMap<String, Rc<PanelContent>>,
    long: HashMap<String, LongList>,
    /// How many events have been queued, sent, and answered with the panels.
    queued_events: u64,
    sent_events: u64,
    answered_events: u64,
    /// Why the last message has no answer.
    problem: Option<PluginError>,
    /// The keyring has not said the secrets of the plugin yet: nothing is sent.
    waits_secrets: bool,
    /// What the plugin keeps for the folder, read with its files.
    data: ted_plugins::Values,
    /// What the plugin knows of the folder, and where it came from.
    folder: Option<(NamedFiles, Arc<Folder>)>,
    /// The one of the last answer: what the panels show is of its files.
    answered_folder: Option<Arc<Folder>>,
    /// What came from its servers is old, until the plugin is told.
    old: bool,
    /// Reading the files. A new one drops the one before.
    loading: Option<Task<()>>,
    /// The watcher of the folders with files of the plugin, while a panel shows.
    watching: Option<(FolderWatcher, Task<()>)>,
    /// The messages not sent yet.
    queue: VecDeque<Message>,
    /// Whether a message is being answered.
    busy: bool,
    /// One more each time the plugin starts again: the answers of the one before do not count.
    start: u32,
    requests: Requests,
    /// The ones being made, by their id.
    fetching: HashMap<String, Task<()>>,
    /// The commands that wait for the plugin to know the folder.
    commands: Vec<Message>,
    /// The editor of the last command and the version of the text the plugin has.
    editor: Option<(WeakEntity<EditorView>, u64)>,
    /// Whether the user is in this window.
    active: bool,
    tickers: HashMap<String, Ticker>,
}

impl PluginSession {
    pub fn new(
        plugin: PluginClient,
        root: Option<PathBuf>,
        excludes: Vec<String>,
        active: bool,
        waits_secrets: bool,
    ) -> Self {
        Self {
            plugin,
            root,
            excludes,
            shown: Vec::new(),
            gutter: Vec::new(),
            looked: HashSet::new(),
            contents: HashMap::new(),
            long: HashMap::new(),
            queued_events: 0,
            sent_events: 0,
            answered_events: 0,
            problem: None,
            waits_secrets,
            data: ted_plugins::Values::new(),
            folder: None,
            answered_folder: None,
            old: true,
            loading: None,
            watching: None,
            queue: VecDeque::new(),
            busy: false,
            start: 0,
            requests: Requests::default(),
            fetching: HashMap::new(),
            commands: Vec::new(),
            editor: None,
            active,
            tickers: HashMap::new(),
        }
    }

    pub fn root(&self) -> Option<&PathBuf> {
        self.root.as_ref()
    }

    /// What `panel` shows, or why nothing. `None` until the plugin says.
    pub fn content(&self, panel: &str) -> Option<Result<&Rc<PanelContent>, &PluginError>> {
        match &self.problem {
            Some(problem) => Some(Err(problem)),
            None => self.contents.get(panel).map(Ok),
        }
    }

    /// `panel` shows now: looks for the files in the whole folder. What it had stays meanwhile.
    pub fn show(&mut self, panel: &str, cx: &mut Context<Self>) {
        if !self.shown.iter().any(|shown| shown == panel) {
            self.shown.push(panel.to_string());
            if self.folder.is_some() {
                // It may have changed while it was hidden.
                self.tell(Message::Show, cx);
            }
        }
        self.load(None, cx);
        self.wait_ticks(cx);
    }

    /// `panel` does not show any more. With none, nothing is watched.
    pub fn hide(&mut self, panel: &str, cx: &mut Context<Self>) {
        self.shown.retain(|shown| shown != panel);
        self.rest();
        self.wait_ticks(cx);
    }

    /// Whether `panel` has buttons in the gutter of an open file: it is made then as if it showed.
    pub fn set_gutter(&mut self, panel: &str, wanted: bool, cx: &mut Context<Self>) {
        if self.gutter.iter().any(|other| other == panel) == wanted {
            return;
        }
        if !wanted {
            self.gutter.retain(|other| other != panel);
            return self.rest();
        }
        let made = self.is_made(panel);
        self.gutter.push(panel.to_string());
        if made {
            return;
        }
        if self.folder.is_some() {
            self.tell(Message::Show, cx);
        }
        self.load(None, cx);
    }

    /// These files are open: looks for them, once each, if the plugin does not have them. One may
    /// be in a folder that is new.
    pub fn look_for(&mut self, paths: &[&String], cx: &mut Context<Self>) {
        // The first look finds them all.
        let Some((_, folder)) = &self.folder else {
            return;
        };
        let new: Vec<_> = (paths.iter())
            .filter(|path| !self.looked.contains(**path))
            .filter(|path| !folder.files.iter().any(|(other, _)| other == **path))
            .map(|path| path.to_string())
            .collect();
        if !new.is_empty() {
            self.looked.extend(new);
            self.load(None, cx);
        }
    }

    /// The panels the plugin is asked for: the ones shown, and the ones of the gutter.
    fn made(&self) -> Vec<String> {
        let mut panels = self.shown.clone();
        panels.extend(
            (self.gutter.iter())
                .filter(|panel| !self.shown.contains(panel))
                .cloned(),
        );
        panels
    }

    fn is_made(&self, panel: &str) -> bool {
        self.shown
            .iter()
            .chain(&self.gutter)
            .any(|other| other == panel)
    }

    /// Whether nobody sees what the plugin answers.
    fn is_idle(&self) -> bool {
        self.shown.is_empty() && self.gutter.is_empty()
    }

    /// Stops looking at the files if no panel needs them.
    fn rest(&mut self) {
        if self.is_idle() {
            if self.commands.is_empty() {
                self.loading = None;
            }
            self.watching = None;
        }
    }

    /// The text the plugin had of the file `path` when it made what the panels show.
    pub fn known_text(&self, path: &str) -> Option<&str> {
        let folder = self.answered_folder.as_ref()?;
        (folder.files.iter())
            .find(|(other, _)| other == path)
            .map(|(_, text)| text.as_str())
    }

    /// The user comes to this window, or goes.
    pub fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        self.active = active;
        self.wait_ticks(cx);
    }

    /// Makes the panels that ask for it look again by themselves, the ones shown in a window with
    /// the user. The others wait for nothing.
    fn wait_ticks(&mut self, cx: &mut Context<Self>) {
        for (panel, ticker) in &mut self.tickers {
            if !self.active || !self.shown.contains(panel) {
                ticker.waiting = None;
                continue;
            }
            if ticker.waiting.is_some() {
                continue;
            }
            let left = ticker.every.saturating_sub(ticker.since.elapsed());
            let panel = panel.clone();
            ticker.waiting = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(left).await;
                let _ = this.update(cx, |session, cx| session.tick(panel, cx));
            }));
        }
    }

    fn tick(&mut self, panel: String, cx: &mut Context<Self>) {
        if let Some(ticker) = self.tickers.get_mut(&panel) {
            ticker.since = Instant::now();
            // This task: it ends here by itself.
            if let Some(task) = ticker.waiting.take() {
                task.detach();
            }
        }
        self.requests.restart();
        // One that takes longer than its time has no more of them waiting.
        let queued = |message: &Message| matches!(message, Message::Tick { panel: other } if *other == panel);
        if !self.queue.iter().any(queued) {
            self.tell(Message::Tick { panel }, cx);
        }
        self.wait_ticks(cx);
    }

    /// The user ran the command `id`, with the text of `editor` if the plugin may see it.
    pub fn command(
        &mut self,
        id: String,
        value: String,
        editor: Option<&Entity<EditorView>>,
        cx: &mut Context<Self>,
    ) {
        if self.problem.is_some() {
            self.start_again();
        }
        self.requests.restart();
        let editor = editor.filter(|_| self.plugin.permissions.editor.is_some());
        let Some(editor) = editor else {
            self.editor = None;
            return self.run_command(id, value, None, cx);
        };
        let state = &editor.read(cx).state;
        if state.buffer.len() > MAX_FILE {
            let text = t!("plugins.notice.too_big", name = self.plugin.name).into_owned();
            return self.notify(NoticeKind::Error, text, cx);
        }
        self.editor = Some((editor.downgrade(), state.buffer.version()));
        let path = state.path.as_deref().unwrap_or(Path::new(""));
        let inside = (self.root.as_deref()).and_then(|root| path_in(root, path));
        let mut file = ActiveFile {
            path: inside.unwrap_or_else(|| {
                (path.file_name())
                    .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
            }),
            language: state.syntax.language.name().to_string(),
            cursor: state.selection().head,
            selections: (state.selections().iter())
                .map(|selection| selection.range())
                .collect(),
            text: String::new(),
        };
        file.selections
            .sort_by_key(|range| (range.start, range.end));
        let rope = state.buffer.rope().clone();
        cx.spawn(async move |this, cx| {
            let text = cx.background_spawn(async move { rope.to_string() }).await;
            let _ = this.update(cx, |session, cx| {
                file.text = text;
                session.run_command(id, value, Some(Box::new(file)), cx);
            });
        })
        .detach();
    }

    /// The settings are these now. The first time they come with the secrets of the keyring, and
    /// the plugin starts with them.
    pub fn set_settings(&mut self, values: BTreeMap<String, String>, cx: &mut Context<Self>) {
        self.plugin.set_settings(values.clone());
        let is_first = std::mem::take(&mut self.waits_secrets);
        if self.problem.is_some() {
            return self.refresh(cx);
        }
        if is_first || self.folder.is_none() {
            // It may have started for a file of its languages. The next message starts it.
            self.plugin.restart();
            return self.work(cx);
        }
        // Only the last ones matter.
        self.queue
            .retain(|message| !matches!(message, Message::Settings { .. }));
        self.requests.restart();
        self.tell(Message::Settings { values }, cx);
    }

    /// Whether the plugin stopped.
    pub fn has_stopped(&self) -> bool {
        matches!(self.problem, Some(PluginError::Stopped(_)))
    }

    fn run_command(
        &mut self,
        id: String,
        value: String,
        file: Option<Box<ActiveFile>>,
        cx: &mut Context<Self>,
    ) {
        let command = Message::Command { id, value, file };
        // With no panel shown nobody has looked at the files.
        let old = self.is_idle() && !self.plugin.permissions.read.is_empty();
        if self.folder.is_some() && !old {
            return self.tell(command, cx);
        }
        self.commands.push(command);
        self.load(None, cx);
    }

    fn notify(&self, kind: NoticeKind, text: String, cx: &mut Context<Self>) {
        cx.emit(SessionEvent::Notice(Notice { text, kind }));
    }

    /// Makes the changes of the plugin in the file of the last command, as one step to undo.
    fn edit(&mut self, edits: Vec<ted_plugins::TextEdit>, cx: &mut Context<Self>) {
        // Its places are the ones of the text before, so the next answer cannot change it again.
        let done = self.editor.take().is_some_and(|(editor, version)| {
            let change = |editor: &mut EditorView, cx: &mut Context<EditorView>| {
                let state = &mut editor.state;
                if state.buffer.version() != version || !plugin_edits::apply(state, edits) {
                    return false;
                }
                cx.emit(EditorEvent::Changed);
                cx.notify();
                true
            };
            editor.update(cx, change).unwrap_or(false)
        });
        if !done {
            let text = t!("plugins.notice.not_written", name = self.plugin.name).into_owned();
            self.notify(NoticeKind::Error, text, cx);
        }
    }

    /// The refresh button: also looks for the programs again, and starts a plugin that failed.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        forget_search_path();
        if self.problem.is_some() {
            self.start_again();
        }
        self.old = true;
        self.load(None, cx);
        cx.notify();
    }

    /// Starts the plugin again after a problem. It has to be told the folder.
    fn start_again(&mut self) {
        self.problem = None;
        self.plugin.restart();
        self.start += 1;
        self.contents.clear();
        self.long.clear();
        self.sent_events = self.queued_events;
        self.answered_events = self.queued_events;
        self.folder = None;
        self.answered_folder = None;
        self.old = true;
        // Of the one before.
        self.queue.clear();
        self.requests = Requests::default();
        self.fetching.clear();
        self.tickers.clear();
        self.editor = None;
    }

    /// The user clicked on something of `panel` that is for the plugin, or changed a control.
    /// `values` is what its controls have. Returns the number of the event.
    pub fn event(
        &mut self,
        panel: &str,
        id: String,
        value: String,
        values: BTreeMap<String, String>,
        cx: &mut Context<Self>,
    ) -> u64 {
        self.requests.restart();
        self.queued_events += 1;
        let event = Message::Event {
            panel: panel.to_string(),
            id,
            value,
            values,
        };
        self.tell(event, cx);
        self.queued_events
    }

    /// The number of the last event that the panels know of.
    pub fn answered_events(&self) -> u64 {
        self.answered_events
    }

    /// The rows of the block `block` of the long list of `panel`, if they have come.
    pub fn block(&self, panel: &str, block: usize) -> Option<&Rc<Vec<Item>>> {
        self.long.get(panel)?.blocks.get(&block)
    }

    /// The blocks `blocks` of the long list of `panel` are seen now: asks for the ones that have
    /// not come. The ones asked for before and not sent yet are forgotten, so going fast through
    /// the list does not ask for all of it.
    pub fn want_rows(&mut self, panel: &str, blocks: Range<usize>, cx: &mut Context<Self>) {
        let list = self.long.entry(panel.to_string()).or_default();
        if list.wanted == blocks && blocks.clone().all(|block| list.fresh.contains(&block)) {
            return;
        }
        if blocks
            .clone()
            .any(|block| !list.blocks.contains_key(&block))
        {
            self.requests.restart();
        }
        list.wanted = blocks;
        self.work(cx);
    }

    /// The next message: the rows wait for everything else.
    fn next_message(&mut self) -> Option<Message> {
        if let Some(message) = self.queue.pop_front() {
            if matches!(message, Message::Event { .. }) {
                self.sent_events += 1;
            }
            return Some(message);
        }
        for panel in &self.shown {
            let Some(list) = self.long.get_mut(panel) else {
                continue;
            };
            let missing = list
                .wanted
                .clone()
                .find(|block| !list.fresh.contains(block));
            if let Some(block) = missing {
                list.fresh.insert(block);
                let start = block * ROW_BLOCK;
                return Some(Message::Rows {
                    panel: panel.clone(),
                    range: start..start + ROW_BLOCK,
                });
            }
        }
        None
    }

    /// Reads the files, `known` or found again, and tells the plugin if anything has changed.
    fn load(&mut self, known: Option<NamedFiles>, cx: &mut Context<Self>) {
        let permissions = self.plugin.permissions.clone();
        let (root, excludes) = (self.root.clone(), self.excludes.clone());
        let plugin = self.plugin.clone();
        let wait = known.is_some();
        let language = rust_i18n::locale().to_string();
        self.loading = Some(cx.spawn(async move |this, cx| {
            if wait {
                cx.background_executor().timer(CHANGES_PAUSE).await;
            }
            let load = cx.background_spawn(async move {
                let data = plugin.folder_data(root.as_deref());
                // Without a folder there are no files to look for.
                let names = match root {
                    Some(_) => permissions.read.as_slice(),
                    None => &[],
                };
                let dir = root.clone().unwrap_or_default();
                let files = known.unwrap_or_else(|| NamedFiles::find(&dir, &excludes, names));
                let programs = match permissions.run.is_empty() {
                    true => Vec::new(),
                    false => {
                        let path = search_path();
                        (permissions.run.iter())
                            .filter(|program| find_program(program, &path).is_some())
                            .cloned()
                            .collect()
                    }
                };
                let texts = files.read();
                let folder = Folder {
                    name: root.as_deref().map_or_else(String::new, display_name),
                    language,
                    programs,
                    folder_programs: programs_in_folder(&dir, &permissions.run_in_folder, &texts),
                    files: texts,
                };
                (files, folder, data)
            });
            let (files, folder, data) = load.await;
            let _ = this.update(cx, |session, cx| {
                if !session.is_idle() {
                    session.watch(&files, cx);
                }
                session.data = data;
                session.loaded(files, folder, cx);
            });
        }));
    }

    fn loaded(&mut self, files: NamedFiles, folder: Folder, cx: &mut Context<Self>) {
        let same = (self.folder.as_ref()).is_some_and(|(_, last)| **last == folder);
        if !same || self.old {
            let folder = Arc::new(folder);
            self.folder = Some((files, folder.clone()));
            self.requests.restart();
            let refresh = std::mem::take(&mut self.old);
            let data = std::mem::take(&mut self.data);
            self.queue.push_back(Message::Folder {
                folder,
                data,
                refresh,
            });
        }
        self.queue.extend(self.commands.drain(..));
        self.work(cx);
    }

    /// Watches the folders of `files`, instead of the ones before.
    fn watch(&mut self, files: &NamedFiles, cx: &mut Context<Self>) {
        let same = (self.folder.as_ref()).is_some_and(|(last, _)| last == files);
        if same && self.watching.is_some() {
            return;
        }
        let (mut watcher, changes) = match FolderWatcher::new() {
            Ok(watcher) => watcher,
            Err(error) => {
                log::warn!("the panel is not live: {error}");
                return;
            }
        };
        for dir in files.dirs() {
            watcher.watch(&dir);
        }
        let files = files.clone();
        let follow = cx.spawn(async move |this, cx| {
            while changes.recv().await.is_ok() {
                let files = files.clone();
                if this
                    .update(cx, |session, cx| session.load(Some(files), cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        self.watching = Some((watcher, follow));
    }

    /// Sends `message` after the ones before.
    fn tell(&mut self, message: Message, cx: &mut Context<Self>) {
        self.queue.push_back(message);
        self.work(cx);
    }

    /// Sends the messages there are, one after another.
    fn work(&mut self, cx: &mut Context<Self>) {
        if self.waits_secrets || std::mem::replace(&mut self.busy, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                let next = this.update(cx, |session, _| {
                    let message = session.next_message();
                    session.busy = message.is_some();
                    let shown = session.made();
                    let root = session.root.clone();
                    message.map(|message| {
                        (message, shown, root, session.plugin.clone(), session.start)
                    })
                });
                // Also ends with the folder.
                let Ok(Some((message, shown, root, plugin, start))) = next else {
                    return;
                };
                let rows = match &message {
                    Message::Rows { panel, range } => {
                        Some((panel.clone(), range.start / ROW_BLOCK))
                    }
                    _ => None,
                };
                let from = match &message {
                    Message::Event { panel, .. } => panel.clone(),
                    Message::Command { id, .. } => id.clone(),
                    _ => String::new(),
                };
                let folder = match &message {
                    Message::Folder { folder, .. } => Some(folder.clone()),
                    _ => None,
                };
                let answer =
                    cx.background_spawn(
                        async move { plugin.tell(&message, &shown, root.as_deref()) },
                    );
                let answer = answer.await;
                let _ = this.update(cx, |session, cx| {
                    if session.start == start {
                        if folder.is_some() {
                            session.answered_folder = folder;
                        }
                        session.answered(answer, rows, from, cx);
                    }
                });
            }
        })
        .detach();
    }

    /// `asked` is the panel and the block of the rows asked for, if that was the message, and `from`
    /// the panel or the command the user used.
    fn answered(
        &mut self,
        answer: Result<Answer, PluginError>,
        asked: Option<(String, usize)>,
        from: String,
        cx: &mut Context<Self>,
    ) {
        match answer {
            Ok(Answer {
                panels,
                rows,
                requests,
                edits,
                notice,
                show,
                run,
                // Written already.
                store: _,
                store_folder: _,
            }) => {
                self.problem = None;
                if !edits.is_empty() {
                    self.edit(edits, cx);
                }
                if let Some(notice) = notice.filter(|notice| !notice.text.is_empty()) {
                    cx.emit(SessionEvent::Notice(notice));
                }
                if let Some(panel) = show {
                    cx.emit(SessionEvent::ShowPanel(panel));
                }
                if let Some(run) = run {
                    cx.emit(SessionEvent::Run { from, run });
                }
                if let Some((panel, block)) = asked {
                    self.rows_came(&panel, block, rows);
                }
                self.answered_events = self.sent_events;
                for (panel, content) in panels {
                    match content.total {
                        // Its rows may be others. The ones seen now are asked for again.
                        Some(_) => {
                            let list = self.long.entry(panel.clone()).or_default();
                            list.fresh.clear();
                        }
                        None => {
                            self.long.remove(&panel);
                        }
                    }
                    self.set_ticker(&panel, content.every);
                    self.contents.insert(panel, Rc::new(content));
                }
                self.wait_ticks(cx);
                if self.requests.add(requests) {
                    self.fetch(cx);
                } else {
                    let problem = "it never stops making requests".into();
                    self.fail(PluginError::Answer(problem), cx);
                }
            }
            Err(problem) => self.fail(problem, cx),
        }
        cx.notify();
    }

    /// The panels say why. Without one, the status bar does.
    fn fail(&mut self, problem: PluginError, cx: &mut Context<Self>) {
        self.tickers.clear();
        if self.shown.is_empty() {
            let text = match self.plugin.dev {
                true => problem.to_string().replace('\n', " "),
                false => t!("plugins.panel.stopped", name = self.plugin.name).into_owned(),
            };
            self.notify(NoticeKind::Error, text, cx);
        }
        self.problem = Some(problem);
    }

    /// `panel` asks to look again every so many seconds, or not to.
    fn set_ticker(&mut self, panel: &str, every: Option<u64>) {
        let Some(every) = every else {
            self.tickers.remove(panel);
            return;
        };
        let every = Duration::from_secs(every.clamp(MIN_TICK, MAX_TICK));
        if self.tickers.get(panel).map(|ticker| ticker.every) != Some(every) {
            let ticker = Ticker {
                every,
                since: Instant::now(),
                waiting: None,
            };
            self.tickers.insert(panel.to_string(), ticker);
        }
    }

    fn rows_came(&mut self, panel: &str, block: usize, mut rows: Vec<Item>) {
        let Some(list) = self.long.get_mut(panel) else {
            return;
        };
        rows.truncate(ROW_BLOCK);
        list.blocks.insert(block, Rc::new(rows));
        while list.blocks.len() > MAX_BLOCKS {
            let far = |block: &usize| block.abs_diff(list.wanted.start);
            let Some(block) = list.blocks.keys().copied().max_by_key(far) else {
                break;
            };
            list.blocks.remove(&block);
            list.fresh.remove(&block);
        }
    }

    /// Makes the requests that can start now.
    fn fetch(&mut self, cx: &mut Context<Self>) {
        while let Some(request) = self.requests.start_next() {
            let Request { id, .. } = request.clone();
            let response = self.plugin.send(request);
            let name = id.clone();
            let task = cx.spawn(async move |this, cx| {
                let Ok(response) = response.recv().await else {
                    return;
                };
                let _ = this.update(cx, |session, cx| {
                    // This task: it ends here by itself.
                    if let Some(task) = session.fetching.remove(&id) {
                        task.detach();
                    }
                    session.requests.finished(&id);
                    session.tell(Message::Response { id, response }, cx);
                    session.fetch(cx);
                });
            });
            self.fetching.insert(name, task);
        }
    }
}
