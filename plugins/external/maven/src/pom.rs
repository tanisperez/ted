//! What a `pom.xml` declares, and how the ones of a folder fit together. Only what is written in
//! them: the ones of a repository are never read.

use std::collections::HashMap;

use roxmltree::{Document, Node};
use ted_plugin_api::File;

pub const FILE: &str = "pom.xml";

/// The group of a plugin that says none.
const PLUGINS: &str = "org.apache.maven.plugins";

/// The most values put in the place of a `${name}` in a text, which may go round in circles.
const MAX_VALUES: usize = 50;
/// The most parents followed, for the same reason.
const MAX_PARENTS: usize = 30;

#[derive(Debug, Default)]
pub struct Pom {
    group: String,
    artifact: String,
    version: String,
    parent: Option<Parent>,
    modules: Vec<String>,
    pub profiles: Vec<String>,
    properties: HashMap<String, String>,
    managed: Vec<Artifact>,
    pub plugins: Vec<Artifact>,
    pub dependencies: Vec<Artifact>,
}

#[derive(Debug, Default)]
struct Parent {
    group: String,
    artifact: String,
    version: String,
    /// Where it is from the folder of the module.
    path: String,
}

/// A plugin or a dependency.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Artifact {
    pub group: String,
    pub artifact: String,
    pub version: String,
    pub scope: String,
    /// Its line, from 1.
    pub line: usize,
}

/// A `pom.xml` of the folder, or the line of what is wrong in it.
#[derive(Debug)]
pub struct Module {
    pub path: String,
    pub dir: String,
    pub pom: Result<Pom, usize>,
}

/// A module that no other lists, with the ones under it, itself first. What a module has under it
/// comes right after it.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Project {
    pub modules: Vec<Place>,
}

/// A module of a project: its index and how many are under it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    pub module: usize,
    pub under: usize,
}

/// Every `pom.xml` of the folder.
#[derive(Debug, Default)]
pub struct Poms {
    pub modules: Vec<Module>,
    by_dir: HashMap<String, usize>,
}

fn child<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    node.children().find(|node| node.tag_name().name() == name)
}

/// The elements `name` inside the element `list`.
fn all<'a, 'i>(node: Node<'a, 'i>, list: &str, name: &str) -> impl Iterator<Item = Node<'a, 'i>> {
    (child(node, list).into_iter())
        .flat_map(|list| list.children())
        .filter(move |node| node.tag_name().name() == name)
}

fn text(node: Node, name: &str) -> String {
    let text = child(node, name).and_then(|node| node.text());
    text.unwrap_or_default().trim().to_string()
}

fn artifact(node: Node) -> Artifact {
    Artifact {
        group: text(node, "groupId"),
        artifact: text(node, "artifactId"),
        version: text(node, "version"),
        scope: text(node, "scope"),
        line: node.document().text_pos_at(node.range().start).row as usize,
    }
}

impl Pom {
    fn read(text_of_file: &str) -> Result<Self, usize> {
        let document = Document::parse(text_of_file.trim_start_matches('\u{feff}'))
            .map_err(|error| error.pos().row as usize)?;
        let project = document.root_element();
        if project.tag_name().name() != "project" {
            return Err(1);
        }
        let named = |node: &Artifact| !node.artifact.is_empty();
        let mut pom = Self {
            group: text(project, "groupId"),
            artifact: text(project, "artifactId"),
            version: text(project, "version"),
            parent: child(project, "parent").map(|node| Parent {
                group: text(node, "groupId"),
                artifact: text(node, "artifactId"),
                version: text(node, "version"),
                path: match child(node, "relativePath") {
                    Some(path) => path.text().unwrap_or_default().trim().to_string(),
                    None => format!("../{FILE}"),
                },
            }),
            properties: (child(project, "properties").into_iter())
                .flat_map(|node| node.children())
                .filter(Node::is_element)
                .map(|node| {
                    let value = node.text().unwrap_or_default().trim();
                    (node.tag_name().name().to_string(), value.to_string())
                })
                .collect(),
            managed: (child(project, "dependencyManagement").into_iter())
                .flat_map(|node| all(node, "dependencies", "dependency"))
                .map(artifact)
                .collect(),
            plugins: (child(project, "build").into_iter())
                .flat_map(|node| all(node, "plugins", "plugin"))
                .map(artifact)
                .filter(named)
                .collect(),
            dependencies: all(project, "dependencies", "dependency")
                .map(artifact)
                .filter(named)
                .collect(),
            ..Self::default()
        };
        for plugin in &mut pom.plugins {
            if plugin.group.is_empty() {
                plugin.group = PLUGINS.into();
            }
        }
        let mut add_modules = |node| {
            let modules = all(node, "modules", "module").filter_map(|node| node.text());
            pom.modules.extend(modules.map(|name| name.trim().into()));
        };
        add_modules(project);
        for profile in all(project, "profiles", "profile") {
            add_modules(profile);
            let id = text(profile, "id");
            // Maven would take these for more than one, or for one to turn off.
            if !id.is_empty() && !id.contains(',') && !id.starts_with(['-', '!', '+', '?']) {
                pom.profiles.push(id);
            }
        }
        Ok(pom)
    }
}

