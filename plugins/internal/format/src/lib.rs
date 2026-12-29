//! Format the file (#120), an internal plugin of ted: `Ctrl+Alt+L` (as IntelliJ), the editor's menu
//! and the global search run the formatter of the file's language on the text of the editor, in the
//! background, in the file's folder so the formatter reads the project's configuration. The result
//! is applied as one undo step, a line block at a time, so the cursor keeps its line.
//!
//! The status bar says how it went for three seconds (design `ted 1.5.0`). A formatter that is not
//! installed, or that fails, shows a strip above the editor with Configure or Go to line, which
//! leaves the text alone. With Format on save, a save formats first; a failure there does not stop
//! the save.
//!
//! ted gives it the settings and the open folder, and follows its [`FormatEvent`]s.

mod formatter;
mod settings;
mod settings_view;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use telaio_editor::views::editor::EditorView;
use telaio_ui::Palette;
use telaio_ui::components::{InlineMessage, InlineMessageKind};

use formatter::{FormatError, program_name};
pub use settings::{FormatLanguage, FormatSettings};
pub use settings_view::settings_rows;

rust_i18n::i18n!("locales", fallback = "en");

/// How long the status bar says how the formatting went.
const NOTICE_TIME: Duration = Duration::from_secs(3);

/// What it asks of ted.
pub enum FormatEvent {
    /// Its settings changed in Settings: save them.
    SettingsChanged(FormatSettings),
    /// Open Settings at its card.
    OpenSettings,
}

/// The formatting of a window.
#[derive(Default)]
pub struct Formatter {
    settings: FormatSettings,
    /// The last failure, over the editor it happened in.
    error: Option<(Entity<EditorView>, FormatError)>,
    notice: Option<SharedString>,
    notice_task: Option<Task<()>>,
    task: Option<Task<()>>,
    /// Whether each program of the formatters table is on the `PATH`, read when Settings opens.
    installed: HashMap<String, bool>,
    /// The command fields of the formatters table of Settings.
    inputs: Vec<(FormatLanguage, Entity<InputState>)>,
}

impl EventEmitter<FormatEvent> for Formatter {}

/// The name of the action, for the menus.
pub fn action_name() -> String {
    t!("format.menu").into_owned()
}

impl Formatter {
    pub fn new(settings: FormatSettings) -> Self {
        Formatter {
            settings,
            ..Default::default()
        }
    }

