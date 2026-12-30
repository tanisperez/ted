//! The programs the plugins run (#227): which ones there are, asking whether the folder is trusted
//! before the first one, and stopping them when the folder or the window closes. Their output is
//! in `views/console.rs`.

use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::*;
use rust_i18n::t;
use ted_plugins::Run;
use ted_tasks::{Command, Task as Program, TaskState};

use super::choice::{Choice, ChoiceStyle, Question, ask_question};
use super::root::AppView;
use crate::state::launch::display_name;
use crate::state::trust;

/// How often the output is painted while it does not stop.
const OUTPUT_PAUSE: Duration = Duration::from_millis(33);
/// The programs kept, running or not, with their output.
const MAX_TASKS: usize = 10;
/// What the programs get to end when ted closes by itself.
const QUIT_PATIENCE: Duration = Duration::from_secs(1);
/// What they get when the user closes: longer than what a program has to end by itself.
const CLOSE_PATIENCE: Duration = Duration::from_secs(5);

/// A program of a panel. The same one is never twice at once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TaskKey {
    /// The plugin and the panel ([`ted_plugins::PluginPanel::key`]).
    pub panel: String,
    pub run: Run,
}

pub(crate) struct Entry {
    pub id: u64,
    pub key: TaskKey,
    pub title: SharedString,
    /// The open folder when it started.
    pub root: PathBuf,
    pub program: Rc<Program>,
}

/// The programs, the last one started at the end. It notifies when one starts or ends, and emits
/// [`TaskOutput`] when one writes.
#[derive(Default)]
pub(crate) struct Tasks {
    entries: Vec<Entry>,
    /// The one in the console, and whether the console is open.
    shown: Option<u64>,
    pub open: bool,
    next: u64,
}

/// The program with this id has written something.
pub(crate) struct TaskOutput(pub u64);

impl EventEmitter<TaskOutput> for Tasks {}

impl Tasks {
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn shown(&self) -> Option<&Entry> {
        self.entries
            .iter()
            .find(|entry| Some(entry.id) == self.shown)
    }

    pub fn show(&mut self, id: u64, cx: &mut Context<Self>) {
        self.shown = Some(id);
        self.open = true;
        cx.notify();
    }

    pub fn hide(&mut self, cx: &mut Context<Self>) {
        self.open = false;
        cx.notify();
    }

    fn running(&self) -> impl Iterator<Item = &Entry> {
        self.entries
            .iter()
            .filter(|entry| entry.program.is_running())
    }

    pub fn any_running(&self) -> bool {
        self.running().next().is_some()
    }

    /// Whether something of the panel named `panel` runs.
    pub fn runs_for(&self, panel: &str) -> bool {
        self.running().any(|entry| entry.key.panel == panel)
    }

    /// The titles of what runs, for a sentence.
    pub fn running_titles(&self) -> String {
        let titles: Vec<&str> = self.running().map(|entry| entry.title.as_ref()).collect();
        titles.join(", ")
    }

    pub fn find_running(&self, key: &TaskKey) -> Option<&Entry> {
        self.running().find(|entry| entry.key == *key)
    }

    /// Runs `key` and shows its output, instead of the one it had. With `in_folder` its program is
    /// one that comes with the folder `root`.
    fn start(&mut self, key: TaskKey, root: PathBuf, in_folder: bool, cx: &mut Context<Self>) {
        self.entries
            .retain(|entry| entry.key != key || entry.program.is_running());
        if self.entries.len() >= MAX_TASKS
            && let Some(oldest) =
                (self.entries.iter()).position(|entry| !entry.program.is_running())
        {
            self.entries.remove(oldest);
        }
        let command = Command {
            program: key.run.program.clone(),
            root: in_folder.then(|| root.clone()),
            args: key.run.args.clone(),
            dir: key.run.dir_in(&root),
        };
        let program = Rc::new(Program::start(command));
        self.next += 1;
        let id = self.next;
        let changes = program.changes();
        self.entries.push(Entry {
            id,
            title: key.run.title().into(),
            key,
            root,
            program,
        });
        self.show(id, cx);
        cx.spawn(async move |this, cx| {
            while changes.recv().await.is_ok() {
                let running = this.update(cx, |tasks, cx| {
                    let entry = tasks.entries.iter().find(|entry| entry.id == id)?;
                    let running = entry.program.is_running();
                    cx.emit(TaskOutput(id));
                    if !running {
                        cx.notify();
                    }
                    Some(running)
                });
                if !matches!(running, Ok(Some(true))) {
                    break;
                }
                cx.background_executor().timer(OUTPUT_PAUSE).await;
            }
        })
        .detach();
    }

