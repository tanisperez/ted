//! The keys of the actions (#219): puts the map of the settings (`state/keymap.rs`) in gpui, and
//! draws the Keyboard page of Settings, where a click on the keys of an action listens for the new
//! ones.

use gpui_kit::assets::IconName;
use gpui_kit::component::input::InputState;
use gpui_kit::component::*;
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use telaio_ui::components::{
    IconButton, LabeledRow, PrimaryButton, SecondaryButton, SectionLabel, SegmentedControl,
    SegmentedItem, text_field,
};

use super::root::AppView;
use crate::actions::{RunPluginCommand, ShowPluginPanel};
use crate::state::keymap::{
    self, BaseKeymap, COMMANDS, Command, Group, Keymap, Owner, PluginTitle, Stroke,
};
use crate::state::settings::SettingsCategory;
use crate::theme::Palette;

/// Height of a row and of the chip with its keys.
const ROW_HEIGHT: f32 = 32.0;
const CHIP_HEIGHT: f32 = 22.0;
/// The rows reach this far past the page's text at each side, so their text lines up with it.
const ROW_PADDING: f32 = 10.0;

/// The bindings that no map changes, as they were at startup: gpui-kit's, telaio's and ted's.
struct FixedBindings(Vec<KeyBinding>);

impl Global for FixedBindings {}

/// Keeps the bindings that are not of [`COMMANDS`]. Called once, after every view has bound its
/// own.
pub fn keep_fixed_bindings(cx: &mut App) {
    let bindings = cx.key_bindings();
    let fixed = bindings
        .borrow()
        .bindings()
        .filter(|binding| {
            let name = binding.action().name();
            !COMMANDS.iter().any(|command| command.action == name)
        })
        .cloned()
        .collect();
    cx.set_global(FixedBindings(fixed));
}

/// Binds the keys of `keymap` over the fixed ones, and makes every text show them.
pub fn apply_keymap(keymap: &Keymap, cx: &mut App) {
    let resolved = keymap.resolve();
    let mut bindings = cx.global::<FixedBindings>().0.clone();
    for (command, keys) in &resolved {
        // The last binding of an action is the one gpui shows as its shortcut.
        for keys in keys.iter().rev() {
            for context in command.scope.contexts() {
                match binding(command, keys, *context, cx) {
                    Ok(binding) => bindings.push(binding),
                    Err(error) => log::warn!("{}: {keys} cannot be bound: {error}", command.id),
                }
            }
        }
    }
    cx.clear_key_bindings();
    cx.bind_keys(bindings);
    keymap::set_active(resolved);
}

fn binding(
    command: &Command,
    keys: &str,
    context: Option<&str>,
    cx: &App,
) -> Result<KeyBinding, String> {
    let action: Box<dyn Action> = match command.plugin {
        Some(PluginTitle::Panel(_)) => Box::new(ShowPluginPanel {
            panel: command.id.into(),
        }),
        Some(PluginTitle::Command(_)) => Box::new(RunPluginCommand::new(command.id)),
        None => cx
            .build_action(command.action, None)
            .map_err(|error| error.to_string())?,
    };
    let predicate = context
        .map(KeyBindingContextPredicate::parse)
        .transpose()
        .map_err(|error| error.to_string())?
        .map(Into::into);
    KeyBinding::load(keys, action, predicate, false, None, cx).map_err(|error| error.to_string())
}

/// Whether `keys` do something in the editor or in the whole window that no map changes: Ctrl+C,
/// Ctrl+S or Ctrl+Left.
fn is_fixed(keys: &str, cx: &App) -> bool {
    let Ok(typed) = Keystroke::parse_with_os(keys, cx.platform_info().os) else {
        return false;
    };
    let editor = KeyContext::parse("Editor").unwrap_or_default();
    cx.global::<FixedBindings>().0.iter().any(|binding| {
        binding.match_keystrokes(std::slice::from_ref(&typed)) == Some(false)
            && binding
                .predicate()
                .is_none_or(|predicate| predicate.eval(std::slice::from_ref(&editor)))
    })
}

