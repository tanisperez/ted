use pretty_assertions::assert_eq;
use ted_plugin_api::{File, FolderProgram, Row};

use super::*;

const SHOP: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!-- <modules><module>no</module></modules> -->
<project xmlns="http://maven.apache.org/POM/4.0.0">
  <groupId>shop</groupId><artifactId>shop</artifactId><version>1.2</version>
  <properties><jackson.version>2.19.1</jackson.version></properties>
  <modules><module>core</module><module> ./web/pom.xml </module><module>gone</module></modules>
  <dependencyManagement><dependencies>
    <dependency>
      <groupId>com.fasterxml.jackson.core</groupId><artifactId>jackson-databind</artifactId>
      <version>${jackson.version}</version>
    </dependency>
    <dependency>
      <groupId>org.junit.jupiter</groupId><artifactId>junit-jupiter</artifactId>
      <version>5.13.2</version><scope>test</scope>
    </dependency>
  </dependencies></dependencyManagement>
  <build><plugins><plugin>
    <groupId>org.codehaus.mojo</groupId><artifactId>versions-maven-plugin</artifactId>
  </plugin></plugins></build>
  <profiles><profile><id>dev</id></profile><profile><id>!no</id></profile></profiles>
</project>"#;

const CORE: &str = r#"<project>
  <parent><groupId>shop</groupId><artifactId>shop</artifactId><version>1.2</version></parent>
  <artifactId>core</artifactId>
  <dependencies>
    <dependency>
      <groupId>com.fasterxml.jackson.core</groupId><artifactId>jackson-databind</artifactId>
    </dependency>
    <dependency><groupId>org.junit.jupiter</groupId><artifactId>junit-jupiter</artifactId></dependency>
  </dependencies>
  <build><plugins>
    <plugin><artifactId>maven-surefire-plugin</artifactId></plugin>
    <plugin><groupId>a</groupId><artifactId>odd-maven-plugin</artifactId></plugin>
  </plugins></build>
  <profiles><profile><id>prod</id></profile><profile><id>dev</id></profile></profiles>
</project>"#;

const WEB: &str = r#"<project>
  <parent><groupId>shop</groupId><artifactId>shop</artifactId><version>1.2</version></parent>
  <artifactId>web</artifactId>
  <modules><module>api</module></modules>
  <build><plugins><plugin>
    <groupId>org.springframework.boot</groupId><artifactId>spring-boot-maven-plugin</artifactId>
  </plugin></plugins></build>
  <dependencies>
    <dependency><groupId>${project.groupId}</groupId><artifactId>core</artifactId><version>${project.version}</version></dependency>
    <dependency><groupId>x</groupId><artifactId>x</artifactId><version>${who.knows}</version></dependency>
  </dependencies>
</project>"#;

fn shop() -> Vec<(&'static str, &'static str)> {
    let api = "<project><artifactId>api</artifactId></project>";
    vec![
        ("core/pom.xml", CORE),
        ("pom.xml", SHOP),
        ("web/api/pom.xml", api),
        ("web/pom.xml", WEB),
    ]
}

fn folder(files: &[(&str, &str)]) -> Folder {
    let mut folder = Folder::new("work");
    folder.files = (files.iter())
        .map(|(path, text)| File::new(*path, *text))
        .collect();
    folder.folder_programs = vec![FolderProgram::new(WRAPPER, "")];
    folder
}

fn show(maven: &mut Maven, folder: Folder) -> Panel {
    maven.panel(PANEL, &mut Ted::new(folder))
}

/// The rows as a tree of lines, without the ones under a lifecycle.
fn tree(panel: &Panel) -> Vec<String> {
    fn add(item: &Item, depth: usize, lines: &mut Vec<String>) {
        let does = match &item.action {
            Some(Action::Run(run)) => format!(" -> {} {}", run.program, run.args.join(" ")),
            Some(Action::Open { path, line, .. }) => format!(" -> {path}:{line:?}"),
            _ => String::new(),
        };
        let badge = item
            .badge
            .as_ref()
            .map(|badge| format!(" [{}]", badge.text));
        let line = format!("{} {}{}", item.text, item.detail, badge.unwrap_or_default());
        lines.push(format!("{}{}{does}", "  ".repeat(depth), line.trim_end()));
        if item.id.as_deref() != Some("lifecycle") {
            for child in &item.children {
                add(child, depth + 1, lines);
            }
        }
    }
    let mut lines = Vec::new();
    for row in &panel.rows {
        if let Row::Item(item) = row {
            add(item, 0, &mut lines);
        }
    }
    lines
}

