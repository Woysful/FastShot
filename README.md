# FastShot

A fast screenshot tool for KDE Plasma on Wayland. Take a screenshot, draw on it, then copy or save it.

## Features

- Capture a region, a screen, all screens or a window
- Arrows, shapes, pencil, highlighter, text, pixelate and blur
- Magnifier with pixel colour
- Save as PNG, JPG, WebP, AVIF, BMP, TIFF or QOI
- Your own file name template, with sub-folders

## Requirements

KDE Plasma on Wayland. GNOME and other desktops are not supported.

## Install

Download a package from [Releases](https://github.com/Woysful/FastShot/releases), then run:

```sh
sudo pacman -U fastshot-*.pkg.tar.zst   # Arch, EndeavourOS
sudo apt install ./fastshot_*.deb       # Debian, Ubuntu
sudo dnf install ./fastshot-*.rpm       # Fedora
```

Start **FastShot** from the application menu.

## Keyboard shortcut

Open *System Settings → Keyboard → Shortcuts*. First remove <kbd>Print</kbd> from Spectacle, then give it
to FastShot. If FastShot is not in the list, log out and back in.

## In the editor

| Key | Action |
|---|---|
| <kbd>Ctrl+C</kbd> | Copy |
| <kbd>Ctrl+S</kbd> | Save |
| <kbd>Ctrl+Z</kbd> | Undo |
| <kbd>Esc</kbd> | Close |
| <kbd>Z</kbd> | Magnifier (<kbd>Ctrl</kbd>+wheel zooms, <kbd>Alt</kbd>+wheel resizes) |

Hide passwords with a filled rectangle: blur can sometimes be reversed.

## Settings

Press the gear button in the editor, or run `fastshot config`.

## Build from source

```sh
git clone https://github.com/Woysful/FastShot
cd FastShot
./build.sh -i          # Arch
./build-packages.sh    # .deb and .rpm, needs podman
```

## License

[GPL-3.0](LICENSE)
