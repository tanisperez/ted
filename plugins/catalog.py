#!/usr/bin/env python3
"""The catalog of plugins of ted.tanis.codes/plugins (docs/plugins.md). Standard library only.

    plugins/catalog.py add PACKAGE --url URL --info FILE [--date YYYY-MM-DD]
    plugins/catalog.py check [--download]
    plugins/catalog.py build SITE_DIR
    plugins/catalog.py test

`plugins/catalog` has a file per plugin, with every version published: the address of its package,
its SHA-256 and the text of its plugin.toml, so a change in what a plugin may do shows in the diff.

- `add` writes a version there. FILE is the catalog.toml of the plugin: `about`, `keywords` and
  `[notes]`, with what each version changes.
- `check` finds what is wrong in those files. `--download` compares the packages too.
- `build` writes catalog.json, which ted reads, and the pages, in the assembled site, and puts them
  in its menu and its sitemap. It is run by the website workflow, never on site/ itself. With no
  plugin published it does nothing.
- `test` does all of it in a temporary folder with the packages of plugins/build.py.
"""

import argparse
import datetime
import hashlib
import html
import io
import json
import pathlib
import re
import shutil
import sys
import tempfile
import tomllib
import urllib.request
import zipfile

HERE = pathlib.Path(__file__).resolve().parent
CATALOG = HERE / "catalog"
BASE = "https://ted.tanis.codes/"
GUIDE = "https://github.com/tanisperez/ted/blob/main/docs/plugins.md"
FORMAT = 1
MAX_PACKAGE = 32 * 1024 * 1024

ID = re.compile(r"(?=.{1,40}$)[a-z][a-z0-9]*(-[a-z0-9]+)*")
VERSION = re.compile(r"(\d+)\.(\d+)\.(\d+)")
FIELDS = {"version", "date", "notes", "url", "sha256", "size", "manifest"}


def order(version: str) -> tuple[int, ...]:
    return tuple(map(int, version.split(".")))


def manifest_of(package: bytes) -> str:
    with zipfile.ZipFile(io.BytesIO(package)) as file:
        return file.read("plugin.toml").decode()


def load() -> list[dict]:
    return [json.loads(path.read_text()) for path in sorted(CATALOG.glob("*.json"))]


# add


def add(args: argparse.Namespace) -> None:
    package = pathlib.Path(args.package).read_bytes()
    text = manifest_of(package)
    manifest = tomllib.loads(text)
    info = tomllib.loads(pathlib.Path(args.info).read_text())
    plugin_id, version = manifest["id"], manifest["version"]
    if not ID.fullmatch(plugin_id):
        sys.exit(f"{plugin_id!r} is not a valid id")
    if version not in info["notes"]:
        sys.exit(f"{args.info} has no notes for {version}")
    path = CATALOG / f"{plugin_id}.json"
    versions = json.loads(path.read_text())["versions"] if path.exists() else []
    if any(other["version"] == version for other in versions):
        sys.exit(f"{plugin_id} {version} is already in the catalog: a version never changes")
    versions.append(
        {
            "version": version,
            "date": args.date or datetime.datetime.now(datetime.UTC).date().isoformat(),
            "notes": info["notes"][version],
            "url": args.url,
            "sha256": hashlib.sha256(package).hexdigest(),
            "size": len(package),
            "manifest": text,
        }
    )
    versions.sort(key=lambda each: order(each["version"]), reverse=True)
    plugin = {
        "id": plugin_id,
        "about": info["about"],
        "keywords": info.get("keywords", ""),
        "versions": versions,
    }
    problems = problems_of(path.stem, plugin)
    if problems:
        sys.exit("\n".join(problems))
    CATALOG.mkdir(exist_ok=True)
    path.write_text(json.dumps(plugin, indent=2, ensure_ascii=False) + "\n")
    print(f"{path}: {version}")


# check