    /// Asks everything to end, and forgets it once it has.
    fn stop_all(&mut self, cx: &mut Context<Self>) -> Task<()> {
        for entry in self.running() {
            entry.program.stop();
        }
        cx.spawn(async move |this, cx| {
            let limit = std::time::Instant::now() + CLOSE_PATIENCE;
            while std::time::Instant::now() < limit
                && this
                    .update(cx, |tasks, _| tasks.any_running())
                    .unwrap_or(false)
            {
                cx.background_executor()
                    .timer(Duration::from_millis(20))
                    .await;
            }
            let _ = this.update(cx, |tasks, cx| {
                tasks.entries.clear();
                tasks.hide(cx);
            });
        })
    }

    /// Ends everything now, because ted ends. It waits a moment: nobody would stop them later.
    pub fn kill_all(&mut self) {
        let limit = std::time::Instant::now() + QUIT_PATIENCE;
        for entry in self.running() {
            entry.program.kill();
        }
        for entry in &self.entries {
            entry
                .program
                .wait(limit.saturating_duration_since(std::time::Instant::now()));
        }
    }
}

/// How a program is, for the console: a text, and whether it went well once it has ended.
pub(crate) fn state_text(state: &TaskState) -> (String, Option<bool>) {
    match state {
        TaskState::Running => (t!("tasks.running").into_owned(), None),
        TaskState::Stopped => (t!("tasks.stopped").into_owned(), None),
        TaskState::Finished {
            code: Some(0),
            after,
        } => (
            t!("tasks.finished", time = duration(*after)).into_owned(),
            Some(true),
        ),
        TaskState::Finished {
            code: Some(code), ..
        } => (
            t!("tasks.failed", code = code.to_string()).into_owned(),
            Some(false),
        ),
        TaskState::Finished { code: None, .. } => (t!("tasks.killed").into_owned(), Some(false)),
        TaskState::Failed(reason) => (
            t!("tasks.not_started", reason = reason).into_owned(),
            Some(false),
        ),
    }
}

/// `1.8 s`, or `2 min 5 s`.
fn duration(time: Duration) -> String {
    let seconds = time.as_secs();
    match seconds {
        0..60 => format!(
            "{} s",
            telaio_app::number::format_decimal(time.as_secs_f64(), 1)
        ),
        _ => format!("{} min {} s", seconds / 60, seconds % 60),
    }
}

impl AppView {
    /// A click on a row of a panel: runs its program, or stops it. The first time in a folder it
    /// asks whether the folder is trusted.
    pub(crate) fn toggle_task(
        &mut self,
        key: TaskKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let running = (self.tasks.read(cx).find_running(&key)).map(|entry| entry.program.clone());
        match running {
            Some(program) => program.stop(),
            None => self.run_task(key, window, cx),
        }
    }

    /// Runs `key`, or shows its output if it runs already.
    pub(super) fn run_or_show(
        &mut self,
        key: TaskKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.tasks.read(cx).find_running(&key).map(|entry| entry.id) {
            Some(id) => self.tasks.update(cx, |tasks, cx| tasks.show(id, cx)),
            None => self.run_task(key, window, cx),
        }
    }

