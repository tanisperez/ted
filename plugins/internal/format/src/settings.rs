//! The settings of Format the file, kept in its table of `settings.toml`:
//!
//! ```toml
//! [features.format]
//! enabled = true
//! on_save = false
//!
//! [features.format.commands]
//! rust = "rustfmt --edition 2024 --emit stdout"
//! javascript = "prettier --stdin-filepath {file}"
//! ```

use telaio_syntax::Language;

/// A row of the formatters table: one or more languages of telaio-syntax that share a formatter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FormatLanguage {
    Rust,
    /// JavaScript, TypeScript, JSON and CSS: prettier.
    Web,
    Python,
    Xml,
    Shell,
    Java,
    Kotlin,
    Toml,
    Yaml,
    Markdown,
    Html,
}

impl FormatLanguage {
    /// In the order the table and the Add language menu list them.
    pub const ALL: [FormatLanguage; 11] = [
        FormatLanguage::Rust,
        FormatLanguage::Web,
        FormatLanguage::Python,
        FormatLanguage::Xml,
        FormatLanguage::Shell,
        FormatLanguage::Html,
        FormatLanguage::Java,
        FormatLanguage::Kotlin,
        FormatLanguage::Markdown,
        FormatLanguage::Toml,
        FormatLanguage::Yaml,
    ];

    /// The rows the table starts with (design `ted 1.5.0`).
    pub const DEFAULTS: [FormatLanguage; 5] = [
        FormatLanguage::Rust,
        FormatLanguage::Web,
        FormatLanguage::Python,
        FormatLanguage::Xml,
        FormatLanguage::Shell,
    ];

    /// Its key in `[features.format.commands]`.
    pub fn key(self) -> &'static str {
        match self {
            FormatLanguage::Rust => "rust",
            FormatLanguage::Web => "javascript",
            FormatLanguage::Python => "python",
            FormatLanguage::Xml => "xml",
            FormatLanguage::Shell => "shell",
            FormatLanguage::Java => "java",
            FormatLanguage::Kotlin => "kotlin",
            FormatLanguage::Toml => "toml",
            FormatLanguage::Yaml => "yaml",
            FormatLanguage::Markdown => "markdown",
            FormatLanguage::Html => "html",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            FormatLanguage::Rust => "Rust",
            FormatLanguage::Web => "JS, TS, JSON, CSS",
            FormatLanguage::Python => "Python",
            FormatLanguage::Xml => "XML, Maven POM",
            FormatLanguage::Shell => "Shell",
            FormatLanguage::Java => "Java",
            FormatLanguage::Kotlin => "Kotlin",
            FormatLanguage::Toml => "TOML",
            FormatLanguage::Yaml => "YAML",
            FormatLanguage::Markdown => "Markdown",
            FormatLanguage::Html => "HTML",
        }
    }

    /// The languages of telaio-syntax it formats.
    pub fn languages(self) -> &'static [Language] {
        match self {
            FormatLanguage::Rust => &[Language::Rust],
            FormatLanguage::Web => &[
                Language::JavaScript,
                Language::TypeScript,
                Language::Tsx,
                Language::Json,
                Language::Css,
            ],
            FormatLanguage::Python => &[Language::Python],
            FormatLanguage::Xml => &[Language::Xml],
            FormatLanguage::Shell => &[Language::Shell],
            FormatLanguage::Java => &[Language::Java],
            FormatLanguage::Kotlin => &[Language::Kotlin],
            FormatLanguage::Toml => &[Language::Toml],
            FormatLanguage::Yaml => &[Language::Yaml],
            FormatLanguage::Markdown => &[Language::Markdown],
            FormatLanguage::Html => &[Language::Html],
        }
    }

    /// The row a file of `language` belongs to.
    pub fn of(language: Language) -> Option<FormatLanguage> {
        FormatLanguage::ALL
            .into_iter()
            .find(|row| row.languages().contains(&language))
    }

    /// The command a new row starts with: the usual formatter of the language.
    pub fn default_command(self) -> &'static str {
        match self {
            FormatLanguage::Rust => "rustfmt --edition 2024 --emit stdout",
            FormatLanguage::Web
            | FormatLanguage::Yaml
            | FormatLanguage::Markdown
            | FormatLanguage::Html => "prettier --stdin-filepath {file}",
            FormatLanguage::Python => "ruff format -",
            FormatLanguage::Xml => "xmllint --format -",
            FormatLanguage::Shell => "shfmt",
            FormatLanguage::Java => "google-java-format -",
            FormatLanguage::Kotlin => "ktfmt -",
            FormatLanguage::Toml => "taplo fmt -",
        }
    }
}

