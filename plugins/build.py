#!/usr/bin/env python3
"""Builds the external plugins into .tedplugin packages (docs/plugins.md).

    plugins/build.py [ID ...]

Without ids, every one of plugins/external. The packages go to plugins/external/target/packages.
It needs the wasm32-unknown-unknown target of Rust: `rustup target add wasm32-unknown-unknown`, or
the rust-wasm package in Arch Linux.
"""

import pathlib
import subprocess
import sys
import tomllib
import zipfile

TARGET = "wasm32-unknown-unknown"
ROOT = pathlib.Path(__file__).resolve().parent / "external"
PACKAGES = ROOT / "target" / "packages"


def package(plugin: pathlib.Path) -> pathlib.Path:
    manifest = tomllib.loads((plugin / "plugin.toml").read_text())
    crate = tomllib.loads((plugin / "Cargo.toml").read_text())["package"]
    if manifest["id"] != plugin.name or crate["name"] != plugin.name:
        sys.exit(f"{plugin.name}: plugin.toml and Cargo.toml must have the name of the folder")
    if manifest["version"] != crate["version"]:
        sys.exit(f"{plugin.name}: plugin.toml and Cargo.toml have different versions")
    subprocess.run(
        ["cargo", "build", "--locked", "--release", "--target", TARGET, "-p", plugin.name],
        cwd=ROOT,
        check=True,
    )
    module = ROOT / "target" / TARGET / "release" / f"{plugin.name.replace('-', '_')}.wasm"
    files = {"plugin.toml": plugin / "plugin.toml", "plugin.wasm": module}
    # Icons and anything else it carries.
    assets = plugin / "assets"
    files |= {
        path.relative_to(assets).as_posix(): path
        for path in sorted(assets.rglob("*"))
        if path.is_file()
    }
    PACKAGES.mkdir(parents=True, exist_ok=True)
    path = PACKAGES / f"{manifest['id']}-{manifest['version']}.tedplugin"
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as output:
        for name, source in files.items():
            # A fixed date: the same files make the same package.
            output.writestr(zipfile.ZipInfo(name), source.read_bytes(), zipfile.ZIP_DEFLATED)
    return path


def main() -> None:
    names = sys.argv[1:] or sorted(path.parent.name for path in ROOT.glob("*/plugin.toml"))
    for name in names:
        path = package(ROOT / name)
        print(f"{path.relative_to(ROOT.parent.parent)}  {path.stat().st_size / 1024:.0f} KB")


if __name__ == "__main__":
    main()
