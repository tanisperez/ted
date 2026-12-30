//! Maven for ted: a panel with the modules of the folder, each with its lifecycle, its plugins and
//! its dependencies, as their `pom.xml` say. Maven only runs when the user runs something.

mod goals;
mod pom;
mod texts;

use std::collections::BTreeSet;

use pom::{Poms, Project};
use ted_plugin_api::{
    Action, BarItem, Button, Choice, Empty, Event, Folder, Icon, Item, Panel, Plugin, Run, Ted,
    Text, Tone,
};
use texts::Texts;

const PANEL: &str = "projects";
const MAVEN: &str = "mvn";
/// The Maven that comes with a project.
const WRAPPER: &str = "mvnw";

const PHASES: [&str; 9] = [
    "clean", "validate", "compile", "test", "package", "verify", "install", "site", "deploy",
];
/// The phases that run the tests on their way to something else.
const WITH_TESTS: [&str; 4] = ["package", "verify", "install", "deploy"];

#[derive(Default)]
pub struct Maven {
    skip_tests: bool,
    offline: bool,
    /// Whether the field for a goal shows.
    writes_goal: bool,
    profiles: BTreeSet<String>,
    /// The `pom.xml` of the project the goal is for, if there is more than one.
    project: String,
}

ted_plugin_api::export!(Maven);

/// What the panel is made of.
struct View<'a> {
    maven: &'a Maven,
    folder: &'a Folder,
    poms: &'a Poms,
    texts: &'static Texts,
}

impl Plugin for Maven {
    fn panel(&mut self, _panel: &str, ted: &mut Ted) -> Panel {
        let folder = ted.folder();
        let texts = Texts::of(&folder.language);
        if folder.files.is_empty() {
            let (title, text) = texts.no_pom;
            return Panel::empty(Empty::new(Icon::Maven, title).text(text));
        }
        let poms = Poms::read(&folder.files);
        let projects = poms.projects();
        let view = View {
            maven: self,
            folder: &folder,
            poms: &poms,
            texts,
        };
        let wrapped = |project: &Project| folder.has_program_in(WRAPPER, view.dir(project));
        if !folder.has_program(MAVEN) && !projects.iter().any(wrapped) {
            let (title, text) = texts.no_maven;
            return Panel::empty(Empty::new(Icon::Warning, title).text(text).retry());
        }
        view.panel(&projects)
    }

    fn event(&mut self, event: &Event, ted: &mut Ted) {
        match event.id.as_str() {
            "skip" => self.skip_tests = !self.skip_tests,
            "offline" => self.offline = !self.offline,
            // Not the one of the field, which comes with each change of it.
            "write-goal" => {
                self.writes_goal = !self.writes_goal;
                if self.writes_goal {
                    // To write in it at once.
                    ted.show_panel(PANEL);
                }
            }
            "profile" => {
                if !self.profiles.remove(&event.value) {
                    self.profiles.insert(event.value.clone());
                }
            }
            "project" => self.project = event.value.clone(),
            "run" => {
                let folder = ted.folder();
                let poms = Poms::read(&folder.files);
                let view = View {
                    maven: self,
                    folder: &folder,
                    poms: &poms,
                    texts: Texts::of(&folder.language),
                };
                let projects = poms.projects();
                let project = view.goal_project(&projects);
                let mut goals = words(event.text("goal"));
                // As it is copied from a page.
                if (goals.first()).is_some_and(|word| [MAVEN, WRAPPER, "./mvnw"].contains(&&**word))
                {
                    goals.remove(0);
                }
                if let Some(project) = project.filter(|_| !goals.is_empty()) {
                    ted.run(view.run(project, 0, goals));
                }
            }
            _ => {}
        }
    }
}

