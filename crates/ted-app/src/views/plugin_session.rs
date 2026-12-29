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
//! The messages go one at a time and in order, so an answer is never older than the one shown.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::*;
use ted_plugins::{
    Answer, Folder, Item, Message, PanelContent, PluginClient, PluginError, Request, Requests,
};
use ted_tasks::{find_program, forget_search_path, search_path};
use ted_workspace::{FolderWatcher, NamedFiles};

use crate::state::launch::display_name;

/// How many rows of a long list are asked for at once.
pub(crate) const ROW_BLOCK: usize = 100;
/// How many blocks of a long list are kept.
const MAX_BLOCKS: usize = 60;
/// How long the files have to stay still before they are read again.
const CHANGES_PAUSE: Duration = Duration::from_millis(200);

/// What came of a long list. Its blocks are the rows from their number by [`ROW_BLOCK`].
#[derive(Default)]
struct LongList {
    blocks: HashMap<usize, Rc<Vec<Item>>>,
    /// The ones that are not older than the panel.
    fresh: HashSet<usize>,
    /// The ones seen now.
    wanted: Range<usize>,
}

pub(crate) struct PluginSession {
    plugin: PluginClient,
    root: PathBuf,
    excludes: Vec<String>,
    /// The panels that show now.
    shown: Vec<String>,
    /// What each panel shows, by its id.
    contents: HashMap<String, Rc<PanelContent>>,
    long: HashMap<String, LongList>,
    /// How many events have been queued, sent, and answered with the panels.
    queued_events: u64,
    sent_events: u64,
    answered_events: u64,
    /// Why the last message has no answer.
    problem: Option<PluginError>,
    /// What the plugin knows of the folder, and where it came from.
    folder: Option<(NamedFiles, Arc<Folder>)>,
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
}

impl PluginSession {
    pub fn new(plugin: PluginClient, root: PathBuf, excludes: Vec<String>) -> Self {
        Self {
            plugin,
            root,
            excludes,
            shown: Vec::new(),
            contents: HashMap::new(),
            long: HashMap::new(),
            queued_events: 0,
            sent_events: 0,
            answered_events: 0,
            problem: None,
            folder: None,
            old: true,
            loading: None,
            watching: None,
            queue: VecDeque::new(),
            busy: false,
            start: 0,
            requests: Requests::default(),
            fetching: HashMap::new(),
        }
    }

    pub fn root(&self) -> &PathBuf {
        &self.root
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
    }

    /// `panel` does not show any more. With none, nothing is watched.
    pub fn hide(&mut self, panel: &str) {
        self.shown.retain(|shown| shown != panel);
        if self.shown.is_empty() {
            self.loading = None;
            self.watching = None;
        }
    }

    /// The refresh button: also looks for the programs again, and starts a plugin that failed.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        forget_search_path();
        if self.problem.take().is_some() {
            self.plugin.restart();
            self.start += 1;
            self.contents.clear();
            self.long.clear();
            self.sent_events = self.queued_events;
            self.answered_events = self.queued_events;
            self.folder = None;
            // Of the one before.
            self.queue.clear();
            self.requests = Requests::default();
            self.fetching.clear();
        }
        self.old = true;
        self.load(None, cx);
        cx.notify();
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
        let wait = known.is_some();
        let language = rust_i18n::locale().to_string();
        self.loading = Some(cx.spawn(async move |this, cx| {
            if wait {
                cx.background_executor().timer(CHANGES_PAUSE).await;
            }
            let load = cx.background_spawn(async move {
                let files =
                    known.unwrap_or_else(|| NamedFiles::find(&root, &excludes, &permissions.read));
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
                let folder = Folder {
                    name: display_name(&root),
                    language,
                    programs,
                    files: files.read(),
                };
                (files, folder)
            });
            let (files, folder) = load.await;
            let _ = this.update(cx, |session, cx| {
                session.watch(&files, cx);
                session.loaded(files, folder, cx);
            });
        }));
    }

    fn loaded(&mut self, files: NamedFiles, folder: Folder, cx: &mut Context<Self>) {
        let same = (self.folder.as_ref()).is_some_and(|(_, last)| **last == folder);
        if same && !self.old {
            return;
        }
        let folder = Arc::new(folder);
        self.folder = Some((files, folder.clone()));
        self.requests.restart();
        let refresh = std::mem::take(&mut self.old);
        self.tell(Message::Folder { folder, refresh }, cx);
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
        if std::mem::replace(&mut self.busy, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                let next = this.update(cx, |session, _| {
                    let message = session.next_message();
                    session.busy = message.is_some();
                    let shown = session.shown.clone();
                    message.map(|message| (message, shown, session.plugin.clone(), session.start))
                });
                // Also ends with the folder.
                let Ok(Some((message, shown, plugin, start))) = next else {
                    return;
                };
                let rows = match &message {
                    Message::Rows { panel, range } => {
                        Some((panel.clone(), range.start / ROW_BLOCK))
                    }
                    _ => None,
                };
                let answer = cx.background_spawn(async move { plugin.tell(&message, &shown) });
                let answer = answer.await;
                let _ = this.update(cx, |session, cx| {
                    if session.start == start {
                        session.answered(answer, rows, cx);
                    }
                });
            }
        })
        .detach();
    }

    /// `asked` is the panel and the block of the rows asked for, if that was the message.
    fn answered(
        &mut self,
        answer: Result<Answer, PluginError>,
        asked: Option<(String, usize)>,
        cx: &mut Context<Self>,
    ) {
        match answer {
            Ok(Answer {
                panels,
                rows,
                requests,
            }) => {
                self.problem = None;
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
                    self.contents.insert(panel, Rc::new(content));
                }
                if self.requests.add(requests) {
                    self.fetch(cx);
                } else {
                    let problem = "it never stops making requests".into();
                    self.problem = Some(PluginError::Answer(problem));
                }
            }
            Err(problem) => self.problem = Some(problem),
        }
        cx.notify();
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
