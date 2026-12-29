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

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::*;
use ted_plugins::{
    Answer, Folder, Message, PanelContent, PluginClient, PluginError, Request, Requests,
};
use ted_tasks::{find_program, forget_search_path, search_path};
use ted_workspace::{FolderWatcher, NamedFiles};

use crate::state::launch::display_name;

/// How long the files have to stay still before they are read again.
const CHANGES_PAUSE: Duration = Duration::from_millis(200);

pub(crate) struct PluginSession {
    plugin: PluginClient,
    root: PathBuf,
    excludes: Vec<String>,
    /// The panels that show now.
    shown: Vec<String>,
    /// What each panel shows, by its id.
    contents: HashMap<String, Rc<PanelContent>>,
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

    /// The user clicked on something of `panel` that is for the plugin.
    pub fn event(&mut self, panel: &str, id: String, value: String, cx: &mut Context<Self>) {
        self.requests.restart();
        let panel = panel.to_string();
        self.tell(Message::Event { panel, id, value }, cx);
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

    /// Sends `message` after the ones before, and shows the answer.
    fn tell(&mut self, message: Message, cx: &mut Context<Self>) {
        self.queue.push_back(message);
        if std::mem::replace(&mut self.busy, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                let next = this.update(cx, |session, _| {
                    let message = session.queue.pop_front();
                    session.busy = message.is_some();
                    let shown = session.shown.clone();
                    message.map(|message| (message, shown, session.plugin.clone(), session.start))
                });
                // Also ends with the folder.
                let Ok(Some((message, shown, plugin, start))) = next else {
                    return;
                };
                let answer = cx.background_spawn(async move { plugin.tell(&message, &shown) });
                let answer = answer.await;
                let _ = this.update(cx, |session, cx| {
                    if session.start == start {
                        session.answered(answer, cx);
                    }
                });
            }
        })
        .detach();
    }

    fn answered(&mut self, answer: Result<Answer, PluginError>, cx: &mut Context<Self>) {
        match answer {
            Ok(Answer { panels, requests }) => {
                self.problem = None;
                for (panel, content) in panels {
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
