//! Commit and push, ported from Postino. Each command waits for the write in flight (the queue of
//! `write.rs`), shows its progress in the status bar, and a failure becomes a notification in
//! plain language with git's own output one click away.

use std::collections::HashSet;
use std::rc::Rc;

use gpui_kit::component::button::Button;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::*;
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use telaio_git::{CommitPart, FailureKind, FileVersion, GitError, PullMode, PushTarget, Repo};

use telaio_ui::components::{
    ConfirmDialog, ModalPlacement, NeutralButtonExt, PrimaryButton, framed_dialog, modal_body,
    modal_footer, modal_header, open_confirm_dialog,
};

use crate::state::locale::plural;
use crate::theme::PaletteExt;
use telaio_git_ui::selection::FileChoice;
use telaio_git_ui::sync::{GitFailure, GitOp, auto_fetch_due, can_commit};

use super::GitModel;

/// How many commits the "Commit and Push" confirmation lists before "and N more".
const LISTED_COMMITS: usize = 10;

impl GitModel {
    /// Runs `work` as `op` after the write in flight, with the op in the status bar, then reads
    /// the status again. `done` gets the result on success; a failure goes to
    /// [`Self::show_failure`] unless `quiet` (an automatic fetch never nags).
    pub(super) fn run_op<T: Send + 'static>(
        &mut self,
        op: GitOp,
        quiet: bool,
        work: impl FnOnce() -> Result<T, GitError> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let previous = self.tasks.write.take();
        self.tasks.write = Some(cx.spawn_in(window, async move |this, cx| {
            if let Some(previous) = previous {
                previous.await;
            }
            let _ = this.update(cx, |model, cx| {
                model.state.sync.running = Some(op);
                cx.notify();
            });
            let result = cx.background_spawn(async move { work() }).await;
            let _ = this.update_in(cx, |model, window, cx| {
                model.state.sync.running = None;
                match result {
                    Ok(value) => {
                        model.state.sync.failure = None;
                        done(model, value, window, cx);
                    }
                    Err(error) => {
                        log::warn!("git {op:?} failed: {error}");
                        let failure = GitFailure {
                            op,
                            kind: error.kind(),
                            output: error.output(),
                        };
                        if !quiet {
                            model.show_failure(failure.clone(), window, cx);
                        }
                        model.state.sync.failure = Some(failure);
                    }
                }
                model.refresh_status(cx);
                cx.notify();
            });
        }));
    }

    /// Commits what the panel has checked (#151) with the commit box's message, then pushes when
    /// `push` (the push asks first, listing the commits). Ctrl+Enter and the two buttons call
    /// this. The git index plays no part (see `telaio_git::Repo::commit_selection`).
    pub(crate) fn commit(&mut self, push: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((repo, status)) = self.state.status() else {
            return;
        };
        let message = self.commit_input.read(cx).value().to_string();
        let amend = self.state.commit.amend;
        if !can_commit(
            &message,
            self.state.commit.counts,
            amend,
            self.state.sync.running.is_some(),
        ) {
            return;
        }
        let (entries, _) = status.split_by_prefix(repo.prefix());
        let chosen: Vec<(String, FileChoice)> = entries
            .iter()
            .map(|entry| {
                let choice = self.state.selection.choice(&entry.path, entry.untracked);
                (entry.path.clone(), choice)
            })
            .filter(|(_, choice)| *choice != FileChoice::Nothing)
            .collect();
        let repo = repo.clone();
        self.run_op(
            GitOp::Commit,
            false,
            move || {
                let parts = chosen
                    .into_iter()
                    .map(|(path, choice)| match choice {
                        FileChoice::Some { keys, .. } => {
                            let text = partial_content(&repo, &path, &keys)?;
                            Ok(CommitPart::Content { path, text })
                        }
                        _ => Ok(CommitPart::Whole(path)),
                    })
                    .collect::<Result<Vec<_>, GitError>>()?;
                repo.commit_selection(&parts, &message, amend)
            },
            move |model, (), window, cx| {
                log::info!("committed{}", if amend { " (amend)" } else { "" });
                model.state.selection.after_commit();
                model
                    .commit_input
                    .update(cx, |input, cx| input.set_value("", window, cx));
                model.state.commit.amend = false;
                if push {
                    let confirm = model.config.confirm_push;
                    model.start_push(confirm, window, cx);
                }
            },
            window,
            cx,
        );
    }

    /// Ticks or clears Amend. Ticking it with an empty message brings back the last commit's.
    pub(crate) fn toggle_amend(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.state.commit.amend = !self.state.commit.amend;
        cx.notify();
        let empty = self.commit_input.read(cx).value().trim().is_empty();
        let Some(repo) = self
            .state
            .repo()
            .cloned()
            .filter(|_| self.state.commit.amend && empty)
        else {
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_spawn(async move { repo.last_commit_message() })
                .await;
            let _ = this.update_in(cx, |model, window, cx| match result {
                Ok(Some(message)) => {
                    let still_empty = model.commit_input.read(cx).value().trim().is_empty();
                    if model.state.commit.amend && still_empty {
                        model
                            .commit_input
                            .update(cx, |input, cx| input.set_value(message, window, cx));
                    }
                }
                Ok(None) => {}
                Err(error) => log::warn!("reading the last commit message failed: {error}"),
            });
        })
        .detach();
    }

    /// Finds where to push and, when `confirm`, lists the commits in a confirmation first.
    pub(crate) fn start_push(
        &mut self,
        confirm: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(repo) = self.state.repo().cloned() else {
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let target = repo.push_target()?;
                    let commits = match &target {
                        Some(target) if confirm => repo.unpushed_commits(target)?,
                        _ => Vec::new(),
                    };
                    Ok::<_, GitError>((target, commits))
                })
                .await;
            let _ = this.update_in(cx, |model, window, cx| match result {
                Ok((None, _)) => {
                    window.push_notification(
                        Notification::warning(t!("git.sync.no_remote").into_owned()),
                        cx,
                    );
                }
                Ok((Some(target), commits)) if confirm => {
                    model.confirm_push(target, commits, window, cx);
                }
                Ok((Some(target), _)) => model.push(target, window, cx),
                Err(error) => {
                    log::warn!("finding the push target failed: {error}");
                    let failure = GitFailure {
                        op: GitOp::Push,
                        kind: error.kind(),
                        output: error.output(),
                    };
                    model.show_failure(failure, window, cx);
                }
            });
        })
        .detach();
    }

    /// "Commit and Push…": the commits about to leave, and a Push button.
    fn confirm_push(
        &mut self,
        target: PushTarget,
        commits: Vec<telaio_git::CommitSummary>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let destination = format!("{}/{}", target.remote, target.branch);
        let mut lines: Vec<String> = commits
            .iter()
            .take(LISTED_COMMITS)
            .map(|commit| format!("{}  {}", commit.oid, commit.subject))
            .collect();
        if commits.len() > LISTED_COMMITS {
            lines.push(plural("git.push.more", commits.len() - LISTED_COMMITS));
        }
        let intro = plural("git.push.text", commits.len()).replace("%{target}", &destination);
        let weak = cx.weak_entity();
        open_confirm_dialog(
            window,
            cx,
            ConfirmDialog {
                title: t!("git.push.title").into(),
                text: format!("{intro}\n\n{}", lines.join("\n")).into(),
                confirm_label: t!("git.push.confirm").into(),
                destructive: false,
                show_cancel: true,
                icon: None,
                on_confirm: Rc::new(move |window, cx| {
                    let target = target.clone();
                    let _ = weak.update(cx, |model, cx| model.push(target, window, cx));
                }),
            },
        );
    }

    /// Pushes to `target`; the first push of a branch sets its upstream.
    fn push(&mut self, target: PushTarget, window: &mut Window, cx: &mut Context<Self>) {
        let Some(repo) = self.state.repo().cloned() else {
            return;
        };
        let destination = format!("{}/{}", target.remote, target.branch);
        self.run_op(
            GitOp::Push,
            false,
            move || repo.push(&target),
            move |_, (), window, cx| {
                log::info!("pushed to {destination}");
                window.push_notification(
                    Notification::success(t!("git.sync.pushed", target = destination).into_owned()),
                    cx,
                );
            },
            window,
            cx,
        );
    }

    /// Pulls (as git config says: merge unless `pull.rebase` is set), and pushes afterwards when
    /// `then_push` ("Pull and push" after a rejected push).
    pub(crate) fn pull(&mut self, then_push: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(repo) = self.state.repo().cloned() else {
            return;
        };
        self.run_op(
            GitOp::Pull,
            false,
            move || repo.pull(PullMode::FollowConfig),
            move |model, (), window, cx| {
                log::info!("pulled");
                model.after_head_moved(cx);
                if then_push {
                    model.start_push(false, window, cx);
                }
            },
            window,
            cx,
        );
    }

    /// Fetches from the remote. `auto` is the automatic fetch: silent when it fails.
    pub(crate) fn fetch(&mut self, auto: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(repo) = self.state.repo().cloned() else {
            return;
        };
        self.state.sync.last_fetch = Some(std::time::Instant::now());
        self.run_op(
            GitOp::Fetch,
            auto,
            move || repo.fetch(),
            |_, (), _, _| log::debug!("fetched"),
            window,
            cx,
        );
    }

    /// The window got the focus back: read the status (other programs may have changed files),
    /// and fetch when the setting asks for it and the last fetch is at least five minutes old.
    /// An event, never a timer.
    pub(crate) fn window_activated(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, status)) = self.state.status() else {
            return;
        };
        let has_upstream = status.upstream.is_some();
        self.refresh_status(cx);
        if auto_fetch_due(
            self.config.fetch_automatically,
            has_upstream,
            self.state.sync.running.is_some(),
            self.state.sync.last_fetch,
            std::time::Instant::now(),
        ) {
            self.fetch(true, window, cx);
        }
    }

    /// A notification with the failure in plain language, "Pull and push" for a rejected push,
    /// and "Show git output".
    pub(crate) fn show_failure(
        &mut self,
        failure: GitFailure,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let upstream = self
            .state
            .status()
            .and_then(|(_, status)| status.upstream.clone());
        let title = failure.title();
        let message = failure.message(upstream.as_deref());
        let rejected = failure.op == GitOp::Push && failure.kind == FailureKind::Rejected;
        let weak = cx.weak_entity();
        let output: SharedString = failure.output.into();
        let notification = Notification::error(message)
            .title(title)
            .autohide(false)
            .content(move |note, _, cx| {
                let palette = cx.palette();
                let show_output = {
                    let output = output.clone();
                    Button::new("git-failure-output")
                        .label(t!("git.failure.show_output"))
                        .neutral_ghost(cx, palette.fg_muted)
                        .small()
                        .on_click(cx.listener(move |note, _, window, cx| {
                            note.dismiss(window, cx);
                            open_git_output(output.clone(), window, cx);
                        }))
                };
                let _ = note;
                h_flex()
                    .mt(px(8.0))
                    .gap(px(6.0))
                    .when(rejected, |row| {
                        let weak = weak.clone();
                        row.child(
                            PrimaryButton::new(
                                "git-failure-pull-push",
                                t!("git.failure.pull_and_push"),
                            )
                            .icon(Icon::new(gpui_kit::assets::IconName::ArrowDown))
                            .on_click(cx.listener(
                                move |note, _, window, cx| {
                                    note.dismiss(window, cx);
                                    let _ =
                                        weak.update(cx, |model, cx| model.pull(true, window, cx));
                                },
                            )),
                        )
                    })
                    .child(show_output)
                    .into_any_element()
            });
        window.push_notification(notification, cx);
    }
}

