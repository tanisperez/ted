use ted_plugin_api::{Action, Empty, File, Icon, Item, Panel, Plugin, Ted};

#[derive(Default)]
struct MyPlugin;

impl Plugin for MyPlugin {
    /// What the panel shows. ted asks again when a README changes.
    fn panel(&mut self, _panel: &str, ted: &mut Ted) -> Panel {
        let mut panel = Panel::default();
        for file in &ted.folder().files {
            let headings = headings(file);
            if !headings.is_empty() {
                panel.heading(Icon::Book, &file.path, "");
            }
            for (line, text) in headings {
                panel.item(Item::new(text).action(Action::open_at(&file.path, line)));
            }
        }
        if panel.rows.is_empty() {
            return Panel::empty(Empty::new(Icon::Book, "No headings"));
        }
        panel
    }
}

/// The headings of a Markdown file, with their lines from 1.
fn headings(file: &File) -> Vec<(usize, &str)> {
    (file.text.lines().enumerate())
        .filter_map(|(index, line)| {
            let text = line.trim_start_matches('#');
            let is_heading = text.len() < line.len() && text.starts_with(' ');
            is_heading.then(|| (index + 1, text.trim()))
        })
        .collect()
}

ted_plugin_api::export!(MyPlugin);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_headings_and_their_lines() {
        let file = File::new("README.md", "# Shop\n\n#not one\n## Orders\n");
        assert_eq!(headings(&file), [(1, "Shop"), (4, "Orders")]);
    }
}
