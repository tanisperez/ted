//! Format the file (#120): `Ctrl+Alt+L` (as IntelliJ), the editor's menu and the global search
//! run the formatter of the file's language (`state::format`) on the text of the editor, in the
//! background, in the file's folder so the formatter reads the project's configuration. The
//! result is applied as one undo step, a line block at a time, so the cursor keeps its line.
//!
//! The status bar says how it went for three seconds (design `ted 1.5.0`). A formatter that is
//! not installed, or that fails, shows a strip above the editor with Configure or Go to line,
//! which leaves the text alone. With Format on save, a save formats first; a failure there does
//! not stop the save.

use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use telaio_editor::views::editor::EditorView;
use telaio_ui::components::{InlineMessage, InlineMessageKind};

use super::root::AppView;
use crate::actions::FormatFile;
use crate::state::features::Feature;
use crate::state::format::{self, FormatError, FormatLanguage};
use crate::theme::Palette;

/// How long the status bar says how the formatting went.
const NOTICE_TIME: Duration = Duration::from_secs(3);

/// The formatting state of a window.
#[derive(Default)]
pub(crate) struct Formatting {
    /// The last failure, over the editor it happened in.
    error: Option<(Entity<EditorView>, FormatError)>,
    notice: Option<SharedString>,
    notice_task: Option<Task<()>>,
    task: Option<Task<()>>,
    /// Whether each program of the formatters table is on the `PATH`, read when Settings opens.
    pub(crate) installed: std::collections::HashMap<String, bool>,
    /// The command fields of the formatters table of Settings.
    pub(crate) inputs: Vec<(FormatLanguage, Entity<InputState>)>,
}