/// "Show git output": what git printed, verbatim and selectable.
pub(crate) fn open_git_output(output: SharedString, window: &mut Window, cx: &mut App) {
    window.open_dialog(cx, move |dialog, window, _| {
        let output = output.clone();
        framed_dialog(
            dialog,
            560.0,
            None,
            ModalPlacement::DEFAULT,
            window,
            move |_, cx| {
                let palette = cx.palette();
                let mono = cx.theme().mono_font_family.clone();
                v_flex()
                    .child(modal_header(t!("git.failure.output_title"), cx))
                    .child(
                        modal_body().child(
                            div()
                                .id("git-output")
                                .max_h(px(320.0))
                                .overflow_y_scroll()
                                .p(px(10.0))
                                .rounded(px(6.0))
                                .bg(palette.bg)
                                .border_1()
                                .border_color(palette.border)
                                .font_family(mono)
                                .text_size(px(12.0))
                                .text_color(palette.fg_muted)
                                .whitespace_normal()
                                .child(output.clone()),
                        ),
                    )
                    .child(
                        modal_footer(cx).child(
                            PrimaryButton::new("git-output-close", t!("common.close"))
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        ),
                    )
                    .into_any_element()
            },
        )
    });
}

/// The content of `path` (repository relative) with only the blocks whose keys are in `keys`:
/// its text in `HEAD` with those changes of the file on disk (#151). The blocks are found as the
/// comparer finds them, so the keys match.
fn partial_content(repo: &Repo, path: &str, keys: &HashSet<u64>) -> Result<Vec<u8>, GitError> {
    let head = repo.file_at(path, &FileVersion::Head)?.unwrap_or_default();
    let disk = std::fs::read_to_string(repo.root().join(path))?;
    let blocks = telaio_diff::state::blocks(&head, &disk);
    let block_keys = telaio_diff::state::block_keys(&head, &disk, &blocks);
    let text = telaio_diff::state::apply_blocks(&head, &disk, &blocks, |index| {
        keys.contains(&block_keys[index])
    });
    Ok(text.into_bytes())
}
