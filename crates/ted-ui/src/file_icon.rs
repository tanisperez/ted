//! The kind of a file by its name, for the icon of the explorer (#108). Only the name is read,
//! never the file: the explorer shows thousands of rows and this runs for every visible one on
//! each render, so it is a couple of string comparisons.

use std::sync::{PoisonError, RwLock};

use gpui_kit::Hsla;
use gpui_kit::assets::IconName;
use telaio_ui::Palette;

/// What a file holds, as far as its icon goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    /// Source code of a programming language.
    Code,
    /// Java source (#193): its own icon, Lucide's coffee cup.
    Java,
    /// An Avro schema, `.avsc` (#183): JSON with braces for an icon.
    Avro,
    /// HTML, CSS and their relatives.
    Web,
    /// Markdown, plain text, reStructuredText.
    Text,
    /// Data and configuration: JSON, TOML, YAML, XML, ini, `.editorconfig`.
    Data,
    /// Shell scripts, batch files, Makefiles, Dockerfiles.
    Script,
    Image,
    Archive,
    /// Lock files (`Cargo.lock`, `package-lock.json`).
    Lock,
    /// A Maven `pom.xml` (#177).
    Maven,
    /// A GitLab CI pipeline, `.gitlab-ci.yml` (#178).
    GitLabCi,
    /// Anything else, logs included.
    Other,
}

/// The names of the files of the plugins' languages, in lowercase (`.pli` for an extension), with
/// their kind.
static ADDED: RwLock<Vec<(String, FileKind)>> = RwLock::new(Vec::new());

/// Sets the kinds of the files of the plugins' languages, instead of the ones before.
pub fn set_added_kinds(kinds: Vec<(String, FileKind)>) {
    *ADDED.write().unwrap_or_else(PoisonError::into_inner) = kinds;
}

/// The kind of the file named `name` (no folder). ted's own kinds go before the plugins'.
pub fn file_kind(name: &str) -> FileKind {
    match built_in_kind(name) {
        FileKind::Other => added_kind(name),
        kind => kind,
    }
}

fn added_kind(name: &str) -> FileKind {
    let added = ADDED.read().unwrap_or_else(PoisonError::into_inner);
    if added.is_empty() {
        return FileKind::Other;
    }
    let lower = name.to_lowercase();
    let extension = lower.rfind('.').map(|dot| &lower[dot..]);
    added
        .iter()
        .find(|(listed, _)| *listed == lower || Some(listed.as_str()) == extension)
        .map_or(FileKind::Other, |(_, kind)| *kind)
}

fn built_in_kind(name: &str) -> FileKind {
    let lower = name.to_ascii_lowercase();
    match lower.as_str() {
        "makefile" | "gnumakefile" | "dockerfile" | "containerfile" | "justfile" | "pkgbuild" => {
            return FileKind::Script;
        }
        ".editorconfig" | ".gitignore" | ".gitattributes" | ".gitmodules" | ".dockerignore"
        | ".env" | ".npmrc" | "license" | "notice" | "readme" | "authors" | "changelog" => {
            return if lower.starts_with('.') {
                FileKind::Data
            } else {
                FileKind::Text
            };
        }
        "pom.xml" => return FileKind::Maven,
        _ => {}
    }
    if lower.ends_with(".gitlab-ci.yml") || lower.ends_with(".gitlab-ci.yaml") {
        return FileKind::GitLabCi;
    }
    if lower.ends_with(".lock") || lower == "package-lock.json" || lower == "pnpm-lock.yaml" {
        return FileKind::Lock;
    }
    for archive in [".tar.gz", ".tar.xz", ".tar.bz2", ".tar.zst"] {
        if lower.ends_with(archive) {
            return FileKind::Archive;
        }
    }
    let Some((_, extension)) = lower.rsplit_once('.') else {
        return FileKind::Other;
    };
    match extension {
        "java" => FileKind::Java,
        "avsc" => FileKind::Avro,
        "rs" | "py" | "pyi" | "pyw" | "js" | "mjs" | "cjs" | "jsx" | "ts" | "tsx" | "mts"
        | "cts" | "go" | "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hh" | "hxx" | "kt" | "kts"
        | "scala" | "swift" | "m" | "mm" | "cs" | "fs" | "vb" | "rb" | "php" | "lua" | "dart"
        | "zig" | "nim" | "hs" | "ml" | "mli" | "ex" | "exs" | "erl" | "clj" | "cljs" | "elm"
        | "jl" | "r" | "pl" | "pm" | "groovy" | "gradle" | "sql" | "proto" | "graphql" | "gql"
        | "vue" | "svelte" | "astro" | "sol" | "v" | "d" | "pas" | "f90" | "asm" | "s" | "wgsl"
        | "glsl" | "hlsl" => FileKind::Code,
        "html" | "htm" | "xhtml" | "css" | "scss" | "sass" | "less" | "jsp" | "jspf" => {
            FileKind::Web
        }
        "md" | "markdown" | "mdown" | "mdx" | "txt" | "rst" | "adoc" | "org" | "tex" => {
            FileKind::Text
        }
        "json" | "jsonc" | "json5" | "toml" | "yaml" | "yml" | "xml" | "xsd" | "xsl" | "xslt"
        | "plist" | "ini" | "cfg" | "conf" | "properties" | "env" | "csv" | "tsv" | "csproj"
        | "props" | "targets" | "xaml" | "webmanifest" | "geojson" | "rss" | "svg" => {
            FileKind::Data
        }
        "sh" | "bash" | "zsh" | "fish" | "ksh" | "bat" | "cmd" | "ps1" | "psm1" | "psd1" | "mk"
        | "mak" | "nu" => FileKind::Script,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" | "icns" | "tif" | "tiff"
        | "avif" | "heic" => FileKind::Image,
        "zip" | "tar" | "gz" | "tgz" | "xz" | "bz2" | "zst" | "7z" | "rar" | "jar" | "war"
        | "deb" | "rpm" | "dmg" | "iso" | "apk" | "appimage" => FileKind::Archive,
        _ => FileKind::Other,
    }
}