def problems_of(name: str, plugin: dict, download: bool = False) -> list[str]:
    problems = []

    def expect(right: bool, problem: str) -> None:
        if not right:
            problems.append(f"{name}: {problem}")

    expect(plugin.get("id") == name and bool(ID.fullmatch(name)), "the id is not the file's name")
    expect(bool(plugin.get("about")), "it has no `about`")
    expect("\u2014" not in json.dumps(plugin, ensure_ascii=False), "it has an em dash")
    versions = plugin.get("versions", [])
    expect(bool(versions), "it has no versions")
    if any(set(each) != FIELDS or not VERSION.fullmatch(each["version"]) for each in versions):
        expect(False, f"each version has {', '.join(sorted(FIELDS))}, as `add` writes them")
        return problems
    numbers = [order(each["version"]) for each in versions]
    expect(numbers == sorted(set(numbers), reverse=True), "the versions are not newest first")
    for each in versions:
        version = each["version"]
        manifest = tomllib.loads(each["manifest"])
        same = manifest.get("id") == name and manifest.get("version") == version
        expect(same, f"{version} has the manifest of another one")
        expect(each["url"].startswith("https://"), f"{version} is not downloaded over https")
        expect(bool(re.fullmatch("[0-9a-f]{64}", each["sha256"])), f"{version} has no SHA-256")
        expect(bool(each["notes"]), f"{version} has no notes")
        if download and not problems:
            with urllib.request.urlopen(each["url"], timeout=60) as answer:
                package = answer.read(MAX_PACKAGE + 1)
            right = hashlib.sha256(package).hexdigest() == each["sha256"]
            expect(right, f"the package of {version} is another one")
            if right:
                expect(manifest_of(package) == each["manifest"], f"{version} has other manifest")
    return problems


def check(args: argparse.Namespace) -> None:
    plugins = load()
    paths = sorted(CATALOG.glob("*.json"))
    problems = [
        problem
        for path, plugin in zip(paths, plugins)
        for problem in problems_of(path.stem, plugin, args.download)
    ]
    if problems:
        sys.exit("\n".join(problems))
    print(f"{len(plugins)} plugins in the catalog")


# build

ICONS = json.loads((HERE / "icons.json").read_text())


def icon(name: str) -> str:
    # Lucide, ISC License.
    return f'<svg class="icon" viewBox="0 0 24 24" aria-hidden="true">{ICONS[name]}</svg>'


def icon_of(manifest: dict) -> str:
    """The same one as in ted: the first panel or command, or a language."""
    for kind in ("panels", "commands"):
        if manifest.get(kind):
            return manifest[kind][0].get("icon", "puzzle")
    return "file-code" if manifest.get("languages") else "puzzle"


def permissions_of(manifest: dict) -> list[tuple[str, str, str]]:
    """What the plugin may do, in the words of ted (`views/plugin_install.rs`): the icon, the title
    and the text."""
    asked = manifest.get("permissions", {})
    found = []
    if run := asked.get("run"):
        text = (
            "The one of your computer, and only in folders you trust."
            if asked.get("run_in_folder")
            else "Nothing else, and only in folders you trust."
        )
        found.append(("terminal", f"Runs {', '.join(run)}", text))
    if run := asked.get("run_in_folder"):
        found.append(
            (
                "folder",
                f"Runs {', '.join(run)} of the open folder",
                "It is a program that comes with the project, not with your computer. Only in"
                " folders you trust.",
            )
        )
    if read := asked.get("read"):
        found.append(("file", f"Reads {', '.join(read)}", "Those of the open folder."))
    if http := asked.get("http"):
        names = ", ".join(server.removeprefix("https://") for server in http)
        text = "Only to that address." if len(http) == 1 else "Only to those addresses."
        found.append(("cloud", f"Connects to {names}", text))
    if editor := asked.get("editor"):
        found.append(
            {
                "read": ("file-text", "Reads the open file"),
                "write": ("square-pen", "Reads and changes the open file"),
            }[editor]
            + ("Only when you use one of its commands.",)
        )
    languages = ", ".join(
        language["name"]
        for language in manifest.get("languages", [])
        if language.get("analyze") or language.get("complete") or language.get("hover")
    )
    if not found:
        text = "It does not see your files nor connect to anything."
        if languages:
            text = f"It is only given the text of the open {languages} files."
        return [("shield-check", "No permissions", text)]
    if languages:
        found.append(
            (
                "file-code",
                f"Reads the open {languages} files",
                "For their colors and their suggestions.",
            )
        )
    return found


def author_of(manifest: dict) -> str:
    author = manifest["author"]
    return "the" + author[3:] if author.startswith("The ") else author


def layout(site: pathlib.Path) -> tuple[str, str]:
    """The top and the bottom of the site's pages, from its download page, for a folder of the
    site."""
    text = (site / "install.html").read_text()
    start, end = text.index('<main id="main">'), text.index("</main>") + len("</main>")
    head, foot = text[:start], text[end:]
    head = re.sub(r'\s*<script type="application/ld\+json">.*?</script>', "", head, flags=re.S)
    head = re.sub(r'\s*<script src="js/(?!theme)[^"]*"[^>]*></script>', "", head)
    head = head.replace(' aria-current="page"', "")
    foot = re.sub(r'\s*<script src="[^"]*"[^>]*></script>', "", foot)
    relative = re.compile(r'(href|src)="(?!https?:|#|mailto:)(\./)?')
    return tuple(relative.sub(r'\1="../', part) for part in (head, foot))


