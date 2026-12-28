# FastShot

Fast screenshots with annotations for KDE Plasma (Wayland).

The frame is taken directly from KWin (`org.kde.KWin.ScreenShot2`) before any window is opened, and all
drawing happens on top of that frozen image.

## Build and install

```sh
sudo pacman -S --needed base-devel rust   # skip rust if you use rustup
git clone https://github.com/Woysful/FastShot
cd FastShot
./build.sh -i
```

The script builds a regular Arch package into `dist/`; `-i` also installs it with pacman.
Without `-i`, install it later with `sudo pacman -U dist/fastshot-*.pkg.tar.zst`.
Update with `git pull && ./build.sh -i`, remove with `sudo pacman -R fastshot`.

In an Arch distrobox, build without `-i` and run `pacman -U` on the host.

AppImage and Flatpak are not offered: KWin only grants screen capture to a program whose path matches
its `.desktop` file, which is also why `cargo run` is refused.

## Keyboard shortcuts

The package lists FastShot under *System Settings → Keyboard → Shortcuts* (log out and back in if it
does not show up). Free the <kbd>Print</kbd> key in Spectacle first, then assign keys to the FastShot actions.

## Modes

| Command | Captures |
|---|---|
| `fastshot` | a region of the active monitor |
| `fastshot screen` | the active monitor |
| `fastshot all` | all monitors |
| `fastshot window` | the active window |
| `fastshot pick` | a window you click |
| `fastshot edit file.png` | annotates an existing image |
| `fastshot config` | opens the settings (also the gear button in the editor) |

With `screen`, `all`, `window` and `pick`, the `--save` and `--copy` flags skip the editor.
`--delay N` waits N seconds. Set `FASTSHOT_TIMING=1` to print how long capture and startup take.

## Editor

| Key | Action |
|---|---|
| <kbd>Ctrl+C</kbd>, <kbd>Enter</kbd> | copy and close |
| <kbd>Ctrl+S</kbd> | save and close |
| <kbd>Ctrl+Z</kbd> / <kbd>Ctrl+Shift+Z</kbd> | undo / redo |
| <kbd>Ctrl+A</kbd> | select everything |
| <kbd>Esc</kbd> | close (while typing: discard the text) |
| <kbd>V P L A R E M T X B</kbd> | select, pencil, line, arrow, rectangle, ellipse, highlighter, text, pixelate, blur |
| <kbd>Shift</kbd> while drawing | square, circle, 45° lines |
| <kbd>Shift+Enter</kbd> in text | new line |

Shortcuts follow the physical keys, so they also work with non-Latin layouts.

> Pixelation and blur can sometimes be reversed. Cover passwords and keys with a filled rectangle.

## Settings

`~/.config/fastshot/config.toml`, or `fastshot config`:

```toml
save_dir = "~/Pictures/Screenshots"
filename_template = "<yyyy>-<MM>/<title>--<yyyy>-<MM>-<dd>-(<HH>h-<mm>m)"
format = "png"            # png, jpg, webp, avif, bmp, tiff, qoi
quality = 90              # jpg, webp (100 = lossless), avif
include_cursor = false
window_decorations = true
window_shadow = false
notify = true
```

Template tokens: `<yyyy> <yy> <MM> <dd> <HH> <mm> <ss> <ms> <unix> <title> <app> <mode> <w> <h>` and the
counter `<#>` or `<####>`. `/` creates a sub-directory. Existing files are never overwritten.

## Limitations

- A region cannot span two monitors.
- Drawn objects cannot be moved, only undone.
- Only KWin is supported.