    /// Runs `key`, asking first in a folder not trusted yet.
    pub(crate) fn run_task(&mut self, key: TaskKey, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.open_folder().cloned() else {
            return;
        };
        let id = key.panel.split('/').next().unwrap_or_default();
        let plugin = (self.plugin_panels.iter())
            .map(|panel| &panel.source.plugin)
            .chain(self.plugin_commands.iter().map(|command| &command.plugin))
            .find(|plugin| plugin.id().as_str() == id);
        let in_folder = plugin.is_some_and(|plugin| {
            let programs = &plugin.permissions.run_in_folder;
            programs.contains(&key.run.program)
        });
        if trust::is_trusted(&root) {
            self.tasks
                .update(cx, |tasks, cx| tasks.start(key, root, in_folder, cx));
            return;
        }
        let title = key.run.title();
        let plugin = plugin.map_or_else(String::new, |plugin| plugin.name.clone());
        let question = Question {
            title: t!("tasks.trust.title", folder = display_name(&root)).into(),
            icon: Some(IconName::ShieldAlert),
            text: match in_folder {
                true => t!("tasks.trust.folder_text", plugin = plugin, command = title),
                false => t!("tasks.trust.text", plugin = plugin, command = title),
            }
            .into(),
            strong: title.into(),
            ..Question::default()
        };
        let choices = vec![
            Choice::new(t!("common.cancel"), ChoiceStyle::Secondary),
            Choice::new(t!("tasks.trust.accept"), ChoiceStyle::Primary),
        ];
        let answer = ask_question(window, cx, question, choices);
        cx.spawn_in(window, async move |this, cx| {
            if answer.recv().await != Ok(1) {
                return;
            }
            let _ = this.update(cx, |view, cx| {
                trust::trust(&root);
                // Another folder may be open by now.
                if view.open_folder() == Some(&root) {
                    view.tasks
                        .update(cx, |tasks, cx| tasks.start(key, root, in_folder, cx));
                }
            });
        })
        .detach();
    }

    /// Runs `then` once no program runs: at once, or after asking and stopping them. `closing`
    /// tells the window from the folder, for the texts.
    pub(crate) fn confirm_stop_tasks(
        &mut self,
        closing: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        if !self.tasks.read(cx).any_running() {
            return then(self, window, cx);
        }
        let titles = self.tasks.read(cx).running_titles();
        let (text, accept) = match closing {
            true => (
                t!("tasks.close.text", command = titles),
                t!("tasks.close.accept"),
            ),
            false => (
                t!("tasks.leave.text", command = titles),
                t!("tasks.leave.accept"),
            ),
        };
        let question = Question {
            title: t!("tasks.close.title").into(),
            text: text.into(),
            strong: titles.into(),
            ..Question::default()
        };
        let choices = vec![
            Choice::new(t!("common.cancel"), ChoiceStyle::Secondary),
            Choice::new(accept, ChoiceStyle::Primary),
        ];
        let answer = ask_question(window, cx, question, choices);
        cx.spawn_in(window, async move |this, cx| {
            if answer.recv().await != Ok(1) {
                return;
            }
            let stopping = this.update(cx, |view, cx| {
                view.tasks.update(cx, |tasks, cx| tasks.stop_all(cx))
            });
            if let Ok(stopping) = stopping {
                stopping.await;
                let _ = this.update_in(cx, then);
            }
        })
        .detach();
    }

    /// Forgets what ran in the folder before.
    pub(crate) fn clear_tasks(&mut self, cx: &mut Context<Self>) {
        self.tasks
            .update(cx, |tasks, cx| tasks.stop_all(cx))
            .detach();
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::duration;

    #[test]
    fn durations() {
        assert_eq!(duration(Duration::from_secs(125)), "2 min 5 s");
        let short = duration(Duration::from_millis(1840));
        assert!(short == "1.8 s" || short == "1,8 s", "{short}");
    }
}