def page(parts: tuple[str, str], address: str, title: str, description: str, body: str) -> str:
    head, foot = parts
    title, description = html.escape(title), html.escape(description)
    url = BASE + address

    def put(pattern: str, value: str) -> None:
        nonlocal head
        head, count = re.subn(pattern, lambda m: m[1] + value + m[2], head)
        if not count:
            sys.exit(f"install.html has nothing like {pattern}")

    put(r"(<title>)[^<]*(</title>)", title)
    put(r'(<meta (?:name|property)="(?:og:|twitter:)?description" content=")[^"]*(")', description)
    put(r'(<meta (?:name|property)="(?:og|twitter):title" content=")[^"]*(")', title)
    put(r'(<link rel="canonical" href=")[^"]*(")', url)
    put(r'(<meta property="og:url" content=")[^"]*(")', url)
    styles = '<link rel="stylesheet" href="../css/plugins.css">\n    '
    head = head.replace('<script src="../js/theme.js">', styles + '<script src="../js/theme.js">')
    return head + f'<main id="main" class="plugins">\n{body}\n    </main>' + foot


def list_page(parts: tuple[str, str], plugins: list[dict]) -> str:
    cards = []
    for plugin in plugins:
        manifest = tomllib.loads(plugin["versions"][0]["manifest"])
        words = [plugin["id"], manifest["name"], manifest["description"], manifest["author"]]
        words = " ".join([*words, plugin["keywords"]]).lower()
        permissions = "".join(
            f"<li>{icon(name)}{html.escape(title)}</li>"
            for name, title, _ in permissions_of(manifest)
        )
        cards.append(f"""                <li class="plugin" data-words="{html.escape(words)}">
                    <span class="plugin-icon">{icon(icon_of(manifest))}</span>
                    <div>
                        <h2><a href="{plugin["id"]}.html">{html.escape(manifest["name"])}</a></h2>
                        <p>{html.escape(manifest["description"])}</p>
                        <ul class="facts"><li>{manifest["version"]}</li><li>By {html.escape(author_of(manifest))}</li>{permissions}</ul>
                    </div>
                </li>""")
    body = f"""        <div class="wrap">
            <h1>Plugins</h1>
            <p class="lead">Add what you need to ted. Each plugin runs isolated and asks for its permissions first.</p>
            <label class="plugin-search" hidden>{icon("search")}<input type="search" placeholder="Search plugins" aria-label="Search plugins" autocomplete="off" spellcheck="false"></label>
            <ul class="plugin-list">
{chr(10).join(cards)}
            </ul>
            <div class="plugin-none" role="status" hidden><h2>No plugin matches</h2><p>Try another word, or make it yourself.</p></div>
            <h2>Make your own</h2>
            <p>A plugin is one file for Linux, Windows and macOS. <a href="{GUIDE}">Read the plugin guide</a>, and <a href="{GUIDE}#the-catalog">add yours to this list</a>.</p>
        </div>
        <script src="../js/plugins.js"></script>"""
    description = "Plugins for the ted text editor: what each one does and what it may do."
    return page(parts, "plugins/", "Plugins for ted", description, body)


def plugin_page(parts: tuple[str, str], plugin: dict) -> str:
    newest = plugin["versions"][0]
    manifest = tomllib.loads(newest["manifest"])
    name = html.escape(manifest["name"])
    permissions = "\n".join(
        f"""                <li><span class="permission-icon">{icon(each)}</span><div><strong>{html.escape(title)}</strong><p>{html.escape(text)}</p></div></li>"""
        for each, title, text in permissions_of(manifest)
    )
    versions = "\n".join(
        f"""                <li><strong>{each["version"]}</strong><span>ted {html.escape(tomllib.loads(each["manifest"]).get("ted", "2.0"))} or later</span><span>{html.escape(each["notes"])}</span><a href="{html.escape(each["url"])}">Download</a></li>"""
        for each in plugin["versions"]
    )
    home = manifest.get("homepage", "")
    own = f"{BASE}plugins/{plugin['id']}"
    home = f' <a href="{html.escape(home)}">Website</a>' if home and home != own else ""
    body = f"""        <div class="wrap">
            <a class="back" href="./">All plugins</a>
            <div class="plugin-head">
                <span class="plugin-icon">{icon(icon_of(manifest))}</span>
                <div><h1>{name}</h1><p>{manifest["version"]}, by {html.escape(author_of(manifest))}{home}</p></div>
                <a class="btn btn-primary" href="{html.escape(newest["url"])}">{icon("download")}Download</a>
            </div>
            <p>{html.escape(plugin["about"])}</p>
            <h2>Permissions</h2>
            <ul class="permissions">
{permissions}
            </ul>
            <h2>Install</h2>
            <p>In ted, open Settings, Plugins, Catalog and look for <strong>{name}</strong>.</p>
            <p>Without a connection, download the file and use <strong>Install from file</strong> in the same page.</p>
            <h2>Versions</h2>
            <ul class="versions">
{versions}
            </ul>
            <p class="hash">SHA-256 of {manifest["version"]}: <code>{newest["sha256"]}</code></p>
        </div>"""
    title = f"{manifest['name']}, a plugin for ted"
    return page(parts, f"plugins/{plugin['id']}", title, manifest["description"], body)