/// Format on save and the formatters table.
#[derive(Debug, Clone, PartialEq)]
pub struct FormatSettings {
    /// Format the file each time it is saved.
    pub on_save: bool,
    /// The formatters table, in the order of [`FormatLanguage::ALL`].
    pub commands: Vec<(FormatLanguage, String)>,
}

impl Default for FormatSettings {
    fn default() -> Self {
        FormatSettings {
            on_save: false,
            commands: FormatLanguage::DEFAULTS
                .iter()
                .map(|row| (*row, row.default_command().to_string()))
                .collect(),
        }
    }
}

impl FormatSettings {
    /// Reads them from their table. What is missing or of the wrong type keeps its default.
    pub fn read(table: &toml::Table) -> FormatSettings {
        let mut settings = FormatSettings::default();
        if let Some(on) = table.get("on_save").and_then(toml::Value::as_bool) {
            settings.on_save = on;
        }
        if let Some(commands) = table.get("commands").and_then(toml::Value::as_table) {
            settings.commands = FormatLanguage::ALL
                .into_iter()
                .filter_map(|row| {
                    let command = commands.get(row.key())?.as_str()?;
                    Some((row, command.to_string()))
                })
                .collect();
        }
        settings
    }

    /// Writes them in their table.
    pub fn write(&self, table: &mut toml::Table) {
        table.insert("on_save".into(), self.on_save.into());
        let mut commands = toml::Table::new();
        for (row, command) in &self.commands {
            commands.insert(row.key().into(), command.clone().into());
        }
        table.insert("commands".into(), toml::Value::Table(commands));
    }

    /// The formatter of a file of `language`: `None` when the language has no row or its command
    /// is empty.
    pub fn command(&self, language: Language) -> Option<&str> {
        self.row_command(FormatLanguage::of(language)?)
            .filter(|command| !command.trim().is_empty())
    }

    pub(crate) fn row_command(&self, row: FormatLanguage) -> Option<&str> {
        self.commands
            .iter()
            .find(|(item, _)| *item == row)
            .map(|(_, command)| command.as_str())
    }

    /// Adds `row` with its usual formatter. Nothing when it is already in the table.
    pub(crate) fn add(&mut self, row: FormatLanguage) {
        if self.row_command(row).is_some() {
            return;
        }
        self.commands.push((row, row.default_command().to_string()));
        self.commands
            .sort_by_key(|(row, _)| FormatLanguage::ALL.iter().position(|item| item == row));
    }

    pub(crate) fn remove(&mut self, row: FormatLanguage) {
        self.commands.retain(|(item, _)| *item != row);
    }

    pub(crate) fn set(&mut self, row: FormatLanguage, command: String) {
        if let Some((_, current)) = self.commands.iter_mut().find(|(item, _)| *item == row) {
            *current = command;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn the_table_starts_with_the_design_rows() {
        let settings = FormatSettings::default();
        let rows: Vec<&str> = settings.commands.iter().map(|(row, _)| row.key()).collect();
        assert_eq!(rows, ["rust", "javascript", "python", "xml", "shell"]);
        assert_eq!(FormatLanguage::of(Language::Tsx), Some(FormatLanguage::Web));
        assert_eq!(FormatLanguage::of(Language::Log), None);
    }

    #[test]
    fn a_formatter_per_language() {
        let mut settings = FormatSettings::default();
        assert!(!settings.on_save);
        assert_eq!(
            settings.command(Language::Tsx),
            Some("prettier --stdin-filepath {file}")
        );
        assert_eq!(settings.command(Language::Java), None);
        settings.set(FormatLanguage::Rust, "  ".into());
        assert_eq!(settings.command(Language::Rust), None);
    }

    #[test]
    fn they_come_back_as_they_were_written() {
        let mut settings = FormatSettings {
            on_save: true,
            ..Default::default()
        };
        settings.add(FormatLanguage::Toml);
        settings.remove(FormatLanguage::Shell);
        settings.set(FormatLanguage::Rust, "rustfmt".into());
        let mut table = toml::Table::new();
        settings.write(&mut table);
        assert_eq!(FormatSettings::read(&table), settings);
        assert_eq!(
            FormatSettings::read(&toml::Table::new()),
            FormatSettings::default()
        );
    }
}