/// The icon of a file of `kind` and its color, as in the design (#108): code in `warning`, text
/// in `info`, data and configuration in `accent_text`, scripts in `success`, images in `danger`,
/// the rest in `fg_subtle`.
pub fn file_icon(kind: FileKind, palette: &Palette) -> (IconName, Hsla) {
    match kind {
        FileKind::Code => (IconName::FileCode, palette.warning),
        FileKind::Web => (IconName::FileCode, palette.warning),
        // As the 1.6.0 design: Lucide's coffee cup for Java and braces for Avro, no brand logos.
        FileKind::Java => (IconName::Coffee, palette.warning),
        FileKind::Avro => (IconName::FileBraces, palette.accent_text),
        // As the design: Lucide's package and workflow, no brand logos.
        FileKind::Maven => (IconName::Package, palette.danger),
        FileKind::GitLabCi => (IconName::Workflow, palette.success),
        FileKind::Text => (IconName::FileText, palette.info),
        FileKind::Data => (IconName::FileCog, palette.accent_text),
        FileKind::Script => (IconName::FileTerminal, palette.success),
        FileKind::Image => (IconName::FileImage, palette.danger),
        FileKind::Archive => (IconName::FileArchive, palette.fg_muted),
        FileKind::Lock => (IconName::FileLock, palette.fg_subtle),
        FileKind::Other => (IconName::File, palette.fg_subtle),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn kinds_by_extension() {
        assert_eq!(file_kind("main.rs"), FileKind::Code);
        assert_eq!(file_kind("OrderService.java"), FileKind::Java);
        assert_eq!(file_kind("order.avsc"), FileKind::Avro);
        assert_eq!(file_kind("App.TSX"), FileKind::Code);
        assert_eq!(file_kind("index.html"), FileKind::Web);
        assert_eq!(file_kind("README.md"), FileKind::Text);
        assert_eq!(file_kind("Cargo.toml"), FileKind::Data);
        assert_eq!(file_kind("install.sh"), FileKind::Script);
        assert_eq!(file_kind("logo.png"), FileKind::Image);
        assert_eq!(file_kind("ted.tar.gz"), FileKind::Archive);
        assert_eq!(file_kind("server.log"), FileKind::Other);
    }

    #[test]
    fn kinds_by_whole_name() {
        assert_eq!(file_kind("Makefile"), FileKind::Script);
        assert_eq!(file_kind("Dockerfile"), FileKind::Script);
        assert_eq!(file_kind("pom.xml"), FileKind::Maven);
        assert_eq!(file_kind(".gitlab-ci.yml"), FileKind::GitLabCi);
        assert_eq!(file_kind("deploy.gitlab-ci.yml"), FileKind::GitLabCi);
        assert_eq!(file_kind("index.jsp"), FileKind::Web);
        assert_eq!(file_kind(".editorconfig"), FileKind::Data);
        assert_eq!(file_kind("LICENSE"), FileKind::Text);
        assert_eq!(file_kind("Cargo.lock"), FileKind::Lock);
        assert_eq!(file_kind("package-lock.json"), FileKind::Lock);
        assert_eq!(file_kind("noextension"), FileKind::Other);
        assert_eq!(file_kind(".hidden"), FileKind::Other);
    }

    #[test]
    fn the_files_of_a_plugin() {
        assert_eq!(file_kind("a.fileicontest"), FileKind::Other);
        set_added_kinds(vec![
            (".fileicontest".into(), FileKind::Web),
            ("fileiconfile".into(), FileKind::Script),
            (".rs".into(), FileKind::Web),
        ]);
        assert_eq!(file_kind("a.FileIconTest"), FileKind::Web);
        assert_eq!(file_kind("FileIconFile"), FileKind::Script);
        assert_eq!(file_kind("a.rs"), FileKind::Code);
        set_added_kinds(Vec::new());
        assert_eq!(file_kind("a.fileicontest"), FileKind::Other);
    }
}