/// What the Keyboard page is doing, while Settings is open.
pub(crate) struct KeymapPage {
    search: Entity<InputState>,
    state: PageState,
    /// Takes the keys before the window's own bindings, for the listening and for the search.
    _keys: Subscription,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
enum PageState {
    #[default]
    Idle,
    /// Waiting for the keys of a command, with what was wrong with the last ones.
    Listening {
        id: &'static str,
        problem: Option<String>,
    },
    /// The keys belong to another command: asking whether to take them.
    Taken {
        id: &'static str,
        keys: String,
        owner: Owner,
    },
}

impl AppView {
    /// Prepares the Keyboard page for a Settings just opened.
    pub(crate) fn create_keymap_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(t!("keymap.search")));
        cx.observe(&search, |_, _, cx| cx.notify()).detach();
        let weak = cx.weak_entity();
        let handle = window.window_handle();
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle() != handle || !window.has_active_dialog(cx) {
                return;
            }
            let taken = weak.update(cx, |view, cx| {
                view.settings_category == SettingsCategory::Keyboard
                    && view.keymap_key(&event.keystroke, window, cx)
            });
            if taken.unwrap_or(false) {
                cx.stop_propagation();
            }
        });
        self.keymap_page = Some(KeymapPage {
            search,
            state: PageState::Idle,
            _keys: keys,
        });
    }

    /// A key pressed on the page: true when it was for the page.
    fn keymap_key(
        &mut self,
        typed: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(page) = &self.keymap_page else {
            return false;
        };
        let stroke = Stroke {
            ctrl: typed.modifiers.control,
            alt: typed.modifiers.alt,
            shift: typed.modifiers.shift,
            cmd: typed.modifiers.platform,
            key: typed.key.to_lowercase(),
        };
        let keys = stroke.to_gpui();
        let PageState::Listening { id, .. } = page.state else {
            // Pressing a shortcut in the search looks for whoever has it.
            let search = page.search.clone();
            let focused = search.read(cx).focus_handle(cx).is_focused(window);
            if !focused || !stroke.is_shortcut() || is_fixed(&keys, cx) {
                return false;
            }
            search.update(cx, |input, cx| {
                input.set_value(keymap::display(&keys), window, cx)
            });
            return true;
        };
        match keys.as_str() {
            "escape" => self.set_keymap_state(PageState::Idle, cx),
            "backspace" => self.assign_keys(id, String::new(), window, cx),
            _ => {
                let problem = if !stroke.is_shortcut() {
                    Some(t!("keymap.needs_modifier").into_owned())
                } else if is_fixed(&keys, cx) {
                    Some(t!("keymap.fixed", keys = keymap::display(&keys)).into_owned())
                } else {
                    None
                };
                match problem {
                    Some(_) => self.set_keymap_state(PageState::Listening { id, problem }, cx),
                    None => self.ask_or_assign(id, keys, window, cx),
                }
            }
        }
        true
    }

    /// Gives `keys` to `id` when they are free, or asks first.
    fn ask_or_assign(
        &mut self,
        id: &'static str,
        keys: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.settings.keymap.owner(id, &keys) {
            Some(owner) => self.set_keymap_state(PageState::Taken { id, keys, owner }, cx),
            None => self.assign_keys(id, keys, window, cx),
        }
    }

    fn assign_keys(
        &mut self,
        id: &'static str,
        keys: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_keymap_state(PageState::Idle, cx);
        self.change(window, cx, |settings| settings.keymap.assign(id, keys));
        self.apply_keymap_change(cx);
    }

    fn set_keymap_state(&mut self, state: PageState, cx: &mut Context<Self>) {
        if let Some(page) = &mut self.keymap_page {
            page.state = state;
            cx.notify();
        }
    }

    /// Stops listening and asking: another map, another page or the default values.
    pub(crate) fn reset_keymap_page(&mut self, cx: &mut Context<Self>) {
        self.set_keymap_state(PageState::Idle, cx);
    }

    /// Binds the keys of the settings and gives them to the menus that keep theirs.
    pub(crate) fn apply_keymap_change(&mut self, cx: &mut Context<Self>) {
        apply_keymap(&self.settings.keymap, cx);
        let shortcuts = branch_menu_shortcuts();
        self.branch_menu
            .update(cx, |menu, cx| menu.set_shortcuts(shortcuts, cx));
        cx.notify();
    }
}

/// The keys the branch menu shows.
pub(crate) fn branch_menu_shortcuts() -> telaio_git_ui::BranchMenuShortcuts {
    let hint = |id| Some(keymap::hint(id).into()).filter(|keys: &SharedString| !keys.is_empty());
    telaio_git_ui::BranchMenuShortcuts {
        pull: hint("pull"),
        push: hint("push"),
        new_branch: hint("new_branch"),
    }
}

/// Whether the row of `command` stays with `query` typed: by its name or by its keys.
fn matches(command: &Command, keys: &[String], query: &str) -> bool {
    let query = query.trim().to_lowercase();
    query.is_empty()
        || command.label().to_lowercase().contains(&query)
        || keys
            .iter()
            .any(|keys| keymap::display(keys).to_lowercase().contains(&query))
}

