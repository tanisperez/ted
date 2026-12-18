//! Go to symbol (#174), inside the global search: `@` lists the symbols of the open file and `#`
//! those of the whole folder, as in VS Code (design `ted 1.5.0`). `Ctrl+F12` opens the search
//! with `@` and `Ctrl+T` with `#`.
//!
//! `@` parses the open file once, in the background, when the search opens
//! ([`ted_symbols::outline`]), so it works with go to definition off too; moving through its list
//! already shows each symbol in the editor, and closing the search without choosing one puts the
//! editor back where it was. `#` ranks the names of go to definition's index
//! ([`palette::rank_symbols`]) in the background; with go to definition off it says so.

use std::cell::RefCell;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::command::{Command, CommandGroup, CommandItem, CommandState};
use gpui_kit::component::input::InputState;
use gpui_kit::component::*;
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use telaio_editor::views::editor::EditorView;
use telaio_syntax::Symbol;
use telaio_text::Selection;
use telaio_ui::components::MODAL_INNER_RADIUS;

use super::definition::SharedIndex;
use super::root::AppView;
use super::search::{PALETTE_BOTTOM_PADDING, SearchResults, highlighted, render_search_row};
use crate::state::definitions::Location;
use crate::state::palette::{self, Mode, SymbolHit, kind_letter};
use crate::theme::{Palette, PaletteExt};

/// Max height of the list under the search field, as the files' list.
const LIST_HEIGHT: f32 = 440.0;
/// Side of a symbol's kind letter.
const BADGE_SIZE: f32 = 18.0;

/// What `@` and `#` search: the open file and the index, taken when the search opens.
pub(crate) struct SymbolSource {
    /// The open file's name and its symbols, `None` while they are parsed. `None` with no file in
    /// an editor.
    pub(crate) file: Option<(String, Option<Arc<Vec<Symbol>>>)>,
    pub(crate) index: SharedIndex,
    /// Go to definition is on and a folder is open: `#` has an index to search.
    pub(crate) folder_on: bool,
    pub(crate) folder_open: bool,
    /// The open file and the recent ones, which win a tie in `#`.
    pub(crate) open: Option<PathBuf>,
    pub(crate) recents: Vec<PathBuf>,
}

impl SymbolSource {
    /// How many files the index holds, `None` while it is built.
    fn indexed_files(&self) -> Option<usize> {
        let index = self.index.read().ok()?;
        index.as_ref().map(|index| index.file_count())
    }

    fn root(&self) -> Option<PathBuf> {
        let index = self.index.read().ok()?;
        index.as_ref().map(|index| index.root().to_path_buf())
    }
}

/// The editor as it was when the search opened, to put back when the search closes without a
/// symbol chosen after `@` moved it.
pub(crate) struct Preview {
    pub(crate) editor: Option<Entity<EditorView>>,
    /// Where the cursor was, for Back (Alt+Left) after going to a symbol.
    pub(crate) from: Option<Location>,
    selections: Vec<Selection>,
    scroll: (f64, f32),
    moved: bool,
    pub(crate) chosen: bool,
}

pub(crate) type SharedPreview = Rc<RefCell<Preview>>;

impl Preview {
    pub(crate) fn new(
        editor: Option<Entity<EditorView>>,
        from: Option<Location>,
        cx: &App,
    ) -> SharedPreview {
        let (selections, scroll) = editor
            .as_ref()
            .map(|editor| {
                let state = &editor.read(cx).state;
                (state.selections(), (state.scroll_y, state.scroll_x))
            })
            .unwrap_or_default();
        Rc::new(RefCell::new(Preview {
            editor,
            from,
            selections,
            scroll,
            moved: false,
            chosen: false,
        }))
    }

    /// The search closed: without a symbol chosen, the editor goes back to where it was.
    pub(crate) fn closed(preview: &SharedPreview, cx: &mut App) {
        let preview = preview.borrow();
        if preview.chosen || !preview.moved {
            return;
        }
        let Some(editor) = preview.editor.clone() else {
            return;
        };
        let (selections, (scroll_y, scroll_x)) = (preview.selections.clone(), preview.scroll);
        editor.update(cx, |editor, cx| {
            editor.state.set_selections(&selections);
            editor.state.scroll_y = scroll_y;
            editor.state.scroll_x = scroll_x;
            cx.notify();
        });
    }