/// What each phase of the module with this `pom.xml` runs.
fn phases(panel: &Panel, path: &str) -> Vec<String> {
    let module = (panel.rows.iter())
        .find_map(|row| match row {
            Row::Item(item) if item.id.as_deref() == Some(path) => Some(item),
            _ => None,
        })
        .unwrap();
    (module.children[0].children.iter())
        .map(|phase| match &phase.action {
            Some(Action::Run(run)) => run.args.join(" "),
            _ => panic!("{phase:?}"),
        })
        .collect()
}

#[test]
fn the_modules_and_what_they_declare() {
    let panel = show(&mut Maven::default(), folder(&shop()));
    assert_eq!(
        tree(&panel),
        [
            "Profiles",
            "  dev",
            "  prod",
            "shop root",
            "  Lifecycle",
            "  Plugins",
            "    versions org.codehaus.mojo",
            "      versions:display-dependency-updates -> mvnw versions:display-dependency-updates",
            "      versions:display-plugin-updates -> mvnw versions:display-plugin-updates",
            "core",
            "  Lifecycle",
            "  Plugins",
            "    surefire org.apache.maven.plugins",
            "      surefire:test -> mvnw surefire:test -pl core",
            "    odd a -> core/pom.xml:Some(12)",
            "  Dependencies",
            "    jackson-databind 2.19.1 -> core/pom.xml:Some(5)",
            "    junit-jupiter 5.13.2 [test] -> core/pom.xml:Some(8)",
            "web",
            "  Lifecycle",
            "  Plugins",
            "    spring-boot org.springframework.boot",
            "      spring-boot:run -> mvnw spring-boot:run -pl web",
            "      spring-boot:build-image -> mvnw spring-boot:build-image -pl web",
            "      spring-boot:repackage -> mvnw spring-boot:repackage -pl web",
            "  Dependencies",
            "    core module -> web/pom.xml:Some(9)",
            "    x ${who.knows} -> web/pom.xml:Some(10)",
            "api",
            "  Lifecycle",
        ]
    );
}

#[test]
fn the_arguments() {
    let mut maven = Maven::default();
    let panel = show(&mut maven, folder(&shop()));
    assert_eq!(phases(&panel, "pom.xml"), PHASES);
    let core = phases(&panel, "core/pom.xml");
    assert_eq!(core[0], "clean -pl core");
    assert_eq!(core[3], "test -pl core -am");
    // With the ones under it, that Maven 3 leaves out.
    assert_eq!(
        phases(&panel, "web/pom.xml")[2],
        "compile -pl web,web/api -am"
    );

    let mut ted = Ted::new(folder(&shop()));
    for (id, value) in [
        ("skip", ""),
        ("offline", ""),
        ("profile", "prod"),
        ("profile", "dev"),
        ("profile", "from another folder"),
    ] {
        maven.event(&Event::new(PANEL, id, value), &mut ted);
    }
    let panel = show(&mut maven, folder(&shop()));
    let core = phases(&panel, "core/pom.xml");
    assert_eq!(core[3], "test -pl core -am -o -P dev,prod");
    assert_eq!(core[4], "package -pl core -am -o -DskipTests -P dev,prod");
    let crossed = |phase: usize| match &panel.rows[1] {
        Row::Item(item) => item.children[0].children[phase].crossed,
        _ => false,
    };
    assert!(crossed(3) && !crossed(4));
    maven.event(&Event::new(PANEL, "profile", "dev"), &mut ted);
    assert!(!maven.profiles.contains("dev"));
}

#[test]
fn a_goal_written_by_hand() {
    let mut maven = Maven::default();
    let run = |maven: &mut Maven, goal: &str, files: &[(&str, &str)]| {
        let mut ted = Ted::new(folder(files));
        let event = Event::new(PANEL, "run", "").with("goal", goal);
        maven.event(&event, &mut ted);
        ted.running().cloned()
    };
    let shown = run(&mut maven, " ./mvnw  clean install '-Dname=a b' ", &shop()).unwrap();
    assert_eq!(shown.args, ["clean", "install", "-Dname=a b"]);
    assert_eq!((shown.program.as_str(), shown.dir.as_str()), (WRAPPER, ""));
    assert_eq!(run(&mut maven, "  ", &shop()), None);
    assert_eq!(run(&mut maven, "mvn", &shop()), None);
    maven.skip_tests = true;
    let one = "<project><artifactId>one</artifactId></project>";
    let two = [("a/pom.xml", one), ("b/pom.xml", one)];
    let mut ted = Ted::new(folder(&two));
    maven.event(&Event::new(PANEL, "project", "b/pom.xml"), &mut ted);
    let shown = run(&mut maven, "install -U", &two).unwrap();
    assert_eq!(shown.args, ["install", "-U", "-DskipTests"]);
    assert_eq!(shown.dir, "b");

    maven.event(&Event::new(PANEL, "write-goal", ""), &mut ted);
    assert_eq!(ted.shown_panel(), Some(PANEL));
    // Writing in it.
    maven.event(&Event::new(PANEL, "goal", "cle"), &mut ted);
    // The project to run it in, and the field.
    assert_eq!(show(&mut maven, folder(&two)).controls.len(), 2);
    assert_eq!(show(&mut maven, folder(&shop())).controls.len(), 1);
}

