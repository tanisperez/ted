//! The Markdown preview, an internal plugin of ted: the preview of a document and its view, the split
//! with the editor and the settings. The tabs and which document has a preview are ted's.

mod mermaid;
mod preview;
mod split;
mod view;

use gpui_kit::component::switch::Switch;
use gpui_kit::*;
use rust_i18n::t;
use telaio_ui::Palette;
use telaio_ui::components::{LabeledRow, SegmentedControl, SegmentedItem, switch_halo};

pub use preview::MarkdownPreview;
pub use split::{MarkdownSplit, markdown_document, set_view};
pub use view::MarkdownView;

rust_i18n::i18n!("locales", fallback = "en");

/// What the tab of a preview says after the name.
pub fn tab_detail() -> String {
    t!("markdown.tab_detail").into_owned()
}

/// "1,234 words", for the status bar.
pub fn words_label(words: usize) -> String {
    match words {
        1 => t!("markdown.word").into_owned(),
        count => t!(
            "markdown.words",
            count = telaio_app::number::format_integer(count as u64)
        )
        .into_owned(),
    }
}

/// Its rows in the Features page: the view a Markdown file opens with, and whether the preview
/// follows the editor.
pub fn settings_rows(
    current: MarkdownView,
    sync_scroll: bool,
    palette: &Palette,
    on_view: impl Fn(MarkdownView, &mut Window, &mut App) + Clone + 'static,
    on_sync_scroll: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> Vec<AnyElement> {
    let mut views = SegmentedControl::new("settings-markdown-view");
    for view in MarkdownView::ALL {
        let on_view = on_view.clone();
        views = views.item(
            SegmentedItem::new(view.label())
                .selected(view == current)
                .on_click(move |window, cx| on_view(view, window, cx)),
        );
    }
    let id = "settings-markdown-sync";
    let sync = Switch::new(id)
        .checked(sync_scroll)
        .on_click(move |on, window, cx| on_sync_scroll(*on, window, cx));
    vec![
        LabeledRow::new(t!("markdown.settings.view"), views).into_any_element(),
        LabeledRow::new(
            t!("markdown.settings.sync_scroll"),
            switch_halo(SharedString::from(format!("{id}-halo")), sync, palette).into_any_element(),
        )
        .description(t!("markdown.settings.sync_scroll_description"))
        .into_any_element(),
    ]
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