    /// Shows `range` of the editor, selected, without taking the focus from the search.
    fn show(preview: &SharedPreview, range: Range<usize>, cx: &mut App) {
        let Some(editor) = preview.borrow().editor.clone() else {
            return;
        };
        preview.borrow_mut().moved = true;
        editor.update(cx, |editor, cx| {
            let len = editor.state.buffer.len();
            editor.state.set_selection(Selection {
                anchor: range.start.min(len),
                head: range.end.min(len),
            });
            editor.state.center_cursor();
            cx.notify();
        });
    }
}

/// One row of the list.
#[derive(Clone)]
struct SymbolRow {
    letter: char,
    /// The signature (`place(Cart)`) or the name; the matched chars are those of the name.
    label: String,
    positions: Vec<usize>,
    /// The type it is declared in.
    container: Option<String>,
    /// `line 14` for `@`, the file for `#`.
    place: String,
    /// The file (`None` for `@`: the open editor) and the byte range of the name.
    path: Option<PathBuf>,
    range: Range<usize>,
}

/// The rows of `@`, and how many symbols the file has.
fn file_rows(outline: &[Symbol], query: &str) -> (Vec<SymbolRow>, usize) {
    let names: Vec<String> = outline.iter().map(|symbol| symbol.name.clone()).collect();
    let rows = palette::rank_labels(query, &names)
        .into_iter()
        .map(|found| {
            let symbol = &outline[found.index];
            SymbolRow {
                letter: kind_letter(symbol.kind),
                label: symbol.signature.clone(),
                positions: found.positions,
                container: symbol.container.clone(),
                place: t!("search.line", line = symbol.line + 1).into_owned(),
                path: None,
                range: symbol.name_range.clone(),
            }
        })
        .collect();
    (rows, outline.len())
}

/// The rows of `#`.
fn folder_rows(hits: &[SymbolHit], root: Option<&Path>) -> Vec<SymbolRow> {
    hits.iter()
        .map(|hit| {
            let target = &hit.target;
            let place = root
                .and_then(|root| target.path.strip_prefix(root).ok())
                .unwrap_or(&target.path)
                .to_string_lossy()
                .replace('\\', "/");
            SymbolRow {
                letter: kind_letter(target.kind),
                label: target.signature.clone(),
                positions: hit.positions.clone(),
                container: target.container.clone(),
                place,
                path: Some(target.path.clone()),
                range: target.name_range.clone(),
            }
        })
        .collect()
}