/// The words of a line of a terminal, with what is between quotes together.
fn words(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let (mut word, mut quote) = (None::<String>, None);
    for c in line.chars() {
        match quote {
            Some(open) if c == open => quote = None,
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            None if c.is_whitespace() => words.extend(word.take()),
            _ => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    words
}

impl View<'_> {
    /// The path of the `pom.xml` of a project, which no other has.
    fn path(&self, project: &Project) -> &str {
        let first = project.modules.first();
        first.map_or("", |first| &self.poms.modules[first.module].path)
    }

    /// The folder of a project.
    fn dir(&self, project: &Project) -> &str {
        let first = project.modules.first();
        first.map_or("", |first| &self.poms.modules[first.module].dir)
    }

    fn program(&self, project: &Project) -> &'static str {
        match self.folder.has_program_in(WRAPPER, self.dir(project)) {
            true => WRAPPER,
            false => MAVEN,
        }
    }

    /// The profiles that the modules of a project declare, in their order.
    fn profiles<'a>(&'a self, project: &'a Project) -> impl Iterator<Item = &'a String> {
        let modules = (project.modules.iter()).map(|place| &self.poms.modules[place.module]);
        modules.flat_map(|module| (module.pom.iter()).flat_map(|pom| &pom.profiles))
    }

    /// Runs `goals` for the module in the place `at` of a project, from the folder of the project,
    /// since what the module needs may be there and not installed.
    fn run(&self, project: &Project, at: usize, goals: Vec<String>) -> Run {
        let root = self.dir(project);
        let mut args = goals.clone();
        if at > 0 {
            // A goal is for this module alone: another may not have its plugin. A phase goes to the
            // ones under it too, which Maven 3 leaves out.
            let is_goal = goals.iter().any(|goal| goal.contains(':'));
            let place = project.modules[at];
            let last = if is_goal { at } else { at + place.under };
            let modules: Vec<_> = (project.modules[at..=last].iter())
                .map(|place| pom::relative(root, &self.poms.modules[place.module].dir))
                .collect();
            args.extend(["-pl".into(), modules.join(",")]);
            if !is_goal && goals.iter().all(|goal| goal != "clean") {
                args.push("-am".into());
            }
        }
        if self.maven.offline {
            args.push("-o".into());
        }
        let has_tests = |goal: &String| WITH_TESTS.contains(&goal.as_str());
        if self.maven.skip_tests && goals.iter().any(has_tests) {
            args.push("-DskipTests".into());
        }
        // Maven 4 stops at one that the project does not have.
        let mut profiles: Vec<&str> = Vec::new();
        for profile in self.profiles(project) {
            if self.maven.profiles.contains(profile) && !profiles.contains(&profile.as_str()) {
                profiles.push(profile);
            }
        }
        if !profiles.is_empty() {
            args.extend(["-P".into(), profiles.join(",")]);
        }
        Run::new(self.program(project), args).dir(root)
    }

    fn panel(&self, projects: &[Project]) -> Panel {
        let (maven, texts) = (self.maven, self.texts);
        let toggle = |icon, text: &str, id: &str, on| {
            BarItem::button(icon, text, Action::event(id, "")).pressed(on)
        };
        let mut panel = Panel::default();
        panel.select();
        panel.bar([
            BarItem::refresh(texts.reload),
            BarItem::Separator,
            // ted says what these do.
            BarItem::run(""),
            toggle(
                Icon::SquareTerminal,
                texts.goal,
                "write-goal",
                maven.writes_goal,
            ),
            BarItem::Separator,
            toggle(
                Icon::FlaskConicalOff,
                texts.skip_tests,
                "skip",
                maven.skip_tests,
            ),
            toggle(Icon::CloudOff, texts.offline, "offline", maven.offline),
            BarItem::Space,
            BarItem::fold(""),
        ]);
        if maven.writes_goal {
            self.add_goal(&mut panel, projects);
        }
        let mut profiles: Vec<&String> = Vec::new();
        for profile in projects.iter().flat_map(|project| self.profiles(project)) {
            if !profiles.contains(&profile) {
                profiles.push(profile);
            }
        }
        if !profiles.is_empty() {
            let row = Item::new(texts.profiles).id("profiles");
            let row = row.icon(Icon::FolderCog).open();
            panel.item(profiles.into_iter().fold(row, |row, profile| {
                let check = Item::new(profile).check(maven.profiles.contains(profile));
                row.child(check.action(Action::event("profile", profile)))
            }));
        }
        let names: Vec<_> = (0..self.poms.modules.len())
            .map(|module| self.name(module))
            .collect();
        for (index, project) in projects.iter().enumerate() {
            for (at, place) in project.modules.iter().enumerate() {
                let name = &names[place.module];
                let dir = &self.poms.modules[place.module].dir;
                let detail = match at {
                    0 if projects.len() > 1 => dir,
                    0 if project.modules.len() > 1 => texts.root,
                    0 => "",
                    // Two modules may have the same name in two folders.
                    _ if names.iter().filter(|other| *other == name).count() > 1 => dir,
                    _ => "",
                };
                let row = self.module(project, at, name, detail);
                panel.item(if index == 0 && at == 0 {
                    row.open()
                } else {
                    row
                });
            }
        }
        panel
    }

    /// The project the goal is for: the one chosen, or the first.
    fn goal_project<'a>(&self, projects: &'a [Project]) -> Option<&'a Project> {
        (projects.iter())
            .find(|project| self.path(project) == self.maven.project)
            .or(projects.first())
    }

    /// The field to write a goal, with the project it is for if there is more than one.
    fn add_goal(&self, panel: &mut Panel, projects: &[Project]) {
        let Some(project) = self.goal_project(projects) else {
            return;
        };
        if projects.len() > 1 {
            let choice = Choice::new("project").value(self.path(project));
            panel.control(projects.iter().fold(choice, |choice, project| {
                let path = self.path(project);
                choice.option(path, path)
            }));
        }
        let field = Text::new("goal").prefix(self.program(project));
        panel.controls([
            field.placeholder("clean install -U").into(),
            Button::new("run", self.texts.run).primary().into(),
        ]);
    }

    /// The name of a module, or the one of its folder.
    fn name(&self, module: usize) -> String {
        let name = self.poms.name(module);
        if !name.is_empty() {
            return name;
        }
        let last = self.poms.modules[module].dir.rsplit('/').next();
        let last = last.filter(|last| !last.is_empty());
        last.unwrap_or(&self.folder.name).to_string()
    }

    fn module(&self, project: &Project, at: usize, name: &str, detail: &str) -> Item {
        let texts = self.texts;
        let index = project.modules[at].module;
        let module = &self.poms.modules[index];
        let row = Item::new(name).id(&module.path);
        let pom = match &module.pom {
            Ok(pom) => pom,
            Err(line) => {
                let problem = Item::new(texts.broken)
                    .detail(format!("{} {line}", texts.line))
                    .action(Action::open_at(&module.path, *line));
                let row = row.icon(Icon::Warning).detail(&module.path);
                return row.child(problem).open();
            }
        };
        let phases = Item::new(texts.lifecycle).id("lifecycle");
        let phases = PHASES
            .iter()
            .fold(phases.icon(Icon::FolderCog).open(), |phases, phase| {
                let run = self.run(project, at, vec![phase.to_string()]);
                let phase_row = Item::new(*phase).icon(Icon::Cog).action(run.into());
                phases.child(match *phase == "test" && self.maven.skip_tests {
                    true => phase_row.crossed(),
                    false => phase_row,
                })
            });
        let mut row = row.icon(Icon::Maven).detail(detail).child(phases);
        if !pom.plugins.is_empty() {
            let plugins = Item::new(texts.plugins).id("plugins").icon(Icon::FolderCog);
            row = row.child(pom.plugins.iter().fold(plugins, |plugins, plugin| {
                let prefix = goals::prefix(&plugin.artifact);
                let plugin_row = Item::new(prefix)
                    .id(format!("{}:{}", plugin.group, plugin.artifact))
                    .icon(Icon::Plug)
                    .detail(&plugin.group);
                let goals = goals::of(&plugin.group, &plugin.artifact);
                if goals.is_empty() {
                    let open = Action::open_at(&module.path, plugin.line);
                    return plugins.child(plugin_row.action(open));
                }
                plugins.child(goals.iter().fold(plugin_row, |plugin_row, goal| {
                    let goal = format!("{prefix}:{goal}");
                    let run = self.run(project, at, vec![goal.clone()]);
                    plugin_row.child(Item::new(goal).icon(Icon::Cog).action(run.into()))
                }))
            }));
        }
        if !pom.dependencies.is_empty() {
            let rows = Item::new(texts.dependencies).id("dependencies");
            let rows = rows.icon(Icon::Library);
            row = row.child(pom.dependencies.iter().fold(rows, |rows, dependency| {
                let (dependency, is_module) = self.poms.dependency(index, dependency);
                let detail = match is_module {
                    true => texts.module,
                    false => &dependency.version,
                };
                let item = Item::new(&dependency.artifact)
                    .id(format!("{}:{}", dependency.group, dependency.artifact))
                    .icon(Icon::Library)
                    .detail(detail)
                    .action(Action::open_at(&module.path, dependency.line));
                rows.child(match dependency.scope.as_str() {
                    "" | "compile" => item,
                    scope => item.badge(Tone::Neutral, scope),
                })
            }));
        }
        row
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;
