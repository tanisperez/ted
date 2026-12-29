//! Whole plugins, from the package to their answers, with modules written as text.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::io::{Cursor, Write};
use std::path::Path;
use std::pin::pin;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};
use std::thread::{self, Thread};
use std::time::{Duration, Instant};

use pretty_assertions::assert_eq;
use ted_plugins::{
    Host, InstallError, Limits, ModuleError, Package, Plugin, PluginId, Runtime, Stopped, Version,
    add_languages, installed,
};
use telaio_syntax::{ConfigTarget, Highlight, HighlightSpan, Language, SyntaxTree};
use telaio_text::Buffer;
use tempfile::TempDir;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

const TED: Version = Version::new(2, 0, 0);

/// Answers what it is told, except for some first letters: `l`oop, `c`rash, `o`ut of its memory,
/// `g`row, `s`low (it takes a while), and `n`, the number of messages so far.
const GUEST: &str = r#"
(module
  (memory (export "memory") 2)
  (global $count (mut i32) (i32.const 48))
  (func (export "ted_alloc") (param i32) (result i32) (i32.const 1024))
  (func (export "ted_handle") (param $at i32) (param $len i32) (result i64)
    (local $first i32)
    (local $left i32)
    (global.set $count (i32.add (global.get $count) (i32.const 1)))
    (local.set $first (i32.load8_u (local.get $at)))
    (if (i32.eq (local.get $first) (i32.const 108)) (then (loop $again (br $again))))
    (if (i32.eq (local.get $first) (i32.const 115))
      (then
        (local.set $left (i32.const 200000000))
        (loop $wait
          (local.set $left (i32.sub (local.get $left) (i32.const 1)))
          (br_if $wait (local.get $left)))))
    (if (i32.eq (local.get $first) (i32.const 99)) (then unreachable))
    (if (i32.eq (local.get $first) (i32.const 111)) (then (return (i64.const -1))))
    (if (i32.eq (local.get $first) (i32.const 103))
      (then (drop (memory.grow (i32.const 1000)))))
    (if (i32.eq (local.get $first) (i32.const 110))
      (then (i32.store8 (local.get $at) (global.get $count))))
    (i64.or
      (i64.shl (i64.extend_i32_u (local.get $at)) (i64.const 32))
      (i64.extend_i32_u (local.get $len)))))
"#;

const LIMITS: Limits = Limits {
    time: Duration::from_millis(500),
    memory: 1024 * 1024,
};

struct Unpark(Thread);

impl Wake for Unpark {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

fn wait<T>(future: impl Future<Output = T>) -> T {
    let waker = Waker::from(Arc::new(Unpark(thread::current())));
    let mut future = pin!(future);
    loop {
        match future.as_mut().poll(&mut Context::from_waker(&waker)) {
            Poll::Ready(value) => return value,
            Poll::Pending => thread::park(),
        }
    }
}

fn package(version: &str, module: &str) -> Package {
    package_with(version, module, "")
}

/// `more` goes at the end of the manifest.
fn package_with(version: &str, module: &str, more: &str) -> Package {
    let manifest = format!(
        "id = \"demo\"\nname = \"Demo\"\nversion = \"{version}\"\napi = 1\n\
         description = \"A demo.\"\nauthor = \"ted\"\n{more}"
    );
    let module = wat::parse_str(module).unwrap();
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let files: [(&str, &[u8]); 3] = [
        ("plugin.toml", manifest.as_bytes()),
        ("plugin.wasm", &module),
        ("icons/demo.svg", b"<svg/>"),
    ];
    for (name, content) in files {
        writer
            .start_file(name, SimpleFileOptions::default())
            .unwrap();
        writer.write_all(content).unwrap();
    }
    Package::read(&writer.finish().unwrap().into_inner(), &TED).unwrap()
}

fn runtime(root: &Path) -> Runtime {
    Runtime::new(&root.join(".compiled"))
}

/// The guest, installed and running. The folder lives as long as the first value.
fn start(limits: Limits) -> (TempDir, Plugin) {
    let root = tempfile::tempdir().unwrap();
    let runtime = runtime(root.path());
    let plugin = package("1.0.0", GUEST)
        .install(root.path(), &runtime)
        .unwrap();
    let plugin = runtime.start(&plugin.id, &plugin.dir, limits);
    (root, plugin)
}

fn say(plugin: &Plugin, message: &str) -> Result<String, Stopped> {
    wait(plugin.call(message.into())).map(|answer| String::from_utf8(answer).unwrap())
}

#[test]
fn installed_and_answering() {
    let (root, plugin) = start(Limits::default());
    assert_eq!(say(&plugin, "hello").as_deref(), Ok("hello"));
    assert_eq!(say(&plugin, "").as_deref(), Ok(""));
    let found = installed(root.path(), &TED);
    assert_eq!(found.len(), 1);
    assert!(found[0].manifest.is_ok());
    assert_eq!(
        fs::read_to_string(found[0].dir.join("icons/demo.svg")).unwrap(),
        "<svg/>"
    );
}

#[test]
fn installing_compiles_the_module() {
    let root = tempfile::tempdir().unwrap();
    let cache = root.path().join(".compiled");
    package("1.0.0", GUEST)
        .install(root.path(), &Runtime::new(&cache))
        .unwrap();
    assert!(fs::read_dir(cache).unwrap().next().is_some());
}

#[test]
fn an_update_replaces_every_file() {
    let root = tempfile::tempdir().unwrap();
    let runtime = runtime(root.path());
    let old = package("1.0.0", GUEST)
        .install(root.path(), &runtime)
        .unwrap();
    fs::write(old.dir.join("left"), "").unwrap();
    let new = package("1.1.0", GUEST)
        .install(root.path(), &runtime)
        .unwrap();
    assert_eq!(new.dir, old.dir);
    assert!(!new.dir.join("left").exists());
    let found = installed(root.path(), &TED);
    assert_eq!(found.len(), 1);
    assert_eq!(
        found[0].manifest.as_ref().unwrap().version,
        Version::new(1, 1, 0)
    );
    let temporary = fs::read_dir(root.path())
        .unwrap()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with(".tmp-"))
        .count();
    assert_eq!(temporary, 0);
}