/// The list of `@` or `#` under the search field, rebuilt on every repaint.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_symbols(
    mode: Mode,
    query: &str,
    weak: &WeakEntity<AppView>,
    command_state: &Entity<CommandState>,
    search_input: &Entity<InputState>,
    results: &Entity<SearchResults>,
    preview: &SharedPreview,
    cx: &mut App,
) -> AnyElement {
    let palette = cx.palette();
    let state = results.read(cx);
    let source = &state.symbols;
    let typed = !palette::normalize_query(query).is_empty();
    let (rows, heading, empty, footer) = match mode {
        Mode::FileSymbols => match &source.file {
            None => (
                Vec::new(),
                None,
                t!("search.no_file").into_owned(),
                file_hints(),
            ),
            Some((_, None)) => (Vec::new(), None, String::new(), file_hints()),
            Some((name, Some(outline))) => {
                let (rows, total) = file_rows(outline, query);
                let count = match typed {
                    true => t!("search.count_of", shown = rows.len(), total = total).into_owned(),
                    false => total.to_string(),
                };
                let heading = format!("{} · {count}", t!("search.file_symbols", file = name));
                (
                    rows,
                    Some(heading),
                    t!("search.no_symbols").into_owned(),
                    file_hints(),
                )
            }
        },
        _ => {
            let indexed = source.indexed_files();
            let footer = folder_hints(indexed);
            if !source.folder_open {
                (
                    Vec::new(),
                    None,
                    t!("search.symbols_no_folder").into_owned(),
                    footer,
                )
            } else if !source.folder_on {
                (
                    Vec::new(),
                    None,
                    t!("search.symbols_off").into_owned(),
                    footer,
                )
            } else if !typed {
                (
                    Vec::new(),
                    None,
                    t!("search.symbols_type").into_owned(),
                    footer,
                )
            } else {
                match state.folder_hits() {
                    None => (
                        Vec::new(),
                        None,
                        t!("search.symbols_indexing").into_owned(),
                        footer,
                    ),
                    Some(hits) => {
                        let rows = folder_rows(hits, source.root().as_deref());
                        let heading = format!("{} · {}", t!("search.folder_symbols"), rows.len());
                        (rows, Some(heading), t!("search.empty").into_owned(), footer)
                    }
                }
            }
        }
    };

    let mut group = CommandGroup::new();
    if let Some(heading) = heading {
        group = group.label(heading);
    }
    for row in &rows {
        let row = row.clone();
        let row_palette = palette.clone();
        group = group.item(CommandItem::new().child(move |_, _| render_row(&row, &row_palette)));
    }
    let search_input = search_input.clone();
    let footer_palette = palette.clone();
    let targets: Vec<(Option<PathBuf>, Range<usize>)> = rows
        .iter()
        .map(|row| (row.path.clone(), row.range.clone()))
        .collect();
    let select_targets = targets.clone();
    let select_preview = preview.clone();
    let confirm_preview = preview.clone();
    let weak = weak.clone();
    Command::new(command_state)
        .bordered(false)
        .filterable(false)
        .searchable(false)
        // Rounded at the bottom too, with the room under the footer as the list's own padding, as
        // Ctrl+K (#187): with only the top rounded the card's corners showed a square strip.
        .rounded(px(MODAL_INNER_RADIUS))
        .pb(px(PALETTE_BOTTOM_PADDING))
        .max_h(px(LIST_HEIGHT))
        .header(move |_, _, cx| render_search_row(&search_input, cx))
        .empty(move |_, _, _| {
            div()
                .py_4()
                .px_4()
                .flex()
                .justify_center()
                .text_center()
                .child(empty.clone())
        })
        .footer(move |_, _, _| render_footer(&footer, &footer_palette))
        .group(group)
        .on_select(move |index_path, _window, cx| {
            // `@` shows each symbol as the selection moves; `#` waits for Enter.
            if mode == Mode::FileSymbols
                && let Some((None, range)) = select_targets.get(index_path.row)
            {
                Preview::show(&select_preview, range.clone(), cx);
            }
        })
        .on_confirm(move |index_path, window, cx| {
            let Some((path, range)) = targets.get(index_path.row).cloned() else {
                return;
            };
            let (editor, from) = {
                let mut preview = confirm_preview.borrow_mut();
                preview.chosen = true;
                (preview.editor.clone(), preview.from.clone())
            };
            window.close_dialog(cx);
            let _ = weak.update(cx, |view, cx| {
                view.go_to_symbol(from, path, editor, range, window, cx)
            });
        })
        .into_any_element()
}

/// The keys of `@`.
fn file_hints() -> Vec<(String, String)> {
    vec![
        ("↑↓".into(), t!("search.hint_browse").into_owned()),
        ("Enter".into(), t!("search.hint_go").into_owned()),
        ("Esc".into(), t!("search.hint_back").into_owned()),
        (String::new(), t!("search.hint_clear_at").into_owned()),
    ]
}

/// The keys of `#`, and how many files the index holds.
fn folder_hints(indexed: Option<usize>) -> Vec<(String, String)> {
    let mut hints = vec![
        ("↑↓".into(), t!("search.hint_move").into_owned()),
        ("Enter".into(), t!("search.hint_open").into_owned()),
    ];
    if let Some(count) = indexed {
        let count = telaio_app::number::format_integer(count as u64);
        hints.push((
            String::new(),
            t!("search.indexed_files", count = count).into_owned(),
        ));
    }
    hints
}