MENU = re.compile(r'(\n *)<a href="((?:\.\./)*)install\.html"[^>]*>Download</a>')


def add_to_menu(site: pathlib.Path) -> None:
    for path in site.rglob("*.html"):
        text = path.read_text()
        here = ' aria-current="page"' if path.parent == site / "plugins" else ""
        text, count = MENU.subn(
            lambda m: f'{m[0]}{m[1]}<a href="{m[2]}plugins/"{here}>Plugins</a>', text, count=1
        )
        if count:
            path.write_text(text)
        elif path.name in ("index.html", "install.html"):
            sys.exit(f"{path} has no menu")


def build(args: argparse.Namespace) -> None:
    plugins = load()
    if not plugins:
        print("No plugin published yet, the site has no catalog.")
        return
    site = pathlib.Path(args.site)
    parts = layout(site)
    out = site / "plugins"
    out.mkdir(exist_ok=True)
    keys = ("url", "sha256", "manifest")
    catalog = {
        "format": FORMAT,
        "plugins": [
            {
                "id": plugin["id"],
                "keywords": plugin["keywords"],
                "versions": [{key: each[key] for key in keys} for each in plugin["versions"]],
            }
            for plugin in plugins
        ],
    }
    (out / "catalog.json").write_text(json.dumps(catalog, ensure_ascii=False) + "\n")
    (out / "index.html").write_text(list_page(parts, plugins))
    for plugin in plugins:
        (out / f"{plugin['id']}.html").write_text(plugin_page(parts, plugin))
    add_to_menu(site)
    sitemap = site / "sitemap.xml"
    if sitemap.exists():
        addresses = ["plugins/", *(f"plugins/{plugin['id']}" for plugin in plugins)]
        urls = "".join(f"  <url><loc>{BASE}{address}</loc></url>\n" for address in addresses)
        sitemap.write_text(sitemap.read_text().replace("</urlset>", urls + "</urlset>"))
    print(f"{len(plugins)} plugins in {out}")


# test


def test(_: argparse.Namespace) -> None:
    global CATALOG
    packages = sorted((HERE / "external/target/packages").glob("*.tedplugin"))
    if not packages:
        sys.exit("there are no packages: run plugins/build.py first")
    with tempfile.TemporaryDirectory() as folder:
        folder = pathlib.Path(folder)
        site = folder / "site"
        shutil.copytree(HERE.parent / "site", site, ignore=shutil.ignore_patterns("docs-src"))
        CATALOG = folder / "catalog"
        for package in packages:
            plugin_id = tomllib.loads(manifest_of(package.read_bytes()))["id"]
            info = HERE / "external" / plugin_id / "catalog.toml"
            url = f"{BASE}{package.name}"
            add(argparse.Namespace(package=package, url=url, info=info, date=None))
        check(argparse.Namespace(download=False))
        build(argparse.Namespace(site=site))
        for path in (site / "plugins").glob("*.html"):
            for target in re.findall(r'(?:href|src)="(\.\./[^"#]*)', path.read_text()):
                # The documentation is only there after `make docs`.
                if "/docs/" not in target and not (path.parent / target).exists():
                    sys.exit(f"{path.name}: broken link {target}")


def main() -> None:
    parser = argparse.ArgumentParser(description="The catalog of plugins.")
    commands = parser.add_subparsers(required=True)
    command = commands.add_parser("add", help="add a version of a plugin")
    command.add_argument("package")
    command.add_argument("--url", required=True, help="where the package is downloaded from")
    command.add_argument("--info", required=True, help="the catalog.toml of the plugin")
    command.add_argument("--date")
    command.set_defaults(run=add)
    command = commands.add_parser("check", help="check the files of plugins/catalog")
    command.add_argument("--download", action="store_true", help="and the packages")
    command.set_defaults(run=check)
    command = commands.add_parser("build", help="add the catalog to an assembled site")
    command.add_argument("site")
    command.set_defaults(run=build)
    command = commands.add_parser("test", help="try everything with the packages just built")
    command.set_defaults(run=test)
    args = parser.parse_args()
    args.run(args)


if __name__ == "__main__":
    main()