/// Windows does not move a folder with a file in use.
#[test]
fn one_running_is_replaced_and_removed() {
    let root = tempfile::tempdir().unwrap();
    let runtime = runtime(root.path());
    let old = package("1.0.0", GUEST)
        .install(root.path(), &runtime)
        .unwrap();
    let running = runtime.start(&old.id, &old.dir, LIMITS);
    assert_eq!(say(&running, "a").as_deref(), Ok("a"));
    let new = package("1.1.0", GUEST)
        .install(root.path(), &runtime)
        .unwrap();
    assert_eq!(say(&running, "b").as_deref(), Ok("b"));
    let started = runtime.start(&new.id, &new.dir, LIMITS);
    assert_eq!(say(&started, "a").as_deref(), Ok("a"));
    ted_plugins::remove(root.path(), &new.id).unwrap();
    assert!(installed(root.path(), &TED).is_empty());
}

#[test]
fn a_module_that_does_not_work_changes_nothing() {
    let root = tempfile::tempdir().unwrap();
    let runtime = runtime(root.path());
    package("1.0.0", GUEST)
        .install(root.path(), &runtime)
        .unwrap();
    let memory = r#"(memory (export "memory") 1)"#;
    let alloc = r#"(func (export "ted_alloc") (param i32) (result i32) (i32.const 0))"#;
    let cases = [
        (
            r#"(module (import "wasi_snapshot_preview1" "fd_write" (func)))"#.to_string(),
            ModuleError::Import("wasi_snapshot_preview1.fd_write".into()),
        ),
        ("(module)".into(), ModuleError::Export("memory")),
        (
            format!("(module {memory})"),
            ModuleError::Export("ted_alloc"),
        ),
        (
            format!(r#"(module {memory} {alloc} (func (export "ted_handle")))"#),
            ModuleError::Export("ted_handle"),
        ),
    ];
    for (module, expected) in cases {
        match package("2.0.0", &module).install(root.path(), &runtime) {
            Err(InstallError::Module(error)) => assert_eq!(error, expected),
            other => panic!("{module}: {other:?}"),
        }
    }
    let found = installed(root.path(), &TED);
    assert_eq!(
        found[0].manifest.as_ref().unwrap().version,
        Version::new(1, 0, 0)
    );
}

#[test]
fn one_that_takes_too_long_is_stopped_for_good() {
    let (_root, plugin) = start(LIMITS);
    assert_eq!(say(&plugin, "a").as_deref(), Ok("a"));
    let asked = Instant::now();
    assert_eq!(say(&plugin, "loop"), Err(Stopped::TimedOut));
    let took = asked.elapsed();
    assert!(took >= LIMITS.time, "{took:?}");
    assert!(took < Duration::from_secs(5), "{took:?}");
    assert_eq!(say(&plugin, "a"), Err(Stopped::TimedOut));
}

#[test]
fn the_limit_is_for_each_message_and_not_for_all() {
    let (_root, plugin) = start(LIMITS);
    let end = Instant::now() + LIMITS.time * 3;
    while Instant::now() < end {
        assert_eq!(say(&plugin, "a").as_deref(), Ok("a"));
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn one_that_crashes_or_answers_nonsense_is_stopped() {
    for message in ["crash", "out", "grow"] {
        let (_root, plugin) = start(LIMITS);
        assert!(
            matches!(say(&plugin, message), Err(Stopped::Failed(_))),
            "{message}"
        );
        assert!(say(&plugin, "a").is_err(), "{message}");
    }
}

#[test]
fn one_that_never_finishes_loading() {
    let root = tempfile::tempdir().unwrap();
    let runtime = runtime(root.path());
    let module = GUEST.replace(
        "(memory (export",
        "(func $start (loop $again (br $again))) (start $start) (memory (export",
    );
    let plugin = package("1.0.0", &module)
        .install(root.path(), &runtime)
        .unwrap();
    let plugin = runtime.start(&plugin.id, &plugin.dir, LIMITS);
    assert_eq!(say(&plugin, "a"), Err(Stopped::TimedOut));
}

#[test]
fn one_without_its_module() {
    let root = tempfile::tempdir().unwrap();
    let id = PluginId::new("demo").unwrap();
    let plugin = runtime(root.path()).start(&id, root.path(), LIMITS);
    assert!(matches!(say(&plugin, "a"), Err(Stopped::NotLoaded(_))));
}

#[test]
fn a_message_nobody_waits_for_is_skipped() {
    let (_root, plugin) = start(Limits {
        time: Duration::from_secs(20),
        ..LIMITS
    });
    // While the plugin is busy with the first one, the second loses its turn.
    let slow = plugin.call(b"slow".to_vec());
    drop(plugin.call(b"crash".to_vec()));
    assert_eq!(say(&plugin, "n").as_deref(), Ok("2"));
    assert_eq!(wait(slow), Ok(b"slow".to_vec()));
}

#[test]
fn plugins_do_not_stop_each_other() {
    let (_one, hung) = start(LIMITS);
    let (_two, fine) = start(LIMITS);
    let answer = hung.call(b"loop".to_vec());
    let end = Instant::now() + LIMITS.time * 2;
    while Instant::now() < end {
        assert_eq!(say(&fine, "a").as_deref(), Ok("a"));
    }
    assert_eq!(wait(answer), Err(Stopped::TimedOut));
    assert_eq!(say(&fine, "a").as_deref(), Ok("a"));
}

/// Answers every analysis with bytes 0 to 3 as a keyword, and 5 to 8 as a link to a type.
const ANALYZER: &str = r#"
(module
  (memory (export "memory") 2)
  (data (i32.const 0) "{\"links\":[[5,8,\"type\",\"Foo\"]]}\0a\00\00\00\00\03\00\00\00\02\00\00\00")
  (func (export "ted_alloc") (param i32) (result i32) (i32.const 1024))
  (func (export "ted_handle") (param i32 i32) (result i64) (i64.const 43)))
"#;

#[test]
fn a_language_of_a_plugin_colors_a_document() {
    let root = tempfile::tempdir().unwrap();
    let host = Host::new(root.path());
    let language = "[[languages]]\nid = \"demo\"\nname = \"Demo\"\nextensions = [\"demo\"]\n\
                    analyze = true\n";
    package_with("1.0.0", ANALYZER, language)
        .install(root.path(), host.runtime())
        .unwrap();
    let plugins = installed(root.path(), &TED);
    let added = add_languages(&host, &plugins[0]);
    assert_eq!(added.len(), 1);
    let language = Language::detect(Path::new("a.demo"));
    assert_eq!(language, added[0]);
    let buffer = Buffer::from_text("the @Foo here");
    let tree = SyntaxTree::parse(language, &buffer, None, 1000).unwrap();
    assert_eq!(
        tree.highlights(&buffer, 0..13),
        [HighlightSpan {
            range: 0..3,
            highlight: Highlight::Keyword
        }]
    );
    assert_eq!(
        tree.link_at(6),
        Some((5..8, ConfigTarget::Type("Foo".into())))
    );
    language.remove();
}