fn render_footer(hints: &[(String, String)], palette: &Palette) -> AnyElement {
    h_flex()
        .px_3()
        .pt_2()
        .gap(px(12.0))
        .text_size(px(12.0))
        .text_color(palette.fg_subtle)
        .children(hints.iter().map(|(key, label)| {
            h_flex()
                .gap(px(4.0))
                .when(!key.is_empty(), |hint| {
                    hint.child(
                        // A key of symbols (the arrows) shows each one apart: drawn together the
                        // two arrows touched.
                        h_flex()
                            .px(px(4.0))
                            .gap(px(3.0))
                            .rounded(px(3.0))
                            .bg(palette.keycap)
                            .text_color(palette.fg_muted)
                            .map(|keycap| match key.chars().all(|c| !c.is_alphanumeric()) {
                                true => keycap.children(key.chars().map(|c| c.to_string())),
                                false => keycap.child(key.clone()),
                            }),
                    )
                })
                .child(label.clone())
        }))
        .into_any_element()
}

/// A row: the kind's letter, the signature with the matched chars in `accent_text`, the type it
/// is in and, at the right, its line or its file.
fn render_row(row: &SymbolRow, palette: &Palette) -> AnyElement {
    let (fg, bg) = match row.letter {
        'M' => (palette.accent_text, palette.accent_subtle),
        'F' => (palette.warning, palette.warning_subtle),
        _ => (palette.info, palette.info_subtle),
    };
    let detail = match &row.container {
        Some(container) => format!("{container} · {}", row.place),
        None => row.place.clone(),
    };
    h_flex()
        .w_full()
        .items_center()
        .gap(px(8.0))
        .child(
            div()
                .flex_none()
                .size(px(BADGE_SIZE))
                .rounded(px(4.0))
                .bg(bg)
                .text_color(fg)
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .flex()
                .items_center()
                .justify_center()
                .child(row.letter.to_string()),
        )
        .child(
            div()
                .flex_none()
                .max_w(px(300.0))
                .truncate()
                .child(highlighted(&row.label, &row.positions, palette.accent_text)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(12.0))
                .text_color(palette.fg_subtle)
                .child(detail),
        )
        .into_any_element()
}

impl AppView {
    /// What `@` and `#` search, for a search opening now.
    pub(crate) fn symbol_source(
        &self,
        folder_open: bool,
        editor: Option<&Entity<EditorView>>,
        cx: &App,
    ) -> SymbolSource {
        let file = editor.map(|editor| {
            let state = &editor.read(cx).state;
            let name = state.path.as_deref().and_then(Path::file_name).map_or_else(
                || t!("search.untitled").into_owned(),
                |name| name.to_string_lossy().into_owned(),
            );
            (name, None)
        });
        SymbolSource {
            file,
            index: Arc::clone(&self.definitions.index),
            folder_on: folder_open
                && self.feature_on(crate::state::features::Feature::GoToDefinition),
            folder_open,
            open: editor.and_then(|editor| editor.read(cx).state.path.clone()),
            recents: self.recents.files.clone(),
        }
    }

    /// Parses the open file in the background for `@`: a few milliseconds, once per search.
    pub(crate) fn outline_in_background(
        &self,
        editor: Option<&Entity<EditorView>>,
        results: &Entity<SearchResults>,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = editor else {
            return;
        };
        let (text, language) = {
            let editor = editor.read(cx);
            (editor.text(), editor.state.syntax.language)
        };
        let results = results.downgrade();
        cx.spawn(async move |_, cx| {
            let outline = cx
                .background_spawn(async move { ted_symbols::outline(language, &text) })
                .await;
            let _ = results.update(cx, |results, cx| {
                if let Some((_, symbols)) = &mut results.symbols.file {
                    *symbols = Some(Arc::new(outline));
                }
                cx.notify();
            });
        })
        .detach();
    }
}
