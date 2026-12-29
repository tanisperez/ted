//! The shortcuts listed in the keyboard shortcuts cheat sheet, grouped by area, with their
//! translated labels and the keys to show as chips. The keys that can be changed come from the
//! keymap (`state/keymap.rs`); a new command gets a row here.
//! telaio's `open_shortcuts_dialog` renders it; this module is plain data, unit tested without a
//! window.

use rust_i18n::t;
use telaio_ui::components::{MODIFIER_KEY, Shortcut, ShortcutGroup};

use super::keymap;

/// The Alt key as macOS names it.
#[cfg(target_os = "macos")]
const ALT: &str = "Option";
#[cfg(not(target_os = "macos"))]
const ALT: &str = "Alt";

/// The row of a command of the keymap, with the keys it has now.
fn command(id: &str) -> Shortcut {
    let keys = keymap::chips(id);
    let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
    Shortcut::new(t!(format!("shortcuts.action.{id}")), &keys)
}

/// Every shortcut, grouped, without the commands left with no keys. Built each time the cheat sheet
/// opens, so it follows the language and the keymap.
pub fn groups() -> Vec<ShortcutGroup> {
    let modifier = MODIFIER_KEY;
    let row = |key: &str, keys: &[&str]| Shortcut::new(t!(key), keys);
    let mut groups = vec![
        ShortcutGroup {
            title: t!("shortcuts.group.files").to_string(),
            shortcuts: vec![
                command("new_file"),
                command("new_window"),
                command("open_file"),
                command("open_folder"),
                row("shortcuts.action.save", &[modifier, "S"]),
                command("close_tab"),
                command("next_tab"),
                command("previous_tab"),
                command("copy_path"),
                command("reveal"),
                command("reveal_in_explorer"),
            ],
        },
        ShortcutGroup {
            title: t!("shortcuts.group.window").to_string(),
            shortcuts: vec![
                command("search"),
                command("switcher"),
                Shortcut::open_sheet(),
                command("settings"),
                command("tab_menu"),
                command("toggle_explorer"),
                command("toggle_git"),
                command("zoom_in"),
                command("zoom_out"),
                command("zoom_reset"),
            ],
        },
        ShortcutGroup {
            title: t!("shortcuts.group.editor").to_string(),
            shortcuts: vec![
                command("goto"),
                row("shortcuts.action.undo", &[modifier, "Z"]),
                row("shortcuts.action.redo", &[modifier, "Shift", "Z"]),
                command("select_line"),
                command("duplicate_line"),
                command("delete_line"),
                command("move_line_up"),
                command("move_line_down"),
                command("toggle_comment"),
                command("line_below"),
                command("line_above"),
                command("indent_line"),
                command("outdent_line"),
                command("toggle_wrap"),
                command("fold"),
                command("unfold"),
                command("change_language"),
                command("go_to_definition"),
                row(
                    "shortcuts.action.go_to_definition",
                    &[modifier, &t!("shortcuts.key.click")],
                ),
                command("go_to_implementations"),
                command("find_usages"),
                command("file_symbols"),
                command("complete"),
                command("format_file"),
                command("folder_symbols"),
                command("navigate_back"),
                command("navigate_forward"),
                command("markdown_view"),
            ],
        },
        ShortcutGroup {
            title: t!("shortcuts.group.cursors").to_string(),
            shortcuts: vec![
                row(
                    "shortcuts.action.add_cursor",
                    &[ALT, &t!("shortcuts.key.click")],
                ),
                row(
                    "shortcuts.action.column_selection",
                    &[&t!("shortcuts.key.middle_drag")],
                ),
                command("next_occurrence"),
                command("unselect_occurrence"),
                row("shortcuts.action.one_cursor", &["Esc"]),
            ],
        },
        ShortcutGroup {
            title: t!("shortcuts.group.find").to_string(),
            shortcuts: vec![
                command("find"),
                command("replace"),
                command("find_next"),
                command("find_previous"),
                row("shortcuts.action.match_case", &[ALT, "C"]),
                row("shortcuts.action.whole_word", &[ALT, "W"]),
                row("shortcuts.action.regex", &[ALT, "X"]),
                command("find_in_files"),
                command("replace_in_files"),
            ],
        },
        ShortcutGroup {
            title: t!("shortcuts.group.git").to_string(),
            shortcuts: vec![
                row("shortcuts.action.commit", &[modifier, "\u{21b5}"]),
                command("pull"),
                command("push"),
                command("new_branch"),
                row("shortcuts.action.next_change", &["F7"]),
                row("shortcuts.action.previous_change", &["Shift", "F7"]),
                row("shortcuts.action.open_change", &["F4"]),
            ],
        },
    ];
    for group in &mut groups {
        group.shortcuts.retain(|shortcut| !shortcut.keys.is_empty());
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_group_and_shortcut_has_text_and_keys() {
        let groups = groups();
        assert_eq!(groups.len(), 6);
        for group in &groups {
            assert!(!group.title.is_empty());
            assert!(!group.shortcuts.is_empty());
            for shortcut in &group.shortcuts {
                assert!(!shortcut.label.is_empty());
                assert!(
                    !shortcut.label.starts_with("shortcuts."),
                    "{}",
                    shortcut.label
                );
                assert!(shortcut.keys.iter().all(|key| !key.is_empty()));
            }
        }
    }

    #[test]
    fn every_command_of_the_keymap_has_a_row() {
        let labels: Vec<String> = groups()
            .into_iter()
            .flat_map(|group| group.shortcuts)
            .map(|shortcut| shortcut.label)
            .collect();
        for command in keymap::COMMANDS {
            assert!(labels.contains(&command.label()), "{}", command.id);
        }
    }
}