/// The Keyboard page.
pub(crate) fn keymap_sections(
    weak: WeakEntity<AppView>,
    palette: &Palette,
    current: &Keymap,
    page: Option<&KeymapPage>,
    cx: &App,
) -> Vec<AnyElement> {
    let Some(page) = page else {
        return Vec::new();
    };
    let mut maps = SegmentedControl::new("settings-keymap");
    for base in BaseKeymap::ALL {
        let weak = weak.clone();
        maps = maps.item(
            SegmentedItem::new(base.label())
                .selected(base == current.base)
                .on_click(move |window, cx| {
                    let _ = weak.update(cx, |view, cx| {
                        view.reset_keymap_page(cx);
                        view.change(window, cx, |settings| settings.keymap.base = base);
                        view.apply_keymap_change(cx);
                    });
                }),
        );
    }
    let resolved = current.resolve();
    let query = page.search.read(cx).value();
    let mut list = v_flex().mx(px(-ROW_PADDING));
    let mut found = false;
    let mut groups = Group::ALL.to_vec();
    for (command, _) in &resolved {
        if !groups.contains(&command.group) {
            groups.push(command.group);
        }
    }
    for group in groups {
        let rows: Vec<&(&'static Command, Vec<String>)> = (resolved.iter())
            .filter(|(command, keys)| command.group == group && matches(command, keys, &query))
            .collect();
        if rows.is_empty() {
            continue;
        }
        found = true;
        list = list.child(
            div()
                .px(px(ROW_PADDING))
                .pt(px(8.0))
                .pb(px(2.0))
                .child(SectionLabel::new(group.label())),
        );
        for (command, keys) in rows {
            list = list.child(command_row(
                &weak,
                palette,
                current,
                command,
                keys.first().map(String::as_str).unwrap_or_default(),
                &page.state,
                cx,
            ));
        }
    }
    if !found {
        list = list.child(
            div()
                .px(px(ROW_PADDING))
                .py(px(8.0))
                .text_color(palette.fg_subtle)
                .child(t!("keymap.no_match").into_owned()),
        );
    }
    vec![
        v_flex()
            .gap(px(14.0))
            .child(
                LabeledRow::new(t!("keymap.title"), maps).description(current.base.description()),
            )
            .child(text_field(&page.search, cx))
            .child(list)
            .into_any_element(),
    ]
}

/// One action: its name, the arrow back to the map's keys when they are others, and its keys. The
/// one being changed has a note under it.
fn command_row(
    weak: &WeakEntity<AppView>,
    palette: &Palette,
    current: &Keymap,
    command: &'static Command,
    keys: &str,
    state: &PageState,
    cx: &App,
) -> AnyElement {
    let id = command.id;
    let base = current.base_key(command).unwrap_or_default();
    // The keys a plugin suggests may be taken: it did not lose them, it never had them.
    let suggested = (command.plugin.is_some() && keys.is_empty() && !base.is_empty())
        .then(|| match current.custom.contains_key(id) {
            true => None,
            false => current.owner(id, &base),
        })
        .flatten();
    let changed = keys != base && suggested.is_none();
    let (listening, taken) = match state {
        PageState::Listening { id: at, problem } if *at == id => (Some(problem), None),
        PageState::Taken {
            id: at,
            keys,
            owner,
        } if *at == id => (None, Some((keys, owner))),
        _ => (None, None),
    };
    let active = listening.is_some() || taken.is_some();
    let hover = palette.hover;
    let mono = cx.theme().mono_font_family.clone();

    let keys_view = if listening.is_some() {
        let stop = weak.clone();
        div()
            .id(("keymap-listening", 0_usize))
            .h(px(CHIP_HEIGHT + 4.0))
            .px(px(10.0))
            .flex()
            .items_center()
            .rounded(px(6.0))
            .border_1()
            .border_color(palette.accent)
            // Its own background: the halo is painted under the whole box.
            .bg(palette.raised)
            .shadow(telaio_ui::components::input_halo(palette.accent))
            .text_size(px(12.0))
            .text_color(palette.fg_muted)
            .child(t!("keymap.press").into_owned())
            .on_mouse_down_out(move |_, _, cx| {
                let _ = stop.update(cx, |view, cx| view.reset_keymap_page(cx));
            })
            .into_any_element()
    } else {
        // While asking, the keys asked for.
        let shown = taken.map(|(keys, _)| keys.as_str()).unwrap_or(keys);
        let none = shown.is_empty();
        let accent = changed || taken.is_some();
        let listen = weak.clone();
        div()
            .id(SharedString::from(format!("keymap-keys-{id}")))
            .h(px(CHIP_HEIGHT))
            .px(px(8.0))
            .flex()
            .items_center()
            .rounded(px(5.0))
            .border_1()
            .cursor_pointer()
            .whitespace_nowrap()
            .text_size(px(11.5))
            .border_color(match accent {
                true => palette.accent,
                false => palette.border_strong,
            })
            .text_color(match (accent, none) {
                (true, _) => palette.accent_text,
                (false, true) => palette.fg_subtle,
                (false, false) => palette.fg,
            })
            .when(none, |chip| chip.border_dashed())
            .when(!none, |chip| chip.bg(palette.raised).font_family(mono))
            .hover(|chip| chip.border_color(palette.accent))
            .child(match none {
                true => t!("keymap.none").into_owned(),
                false => keymap::display(shown),
            })
            .on_click(move |_, _, cx| {
                let _ = listen.update(cx, |view, cx| {
                    view.set_keymap_state(PageState::Listening { id, problem: None }, cx)
                });
            })
            .into_any_element()
    };

    let back = (changed && !active).then(|| {
        let (weak, base) = (weak.clone(), base.clone());
        let tooltip = match base.is_empty() {
            true => t!("keymap.back_none").into_owned(),
            false => t!("keymap.back", keys = keymap::display(&base)).into_owned(),
        };
        IconButton::new(
            SharedString::from(format!("keymap-back-{id}")),
            IconName::RotateCcw,
        )
        .tooltip(tooltip)
        .on_click(move |_, window, cx| {
            let base = base.clone();
            let _ = weak.update(cx, |view, cx| view.ask_or_assign(id, base, window, cx));
        })
    });

    let note = if let Some(problem) = listening {
        let text = match problem {
            Some(problem) => problem.clone(),
            None => t!("keymap.listening").into_owned(),
        };
        let color = match problem {
            Some(_) => palette.warning,
            None => palette.fg_muted,
        };
        Some(
            div()
                .px(px(ROW_PADDING))
                .pt(px(2.0))
                .pb(px(8.0))
                .text_size(px(12.0))
                .text_color(color)
                .child(text)
                .into_any_element(),
        )
    } else if let Some((keys, owner)) = taken {
        Some(taken_note(weak, palette, id, keys, owner))
    } else {
        suggested.map(|owner| {
            let action = keymap::find(owner.id).map(Command::label);
            let text = t!(
                "keymap.suggested",
                keys = keymap::display(&base),
                action = action.unwrap_or_default()
            );
            div()
                .px(px(ROW_PADDING))
                .pb(px(8.0))
                .text_size(px(12.0))
                .text_color(palette.fg_muted)
                .child(text.into_owned())
                .into_any_element()
        })
    };

    v_flex()
        .child(
            h_flex()
                .h(px(ROW_HEIGHT))
                .flex_none()
                .items_center()
                .gap(px(10.0))
                .px(px(ROW_PADDING))
                .rounded(px(7.0))
                .when(active, |row| row.bg(hover))
                .hover(move |row| row.bg(hover))
                .child(div().flex_1().min_w_0().truncate().child(command.label()))
                .children(back)
                .child(keys_view),
        )
        .children(note)
        .into_any_element()
}

/// "Ctrl+D is already Delete line, which would be left with no shortcut", with its two buttons.
fn taken_note(
    weak: &WeakEntity<AppView>,
    palette: &Palette,
    id: &'static str,
    keys: &str,
    owner: &Owner,
) -> AnyElement {
    let shown = keymap::display(keys);
    let action = keymap::find(owner.id)
        .map(Command::label)
        .unwrap_or_default();
    let text = match owner.keeps_others {
        true => t!("keymap.taken_keeps", keys = shown, action = action),
        false => t!("keymap.taken", keys = shown, action = action),
    }
    .into_owned();
    // The name of the action stands out in the sentence.
    let bold = text.find(&action).map(|start| {
        let style = HighlightStyle {
            font_weight: Some(FontWeight::SEMIBOLD),
            ..HighlightStyle::default()
        };
        (start..start + action.len(), style)
    });
    let (cancel, assign, keys) = (weak.clone(), weak.clone(), keys.to_string());
    h_flex()
        .items_center()
        .gap(px(10.0))
        .mx(px(ROW_PADDING))
        .mt(px(2.0))
        .mb(px(8.0))
        .px(px(12.0))
        .py(px(9.0))
        .rounded(px(8.0))
        .border_1()
        .border_color(palette.warning.opacity(0.45))
        .bg(palette.warning.opacity(0.1))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(StyledText::new(text).with_highlights(bold)),
        )
        .child(
            SecondaryButton::new("keymap-cancel", t!("keymap.cancel")).on_click(move |_, _, cx| {
                let _ = cancel.update(cx, |view, cx| view.reset_keymap_page(cx));
            }),
        )
        .child(
            PrimaryButton::new("keymap-assign", t!("keymap.assign")).on_click(
                move |_, window, cx| {
                    let keys = keys.clone();
                    let _ = assign.update(cx, |view, cx| view.assign_keys(id, keys, window, cx));
                },
            ),
        )
        .into_any_element()
}
