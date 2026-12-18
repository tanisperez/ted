# ted icon

`ted.svg` is the master: since 1.6.0 (#201), K4 of the design's `ted temas` page, a black tile
with indented lines of code in Blue Moon's syntax colors and a white cursor, black so it goes with
every color theme (until then, the indigo square with braces of the 0.5.0 design). Since 0.7.0 (#97) the
square fills the whole canvas, with Postino's corner radius, and the symbol is scaled to match, so
both apps look the same size in a dock or a taskbar (design page `ted 0.7.0`). It is the same file
as `crates/ted-app/assets/ted.svg`, which the title bar, the empty state and About paint, and as
`site/img/logo.svg`.

The PNG sizes under `png/` and the Windows icon are generated from it and committed:

```
for s in 16 24 32 48 64 128 256 512 1024; do
  rsvg-convert -w $s -h $s ted.svg -o png/ted-$s.png
done
magick png/ted-{16,24,32,48,64,128,256}.png ../../crates/ted-app/assets/ted.ico
cp png/ted-512.png ../../site/img/icon-512.png
```

The macOS `.icns` is built from these PNGs at bundle time (`iconutil`, see `packaging/macos`).

## Document icons

`documents/` holds the icons of the files ted opens when the user makes it their default app:
variant 2a of the design's `ted document icon` page, a white page with the ted icon and the type under
it, in the black of the app icon since 1.6.0 (`MD`, `TXT`, `LOG`, ...), without the type below 40 px. One `<type>.svg` master, one `.ico`
(Windows) and one `.icns` (macOS) per type, all generated and committed:

```
python3 packaging/icons/documents/generate.py [telaio/crates/telaio-ui/assets/fonts]
```

It needs `rsvg-convert`, Pillow and telaio's Geist fonts (read through a private fontconfig).
The Windows installer installs the `.ico` files in `{app}\icons` and points one ProgID per
extension (`ted.md`, ...) at them; `packaging/macos/bundle.sh` copies the `.icns` files into the
bundle, named by `CFBundleTypeIconFile` in `Info.plist`. Neither takes over a file type: the
user chooses ted with Open with. Linux has no per-app document icon (the icon follows the MIME
type and the theme), so the Linux packages install none: ted itself gives the SVG masters, built
into the binary, to the MIME types whose default app is ted, in the user's own MIME database,
when the user turns it on in Settings (`ted-workspace/src/mime_icons.rs`).