impl AppView {
    /// `Ctrl+Alt+L`: formats the file shown.
    pub(crate) fn on_format_file(
        &mut self,
        _: &FormatFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.feature_on(Feature::Format) {
            return;
        }
        let Some(editor) = self.editor().cloned() else {
            return;
        };
        let language = editor.read(cx).state.syntax.language;
        let Some(command) = self
            .settings
            .features
            .format_command(language)
            .map(str::to_string)
        else {
            self.show_format_notice(
                t!("format.no_formatter", language = language.name()).into_owned(),
                cx,
            );
            return;
        };
        let (file, dir) = self.format_paths(&editor, cx);
        let (text, version) = {
            let state = &editor.read(cx).state;
            (state.buffer.rope().to_string(), state.buffer.version())
        };
        let program = program_name(&command);
        self.formatting.error = None;
        let run = cx.background_spawn(async move { format::run(&command, &file, &dir, &text) });
        self.formatting.task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = run.await;
            let _ = this.update_in(cx, |view, _, cx| {
                match result {
                    Ok(formatted) => {
                        let changed = editor.update(cx, |editor, cx| {
                            let state = &mut editor.state;
                            // Typed meanwhile: the result no longer fits the text.
                            if state.buffer.version() != version {
                                return None;
                            }
                            let edits =
                                format::line_edits(&state.buffer.rope().to_string(), &formatted);
                            let changed = !edits.is_empty();
                            state.apply_cleanup(edits);
                            cx.notify();
                            Some(changed)
                        });
                        match changed {
                            Some(true) => view.show_format_notice(
                                t!("format.done", program = program.as_str()).into_owned(),
                                cx,
                            ),
                            Some(false) => {
                                view.show_format_notice(t!("format.unchanged").into_owned(), cx)
                            }
                            None => {}
                        }
                    }
                    Err(error) => view.formatting.error = Some((editor.clone(), error)),
                }
                cx.notify();
            });
        }));
    }

    /// The file the formatter is told (`{file}`) and the folder it runs in: the file's own, or
    /// for a new document the open folder.
    fn format_paths(&self, editor: &Entity<EditorView>, cx: &App) -> (PathBuf, PathBuf) {
        let state = &editor.read(cx).state;
        let dir = state
            .path
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .or_else(|| self.open_folder().cloned())
            .or_else(std::env::home_dir)
            .unwrap_or_default();
        let file = state.path.clone().unwrap_or_else(|| {
            let extension = state.syntax.language.extensions().first().copied();
            dir.join(match extension {
                Some(extension) => format!("untitled.{extension}"),
                None => "untitled".to_string(),
            })
        });
        (file, dir)
    }

    /// With Format on save: the formatter of `editor`'s language, if it has one.
    pub(crate) fn format_on_save_command(
        &self,
        editor: &Entity<EditorView>,
        cx: &App,
    ) -> Option<String> {
        if !self.settings.features.format_on_save {
            return None;
        }
        let language = editor.read(cx).state.syntax.language;
        self.settings
            .features
            .format_command(language)
            .map(str::to_string)
    }

    /// Formats `editor` before a save: blocking work in the background, the edits on the editor
    /// when its text did not change meanwhile. A failure shows its strip and the save goes on.
    pub(crate) async fn format_before_save(
        this: WeakEntity<AppView>,
        editor: Entity<EditorView>,
        command: String,
        cx: &mut AsyncWindowContext,
    ) {
        let Ok(((file, dir), text, version)) = this.update(cx, |view, cx| {
            let state = &editor.read(cx).state;
            (
                view.format_paths(&editor, cx),
                state.buffer.rope().to_string(),
                state.buffer.version(),
            )
        }) else {
            return;
        };
        let result = cx
            .background_spawn(async move { format::run(&command, &file, &dir, &text) })
            .await;
        match result {
            Ok(formatted) => {
                editor.update(cx, |editor, cx| {
                    let state = &mut editor.state;
                    if state.buffer.version() == version {
                        let edits =
                            format::line_edits(&state.buffer.rope().to_string(), &formatted);
                        state.apply_cleanup(edits);
                        cx.notify();
                    }
                });
            }
            Err(error) => {
                let _ = this.update(cx, |view, cx| {
                    view.formatting.error = Some((editor.clone(), error));
                    cx.notify();
                });
            }
        }
    }

    fn show_format_notice(&mut self, text: String, cx: &mut Context<Self>) {
        self.formatting.notice = Some(text.into());
        self.formatting.notice_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(NOTICE_TIME).await;
            let _ = this.update(cx, |view, cx| {
                view.formatting.notice = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// How the last formatting went, for the status bar.
    pub(crate) fn render_format_status(&self, palette: &Palette) -> Option<AnyElement> {
        let notice = self.formatting.notice.clone()?;
        Some(
            div()
                .text_color(palette.fg_muted)
                .child(notice)
                .into_any_element(),
        )
    }

    /// The strip of a formatter that is not installed or failed, above `editor` while it shows.
    pub(crate) fn render_format_error(
        &self,
        editor: &Entity<EditorView>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (shown, error) = self.formatting.error.as_ref()?;
        if shown != editor {
            return None;
        }
        let weak = cx.weak_entity();
        let message = match error {
            FormatError::NoCommand => return None,
            FormatError::NotInstalled(program) => {
                InlineMessage::new(
                    InlineMessageKind::Warning,
                    t!("format.not_installed", program = program.as_str()).into_owned(),
                )
                .action(t!("format.configure").into_owned(), move |window, cx| {
                    let _ = weak.update(cx, |view, cx| {
                        view.formatting.error = None;
                        view.settings_category = crate::state::settings::SettingsCategory::Features;
                        view.open_settings(window, cx);
                        // The card of Format is the last but one, short Vim: the end of the
                        // page shows it whole. The layout clamps the offset.
                        view.settings_scroll
                            .set_offset(point(px(0.0), px(-100_000.0)));
                    });
                })
            }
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
                            let _ = weak.update(cx, |view, cx| {
                                view.formatting.error = None;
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

    /// The edit of the text clears the strip: what it said may no longer hold.
    pub(crate) fn clear_format_error(&mut self, editor: &Entity<EditorView>) {
        if self
            .formatting
            .error
            .as_ref()
            .is_some_and(|(shown, _)| shown == editor)
        {
            self.formatting.error = None;
        }
    }

    /// Off: drops the strip, the notice and the fields of Settings.
    pub(crate) fn drop_formatting(&mut self) {
        self.formatting = Formatting::default();
    }

    /// The command fields of the formatters table, one per row, applied on Enter or when the
    /// field is left. Checks the programs on the `PATH` too.
    pub(crate) fn create_format_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.formatting.inputs = self
            .settings
            .features
            .format_commands
            .clone()
            .into_iter()
            .map(|(row, command)| {
                let input = cx.new(|cx| InputState::new(window, cx).default_value(command));
                cx.subscribe_in(
                    &input,
                    window,
                    move |view, input, event: &InputEvent, window, cx| {
                        if !matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                            return;
                        }
                        let command = input.read(cx).value().trim().to_string();
                        let current = view
                            .settings
                            .features
                            .format_commands
                            .iter()
                            .find(|(item, _)| *item == row)
                            .map(|(_, command)| command.clone());
                        if current.is_some_and(|current| current != command) {
                            view.change_feature(Feature::Format, window, cx, |features| {
                                features.set_formatter(row, command)
                            });
                            view.check_formatters();
                        }
                    },
                )
                .detach();
                (row, input)
            })
            .collect();
        self.check_formatters();
    }

    /// Looks for the program of every formatter on the `PATH`, for the table of Settings.
    pub(crate) fn check_formatters(&mut self) {
        self.formatting.installed = self
            .settings
            .features
            .format_commands
            .iter()
            .map(|(_, command)| {
                let program = program_name(command);
                let found = format::find_program(&program).is_some();
                (program, found)
            })
            .collect();
    }

    /// Whether the program of `row`'s command is on the `PATH`, as last checked.
    pub(crate) fn formatter_installed(&self, row: FormatLanguage) -> Option<bool> {
        let (_, command) = self
            .settings
            .features
            .format_commands
            .iter()
            .find(|(item, _)| *item == row)?;
        self.formatting
            .installed
            .get(&program_name(command))
            .copied()
    }
}

/// The program of a command: its first word.
pub(crate) fn program_name(command: &str) -> String {
    format::split_command(command, "")
        .into_iter()
        .next()
        .unwrap_or_default()
}