#[test]
fn one_module_and_several_projects() {
    let one = "\u{feff}<project><artifactId>orders</artifactId></project>";
    let panel = show(&mut Maven::default(), folder(&[("pom.xml", one)]));
    assert_eq!(tree(&panel), ["orders", "  Lifecycle"]);
    let nameless = "<project/>";
    let panel = show(
        &mut Maven::default(),
        folder(&[("a/pom.xml", one), ("b/c/pom.xml", nameless)]),
    );
    assert_eq!(
        tree(&panel),
        ["orders a", "  Lifecycle", "c b/c", "  Lifecycle"]
    );
}

#[test]
fn one_that_cannot_be_read() {
    let mut files = shop();
    files[0].1 = "<project>\n  <artifactId>core</artifactId>\n  <build>\n</project>";
    let lines = tree(&show(&mut Maven::default(), folder(&files)));
    let at = lines.iter().position(|line| line == "core core/pom.xml");
    assert_eq!(
        lines[at.unwrap() + 1],
        "  Cannot be read line 4 -> core/pom.xml:Some(4)"
    );
    // Not one of Maven, or one that would read other files.
    for text in [
        "",
        "<html/>",
        "<!DOCTYPE a [<!ENTITY b 'c'>]><project>&b;</project>",
    ] {
        let lines = tree(&show(&mut Maven::default(), folder(&[("pom.xml", text)])));
        assert_eq!(lines[0], "work pom.xml", "{text}");
        assert!(lines[1].contains("Cannot be read"), "{lines:?}");
    }
}

#[test]
fn modules_and_values_that_go_round_in_circles() {
    let a = r#"<project><artifactId>a</artifactId>
      <parent><artifactId>b</artifactId><relativePath>../b</relativePath></parent>
      <properties><x>${y}${y}</x><y>${x}${x}</y></properties>
      <modules><module>../b</module><module>.</module><module>../../../out</module></modules>
      <dependencies><dependency><groupId>g</groupId><artifactId>d</artifactId><version>${x}</version></dependency></dependencies>
    </project>"#;
    let b = r#"<project><artifactId>b</artifactId>
      <parent><artifactId>a</artifactId><relativePath/></parent>
      <modules><module>../a</module></modules>
    </project>"#;
    let panel = show(
        &mut Maven::default(),
        folder(&[("a/pom.xml", a), ("b/pom.xml", b)]),
    );
    assert_eq!(phases(&panel, "a/pom.xml")[2], "compile");
    assert_eq!(phases(&panel, "b/pom.xml")[2], "compile -pl ../b -am");
}

#[test]
fn nothing_to_show() {
    let title = |panel: Panel| panel.empty.map(|empty| (empty.title, empty.retry));
    let nothing = show(&mut Maven::default(), folder(&[]));
    assert_eq!(title(nothing), Some(("No pom.xml".into(), false)));
    let mut without = folder(&shop());
    without.folder_programs.clear();
    without.language = "es".into();
    let nothing = show(&mut Maven::default(), without.clone());
    assert_eq!(title(nothing), Some(("No se encuentra Maven".into(), true)));
    without.programs = vec![MAVEN.into()];
    let lines = tree(&show(&mut Maven::default(), without));
    assert!(lines.contains(&"      surefire:test -> mvn surefire:test -pl core".to_string()));
}

#[test]
fn the_names_of_the_plugins() {
    let names = [
        ("maven-surefire-plugin", "surefire"),
        ("spring-boot-maven-plugin", "spring-boot"),
        ("pitest-maven", "pitest"),
        ("odd", "odd"),
    ];
    for (artifact, name) in names {
        assert_eq!(goals::prefix(artifact), name);
    }
}

#[test]
fn from_one_folder_to_another() {
    assert_eq!(pom::relative("", "a/b"), "a/b");
    assert_eq!(pom::relative("a", "a/b"), "b");
    assert_eq!(pom::relative("a/b", "a/c"), "../c");
}
