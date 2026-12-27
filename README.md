# FastShot

Быстрые скриншоты с разметкой для KDE Plasma (Wayland).

Кадр снимается напрямую через KWin (`org.kde.KWin.ScreenShot2`) ещё до открытия окна, поэтому на снимке
именно тот момент, когда вы нажали клавишу. Рисование происходит поверх замороженной картинки.

## Сборка и установка

```sh
sudo pacman -S --needed base-devel rust   # если стоит rustup, пакет rust не нужен
git clone https://github.com/Woysful/FastShot
cd FastShot
./build.sh -i
```

Скрипт собирает обычный пакет Arch в `dist/` и с ключом `-i` ставит его через pacman.
Без ключа пакет только собирается; установить позже: `sudo pacman -U dist/fastshot-*.pkg.tar.zst`.
Обновление: `git pull && ./build.sh -i`. Удаление: `sudo pacman -R fastshot`.

В distrobox с Arch соберите пакет без `-i`, а `pacman -U` выполните в основной системе.

AppImage и Flatpak не подходят: KWin даёт право на захват только программе, чей путь совпадает
с указанным в `.desktop`-файле, поэтому и `cargo run` получает отказ.

Если устанавливали старым `install.sh`, удалите `~/.local/bin/fastshot` и
`~/.local/share/applications/io.github.woysful.fastshot.desktop`.

### Горячая клавиша

Параметры системы → Клавиатура → Комбинации клавиш. Сначала уберите <kbd>Print</kbd> у Spectacle,
затем добавьте FastShot и назначьте клавиши нужным действиям.

## Режимы

| Команда | Что снимает |
|---|---|
| `fastshot` | область на активном мониторе |
| `fastshot screen` | активный монитор |
| `fastshot all` | все мониторы |
| `fastshot window` | активное окно |
| `fastshot pick` | окно по клику |
| `fastshot edit файл.png` | разметка готовой картинки |
| `fastshot config` | настройки |

Для `screen`, `all`, `window`, `pick` флаги `--save` и `--copy` делают снимок без редактора.
`--delay N` — задержка в секундах.

## В редакторе

| Клавиша | Действие |
|---|---|
| <kbd>Ctrl+C</kbd>, <kbd>Enter</kbd> | копировать и закрыть |
| <kbd>Ctrl+S</kbd> | сохранить и закрыть |
| <kbd>Ctrl+Z</kbd> / <kbd>Ctrl+Shift+Z</kbd> | отменить / повторить |
| <kbd>Ctrl+A</kbd> | выделить всё |
| <kbd>Esc</kbd> | закрыть (при вводе текста — отменить текст) |
| <kbd>V P L A R E M T X B</kbd> | выделение, карандаш, линия, стрелка, прямоугольник, эллипс, маркер, текст, пикселизация, размытие |
| <kbd>Shift</kbd> при рисовании | квадрат, круг, линии с шагом 45° |
| <kbd>Shift+Enter</kbd> в тексте | новая строка |

Клавиши работают и в русской/украинской раскладке.

> Пикселизацию и размытие иногда можно восстановить. Пароли и ключи надёжнее закрывать
> прямоугольником с заливкой.

## Настройки

`~/.config/fastshot/config.toml` (или `fastshot config`):

```toml
save_dir = "~/Pictures/Screenshots"
filename_template = "<yyyy>-<MM>/<title>--<yyyy>-<MM>-<dd>-(<HH>h-<mm>m)"
format = "png"            # png, jpg, webp, avif, bmp, tiff, qoi
quality = 90              # jpg, webp (100 = без потерь), avif
include_cursor = false
window_decorations = true
window_shadow = false
notify = true
```

Переменные шаблона: `<yyyy> <yy> <MM> <dd> <HH> <mm> <ss> <ms> <unix> <title> <app> <mode> <w> <h>`,
счётчик `<#>` или `<####>`. Символ `/` создаёт поддиректорию. Существующие файлы не перезаписываются.

## Ограничения первой версии

- Выделение области работает в пределах одного монитора.
- Нарисованные объекты нельзя подвинуть, только отменить.
- Поддерживается только KWin.
