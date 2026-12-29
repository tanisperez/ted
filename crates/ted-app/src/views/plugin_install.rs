//! Installing a plugin from a `.tedplugin` file (#233): the file, what the plugin asks for in
//! words, and putting it in place, also of another version in use.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::{
    AppContext as _, AsyncWindowContext, Context, PathPromptOptions, WeakEntity, Window,
};
use rust_i18n::t;
use ted_plugins::{
    EditorAccess, InstallError, Installed, Manifest, ManifestError, Package, PackageError,
};

use super::choice::{Choice, ChoiceStyle, Detail, Question, ask_question};
use super::plugins::plugins_dir;
use super::root::AppView;
use crate::state::whats_new::VERSION;

impl AppView {
    /// Asks for a file and installs its plugin, if the user accepts what it asks for.
    pub(super) fn prompt_install_plugin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(mut paths))) = receiver.await else {
                return;
            };
            let Some(path) = paths.pop() else { return };
            let _ = this.update_in(cx, |view, window, cx| {
                view.install_plugin_file(path, window, cx)
            });
        })
        .detach();
    }

    fn install_plugin_file(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if self.plugins.installing {
            return;
        }
        self.plugins.installing = true;
        cx.notify();
        let file = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        cx.spawn_in(window, async move |this, cx| {
            let read = cx.background_spawn(async move { open(&path) }).await;
            let done = match read {
                Ok(package) => ask_and_install(&this, package, cx).await,
                Err(error) => {
                    log::warn!("a plugin file is not valid: {error}");
                    Err(package_problem(&error))
                }
            };
            let _ = this.update_in(cx, |view, window, cx| {
                view.plugins.installing = false;
                if let Err(problem) = done {
                    let question = Question {
                        title: t!("plugins.install.failed", name = file).into(),
                        icon: Some(IconName::TriangleAlert),
                        text: problem.into(),
                        ..Question::default()
                    };
                    let choices = vec![Choice::new(t!("common.ok"), ChoiceStyle::Primary)];
                    ask_question(window, cx, question, choices);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The question before installing a file, and its answers. The second one accepts.
    fn install_question(&self, package: &Package) -> (Question, Vec<Choice>) {
        let manifest = package.manifest().translated(&rust_i18n::locale());
        let (name, version) = (&manifest.name, &manifest.version);
        let before = (self.plugins.find(&manifest.id))
            .and_then(|plugin| Some(&plugin.manifest.as_ref().ok()?.version));
        let (title, keep, accept) = match before {
            None => (
                t!("plugins.install.title", name = name),
                t!("common.cancel"),
                t!("plugins.install.accept"),
            ),
            Some(before) if before == version => (
                t!("plugins.install.again", name = name, version = version),
                t!("common.cancel"),
                t!("plugins.install.accept"),
            ),
            Some(before) => (
                t!(
                    "plugins.install.replace",
                    name = name,
                    before = before,
                    version = version
                ),
                t!("plugins.install.keep", version = before),
                t!("plugins.install.change"),
            ),
        };
        let question = Question {
            title: title.into(),
            details: permission_details(&manifest),
            warning: t!("plugins.install.local").into(),
            ..Question::default()
        };
        let choices = vec![
            Choice::new(keep, ChoiceStyle::Secondary),
            Choice::new(accept, ChoiceStyle::Primary),
        ];
        (question, choices)
    }
}

fn open(path: &Path) -> Result<Package, PackageError> {
    let version = VERSION
        .parse()
        .map_err(|_| ManifestError::Unreadable("ted has no version".into()))?;
    Package::open(path, &version)
}

/// Installs `package` if the user accepts. The error is for the user.
async fn ask_and_install(
    view: &WeakEntity<AppView>,
    package: Package,
    cx: &mut AsyncWindowContext,
) -> Result<(), String> {
    let asked = view.update_in(cx, |view, window, cx| {
        let (question, choices) = view.install_question(&package);
        (
            ask_question(window, cx, question, choices),
            view.plugins.host(),
        )
    });
    let Ok((answer, Some(host))) = asked else {
        return Ok(());
    };
    if answer.recv().await != Ok(1) {
        return Ok(());
    }
    let Some(dir) = plugins_dir() else {
        return Ok(());
    };
    let package = Arc::new(package);
    let install = cx.background_spawn(async move { package.install(&dir, host.runtime()) });
    match install.await {
        Ok(installed) => {
            let _ = view.update(cx, |view, cx| view.plugin_installed(installed, cx));
            Ok(())
        }
        Err(error) => {
            log::warn!("a plugin was not installed: {error}");
            Err(match error {
                InstallError::Module(_) => t!("plugins.install.module"),
                InstallError::Io(_) => t!("plugins.install.files"),
            }
            .into_owned())
        }
    }
}

/// Why a file cannot be installed, for the user.
fn package_problem(error: &PackageError) -> String {
    match error {
        PackageError::Io(_) => t!("plugins.install.unreadable").into_owned(),
        PackageError::Zip(_) | PackageError::Missing(_) => {
            t!("plugins.install.not_plugin").into_owned()
        }
        PackageError::TooBig => t!("plugins.install.too_big").into_owned(),
        PackageError::Manifest(error) => manifest_problem(error),
        _ => t!("plugins.page.not_valid", problem = error).into_owned(),
    }
}

/// Why ted does not load the plugin of a manifest, for the user.
pub(super) fn manifest_problem(error: &ManifestError) -> String {
    match error {
        ManifestError::Ted(version) => t!("plugins.page.needs_ted", version = version).into_owned(),
        ManifestError::Api(_) => t!("plugins.page.needs_other_ted").into_owned(),
        _ => t!("plugins.page.not_valid", problem = error).into_owned(),
    }
}

/// Everything a plugin may do, in words: its permissions, and the files of its languages, which it
/// is given with no permission.
fn permission_details(manifest: &Manifest) -> Vec<Detail> {
    let permissions = &manifest.permissions;
    let mut details = Vec::new();
    let mut add = |icon, title: String, text: String| {
        details.push(Detail {
            icon,
            title: title.into(),
            text: text.into(),
        });
    };
    if !permissions.run.is_empty() {
        add(
            IconName::Terminal,
            t!("plugins.permission.run", names = permissions.run.join(", ")).into_owned(),
            t!("plugins.permission.run_text").into_owned(),
        );
    }
    if !permissions.read.is_empty() {
        let names = permissions.read.join(", ");
        add(
            IconName::File,
            t!("plugins.permission.read", names = names).into_owned(),
            t!("plugins.permission.read_text").into_owned(),
        );
    }
    if !permissions.http.is_empty() {
        let names = server_names(&permissions.http);
        let text = match permissions.http.len() {
            1 => t!("plugins.permission.http_text"),
            _ => t!("plugins.permission.http_texts"),
        };
        add(
            IconName::Cloud,
            t!("plugins.permission.http", names = names).into_owned(),
            text.into_owned(),
        );
    }
    if let Some(access) = permissions.editor {
        let (icon, title) = match access {
            EditorAccess::Read => (IconName::FileText, t!("plugins.permission.editor_read")),
            EditorAccess::Write => (IconName::SquarePen, t!("plugins.permission.editor_write")),
        };
        add(
            icon,
            title.into_owned(),
            t!("plugins.permission.editor_text").into_owned(),
        );
    }
    let languages: Vec<_> = (manifest.languages.iter())
        .filter(|language| language.analyze || language.complete || language.hover)
        .map(|language| language.name.as_str())
        .collect();
    let languages = languages.join(", ");
    match (permissions.is_empty(), languages.is_empty()) {
        (true, true) => add(
            IconName::ShieldCheck,
            t!("plugins.permission.none_title").into_owned(),
            t!("plugins.permission.none_text").into_owned(),
        ),
        (true, false) => add(
            IconName::ShieldCheck,
            t!("plugins.permission.none_title").into_owned(),
            t!("plugins.permission.none_languages", names = languages).into_owned(),
        ),
        (false, false) => add(
            IconName::FileCode,
            t!("plugins.permission.languages", names = languages).into_owned(),
            t!("plugins.permission.languages_text").into_owned(),
        ),
        (false, true) => {}
    }
    details
}

/// The servers without their `https://`. One that is not encrypted keeps its `http://`.
pub(super) fn server_names(servers: &[String]) -> String {
    let names: Vec<_> = (servers.iter())
        .map(|server| server.strip_prefix("https://").unwrap_or(server))
        .collect();
    names.join(", ")
}

/// Puts `new` among the plugins `read`, in place of the one with its id.
pub(super) fn put(read: &mut Vec<Installed>, new: Installed) {
    match read.binary_search_by(|plugin| plugin.id.cmp(&new.id)) {
        Ok(at) => read[at] = new,
        Err(at) => read.insert(at, new),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use pretty_assertions::assert_eq;
    use ted_plugins::{PluginId, Version};

    use super::*;

    fn manifest(rest: &str) -> Manifest {
        let text = format!(
            "id = \"demo\"\nname = \"Demo\"\nversion = \"1.0.0\"\napi = 1\n\
             description = \"A demo.\"\nauthor = \"ted\"\n{rest}"
        );
        Manifest::parse(&text, &Version::new(2, 0, 0)).unwrap()
    }

    fn icons(rest: &str) -> Vec<IconName> {
        (permission_details(&manifest(rest)).into_iter())
            .map(|detail| detail.icon)
            .collect()
    }

    #[test]
    fn everything_a_plugin_may_do_is_said() {
        assert_eq!(icons(""), [IconName::ShieldCheck]);
        let all = "[permissions]\nrun = [\"npm\"]\nread = [\"package.json\"]\n\
                   http = [\"https://a.example\"]\neditor = \"write\"\n";
        let mut expected = vec![
            IconName::Terminal,
            IconName::File,
            IconName::Cloud,
            IconName::SquarePen,
        ];
        assert_eq!(icons(all), expected);
        // The text of its language can go to its server.
        let language = "[[languages]]\nid = \"x\"\nname = \"X\"\nextensions = [\"x\"]\n";
        assert_eq!(icons(&format!("{all}{language}")), expected);
        let reads = format!("{language}analyze = true\n");
        assert_eq!(icons(&reads), [IconName::ShieldCheck]);
        expected.push(IconName::FileCode);
        assert_eq!(icons(&format!("{all}{reads}")), expected);
    }

    #[test]
    fn servers_that_are_not_encrypted_say_so() {
        let servers = ["https://a.example".to_string(), "http://b:8080".to_string()];
        assert_eq!(server_names(&servers), "a.example, http://b:8080");
    }

    #[test]
    fn a_plugin_takes_the_place_of_its_other_version() {
        let plugin = |id: &str, dir: &str| Installed {
            id: PluginId::new(id).unwrap(),
            dir: dir.into(),
            manifest: Ok(manifest("")),
        };
        let mut read = vec![plugin("jsp", "a"), plugin("npm", "a")];
        put(&mut read, plugin("npm", "b"));
        put(&mut read, plugin("kotlin", "b"));
        let read: Vec<_> = (read.iter())
            .map(|plugin| (plugin.id.as_str(), plugin.dir.to_str().unwrap()))
            .collect();
        assert_eq!(read, [("jsp", "a"), ("kotlin", "b"), ("npm", "b")]);
    }
}