    /// Formats the text of `editor`. `folder` is the open one, for a document with no file.
    pub fn format(
        &mut self,
        editor: Entity<EditorView>,
        folder: Option<&Path>,
        cx: &mut Context<Self>,
    ) {
        let language = editor.read(cx).state.syntax.language;
        let Some(command) = self.settings.command(language).map(str::to_string) else {
            self.show_notice(
                t!("format.no_formatter", language = language.name()).into_owned(),
                cx,
            );
            return;
        };
        let program = program_name(&command);
        self.error = None;
        let run = Run::new(&editor, command, folder, cx);
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = run.apply(&editor, cx).await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(Some(true)) => this.show_notice(
                        t!("format.done", program = program.as_str()).into_owned(),
                        cx,
                    ),
                    Ok(Some(false)) => this.show_notice(t!("format.unchanged").into_owned(), cx),
                    Ok(None) => {}
                    Err(error) => this.error = Some((editor, error)),
                }
                cx.notify();
            });
        }));
    }

    /// Before a save: formats `editor` with Format on save, if its language has a formatter. The
    /// save waits for the task, and goes on after a failure, which shows its strip.
    pub fn before_save(
        &self,
        editor: &Entity<EditorView>,
        folder: Option<&Path>,
        cx: &mut Context<Self>,
    ) -> Option<Task<()>> {
        if !self.settings.on_save {
            return None;
        }
        let language = editor.read(cx).state.syntax.language;
        let command = self.settings.command(language)?.to_string();
        let (editor, folder) = (editor.clone(), folder.map(Path::to_path_buf));
        Some(cx.spawn(async move |this, cx| {
            let run = cx.update(|cx| Run::new(&editor, command, folder.as_deref(), cx));
            if let Err(error) = run.apply(&editor, cx).await {
                let _ = this.update(cx, |this, cx| {
                    this.error = Some((editor, error));
                    cx.notify();
                });
            }
        }))
    }

    fn show_notice(&mut self, text: String, cx: &mut Context<Self>) {
        self.notice = Some(text.into());
        self.notice_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(NOTICE_TIME).await;
            let _ = this.update(cx, |this, cx| {
                this.notice = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// How the last formatting went, for the status bar.
    pub fn notice(&self) -> Option<SharedString> {
        self.notice.clone()
    }

    /// An edit of the text clears the strip: what it said may no longer hold.
    pub fn edited(&mut self, editor: &Entity<EditorView>, cx: &mut Context<Self>) {
        if self
            .error
            .as_ref()
            .is_some_and(|(shown, _)| shown == editor)
        {
            self.error = None;
            cx.notify();
        }
    }

    /// Off: drops the strip, the notice and the fields of Settings.
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        *self = Formatter::new(std::mem::take(&mut self.settings));
        cx.notify();
    }
}

/// The strip of a formatter that is not installed or failed, above `editor` while it shows.
pub fn error_strip(
    formatter: &Entity<Formatter>,
    editor: &Entity<EditorView>,
    cx: &App,
) -> Option<AnyElement> {
    let (shown, error) = formatter.read(cx).error.as_ref()?;
    if shown != editor {
        return None;
    }
    let formatter = formatter.clone();
    let message = match error {
        FormatError::NoCommand => return None,
        FormatError::NotInstalled(program) => InlineMessage::new(
            InlineMessageKind::Warning,
            t!("format.not_installed", program = program.as_str()).into_owned(),
        )
        .action(t!("format.configure").into_owned(), move |_, cx| {
            formatter.update(cx, |this, cx| {
                this.error = None;
                cx.emit(FormatEvent::OpenSettings);
                cx.notify();
            });
        }),
        FormatError::Failed {
            program,
            message,
            line,
        } => {
            let text = t!(
                "format.failed",
                program = program.as_str(),
                message = message.as_str()
            )
            .into_owned();
            let strip = InlineMessage::new(InlineMessageKind::Danger, text);
            match *line {
                Some(line) => {
                    let editor = editor.clone();
                    strip.action(t!("format.go_to_line").into_owned(), move |window, cx| {
                        go_to_line(&editor, line, window, cx);
                        formatter.update(cx, |this, cx| {
                            this.error = None;
                            cx.notify();
                        });
                    })
                }
                None => strip,
            }
        }
    };
    Some(
        div()
            .flex_none()
            .px(px(12.0))
            .py(px(8.0))
            .child(message)
            .into_any_element(),
    )
}

/// How the last formatting went, for the status bar.
pub fn status(formatter: &Entity<Formatter>, palette: &Palette, cx: &App) -> Option<AnyElement> {
    let notice = formatter.read(cx).notice()?;
    Some(
        div()
            .text_color(palette.fg_muted)
            .child(notice)
            .into_any_element(),
    )
}

/// The cursor to `line` (from 1) of `editor`, with the focus.
fn go_to_line(editor: &Entity<EditorView>, line: usize, window: &mut Window, cx: &mut App) {
    editor.update(cx, |editor, cx| {
        let state = &mut editor.state;
        let line = line
            .saturating_sub(1)
            .min(state.buffer.line_count().saturating_sub(1));
        let offset = state.buffer.line_to_byte(line);
        state.set_selection(telaio_text::Selection {
            anchor: offset,
            head: offset,
        });
        state.center_cursor();
        cx.notify();
    });
    let focus = editor.read(cx).focus_handle().clone();
    focus.focus(window, cx);
}

/// A formatter to run on the text an editor had.
struct Run {
    command: String,
    /// What the formatter is told (`{file}`).
    file: PathBuf,
    /// Where it runs: the file's own folder, or for a new document the open one.
    dir: PathBuf,
    text: String,
    version: u64,
}

impl Run {
    fn new(editor: &Entity<EditorView>, command: String, folder: Option<&Path>, cx: &App) -> Run {
        let state = &editor.read(cx).state;
        let dir = state
            .path
            .as_deref()
            .and_then(Path::parent)
            .or(folder)
            .map(Path::to_path_buf)
            .or_else(std::env::home_dir)
            .unwrap_or_default();
        let file = state.path.clone().unwrap_or_else(|| {
            let extension = state.syntax.language.extensions().first().copied();
            dir.join(match extension {
                Some(extension) => format!("untitled.{extension}"),
                None => "untitled".to_string(),
            })
        });
        Run {
            command,
            file,
            dir,
            text: state.buffer.rope().to_string(),
            version: state.buffer.version(),
        }
    }

    /// Runs it in the background and puts the result in `editor`. Whether the text changed, or
    /// `None` when the user typed meanwhile, so the result no longer fits.
    async fn apply(
        self,
        editor: &Entity<EditorView>,
        cx: &mut AsyncApp,
    ) -> Result<Option<bool>, FormatError> {
        let version = self.version;
        let formatted = cx
            .background_spawn(async move {
                formatter::run(&self.command, &self.file, &self.dir, &self.text)
            })
            .await?;
        Ok(editor.update(cx, |editor, cx| {
            let state = &mut editor.state;
            if state.buffer.version() != version {
                return None;
            }
            let edits = formatter::line_edits(&state.buffer.rope().to_string(), &formatted);
            let changed = !edits.is_empty();
            state.apply_cleanup(edits);
            cx.notify();
            Some(changed)
        }))
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    #[test]
    fn the_translations_are_complete() {
        let messages = |locale: &str| {
            crate::_rust_i18n_backend()
                .messages_for_locale(locale)
                .unwrap_or_default()
                .into_iter()
                .map(|(key, value)| (key.to_string(), value.to_string()))
                .collect()
        };
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        ted_locales::check(&messages("en"), &messages("es"), &src);
    }
}