/// The folder `path` from the folder `dir`, or `None` if it is out of the open one.
fn join(dir: &str, path: &str) -> Option<String> {
    let mut parts: Vec<&str> = dir.split('/').filter(|part| !part.is_empty()).collect();
    for part in path.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => drop(parts.pop()?),
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

/// The folder of the module or the parent written as `path`, which may name its `pom.xml`.
fn folder_of(dir: &str, path: &str) -> Option<String> {
    let folder = path.strip_suffix(FILE).filter(|folder| {
        // Not a folder as `my-pom.xml`.
        folder.is_empty() || folder.ends_with(['/', '\\'])
    });
    join(dir, folder.unwrap_or(path))
}

/// How to go from the folder `from` to `to`, for Maven.
pub fn relative(from: &str, to: &str) -> String {
    let parts = |dir: &str| -> Vec<String> {
        let parts = dir.split('/').filter(|part| !part.is_empty());
        parts.map(Into::into).collect()
    };
    let (from, to) = (parts(from), parts(to));
    let same = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let mut path = vec!["..".to_string(); from.len() - same];
    path.extend_from_slice(&to[same..]);
    path.join("/")
}

impl Poms {
    pub fn read(files: &[File]) -> Self {
        let modules: Vec<_> = (files.iter())
            .map(|file| Module {
                path: file.path.clone(),
                dir: file.dir().to_string(),
                pom: Pom::read(&file.text),
            })
            .collect();
        let by_dir = (modules.iter().enumerate())
            .map(|(index, module)| (module.dir.clone(), index))
            .collect();
        Self { modules, by_dir }
    }

    /// The modules that `module` lists and are in the folder.
    fn listed(&self, module: usize) -> Vec<usize> {
        let module = &self.modules[module];
        (module.pom.iter())
            .flat_map(|pom| &pom.modules)
            .filter_map(|path| self.by_dir.get(&folder_of(&module.dir, path)?).copied())
            .collect()
    }

    pub fn projects(&self) -> Vec<Project> {
        let mut is_listed = vec![false; self.modules.len()];
        for module in 0..self.modules.len() {
            for under in self.listed(module) {
                is_listed[under] |= under != module;
            }
        }
        let mut seen = vec![false; self.modules.len()];
        let mut projects = Vec::new();
        let roots = (0..self.modules.len()).filter(|module| !is_listed[*module]);
        // Then the ones that only list each other.
        for module in roots.chain(0..self.modules.len()) {
            let mut project = Project::default();
            self.add(module, &mut project, &mut seen);
            if !project.modules.is_empty() {
                projects.push(project);
            }
        }
        projects
    }

    fn add(&self, module: usize, project: &mut Project, seen: &mut [bool]) {
        if std::mem::replace(&mut seen[module], true) {
            return;
        }
        let place = project.modules.len();
        project.modules.push(Place { module, under: 0 });
        for under in self.listed(module) {
            self.add(under, project, seen);
        }
        project.modules[place].under = project.modules.len() - place - 1;
    }

    /// The parent of a module, if it is in the folder.
    fn parent(&self, module: usize) -> Option<usize> {
        let dir = &self.modules[module].dir;
        let parent = self.modules[module].pom.as_ref().ok()?.parent.as_ref()?;
        let is_it = |index: &usize| {
            let pom = self.modules[*index].pom.as_ref();
            *index != module && pom.is_ok_and(|pom| pom.artifact == parent.artifact)
        };
        let beside = (Some(&parent.path).filter(|path| !path.is_empty()))
            .and_then(|path| self.by_dir.get(&folder_of(dir, path)?).copied())
            .filter(is_it);
        beside.or_else(|| (0..self.modules.len()).find(is_it))
    }

    /// A module and its parents, those that can be read.
    fn family(&self, module: usize) -> impl Iterator<Item = &Pom> {
        std::iter::successors(Some(module), |module| self.parent(*module))
            .take(MAX_PARENTS)
            .filter_map(|module| self.modules[module].pom.as_ref().ok())
    }

    fn property(&self, module: usize, name: &str) -> Option<String> {
        let pom = self.modules[module].pom.as_ref().ok()?;
        let parent = pom.parent.as_ref();
        let or_parent = |own: &str, parent: Option<&String>| {
            let own = Some(own).filter(|own| !own.is_empty());
            own.or(parent.map(String::as_str)).map(str::to_string)
        };
        let own = name.strip_prefix("project.").or(name.strip_prefix("pom."));
        match own {
            Some("groupId") => or_parent(&pom.group, parent.map(|parent| &parent.group)),
            Some("version") => or_parent(&pom.version, parent.map(|parent| &parent.version)),
            Some("artifactId") => Some(pom.artifact.clone()),
            Some("parent.groupId") => parent.map(|parent| parent.group.clone()),
            Some("parent.version") => parent.map(|parent| parent.version.clone()),
            _ => (self.family(module)).find_map(|pom| pom.properties.get(name).cloned()),
        }
    }

    /// `text` with each `${name}` it can know in its place.
    fn resolve(&self, module: usize, text: &str) -> String {
        let (mut text, mut from) = (text.to_string(), 0);
        for _ in 0..MAX_VALUES {
            let Some(start) = text[from..].find("${").map(|at| from + at) else {
                break;
            };
            let Some(end) = text[start..].find('}').map(|at| start + at) else {
                break;
            };
            match self.property(module, &text[start + 2..end]) {
                Some(value) => {
                    text.replace_range(start..=end, &value);
                    from = start;
                }
                None => from = end + 1,
            }
        }
        text
    }

    /// The name of a module, or nothing if it has none.
    pub fn name(&self, module: usize) -> String {
        let pom = self.modules[module].pom.as_ref();
        pom.map_or_else(|_| String::new(), |pom| self.resolve(module, &pom.artifact))
    }

    /// A dependency of a module with its values, and the version and the scope that its parents give
    /// it, if they are in the folder. The second is whether it is another module of the folder.
    pub fn dependency(&self, module: usize, dependency: &Artifact) -> (Artifact, bool) {
        let group = self.resolve(module, &dependency.group);
        let artifact = self.resolve(module, &dependency.artifact);
        let managed = self.family(module).find_map(|pom| {
            (pom.managed.iter()).find(|managed| {
                (managed.artifact == dependency.artifact || managed.artifact == artifact)
                    && self.resolve(module, &managed.group) == group
            })
        });
        let given = |own: &str, managed: Option<&String>| {
            let text = Some(own).filter(|own| !own.is_empty());
            let text = text.or(managed.map(String::as_str)).unwrap_or_default();
            self.resolve(module, text)
        };
        let is_module = (0..self.modules.len()).any(|other| {
            let pom = self.modules[other].pom.as_ref();
            pom.is_ok_and(|pom| pom.artifact == artifact)
                && self.resolve(other, "${project.groupId}") == group
        });
        let dependency = Artifact {
            version: given(&dependency.version, managed.map(|managed| &managed.version)),
            scope: given(&dependency.scope, managed.map(|managed| &managed.scope)),
            line: dependency.line,
            group,
            artifact,
        };
        (dependency, is_module)
    }
}
