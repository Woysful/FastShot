#!/usr/bin/env bash
# Builds FastShot and installs it for the current user.
#   ./install.sh              build and install
#   ./install.sh --uninstall  remove the binary and the desktop entry
set -euo pipefail
cd "$(dirname "$(readlink -f "$0")")"

bin="$HOME/.local/bin/fastshot"
desktop="${XDG_DATA_HOME:-$HOME/.local/share}/applications/io.github.woysful.fastshot.desktop"

refresh() {
    # KWin looks up the capture permission in KDE's application cache.
    if command -v kbuildsycoca6 >/dev/null; then kbuildsycoca6 >/dev/null 2>&1 || true; fi
}

if [[ "${1:-}" == "--uninstall" ]]; then
    rm -f "$bin" "$desktop"
    refresh
    echo "FastShot удалён (настройки в ~/.config/fastshot оставлены)."
    exit 0
fi

cargo build --release --locked
install -Dm755 target/release/fastshot "$bin"
mkdir -p "$(dirname "$desktop")"
sed "s|@BIN@|$bin|g" assets/fastshot.desktop > "$desktop"
refresh

echo "Установлено: $bin"
echo "Назначьте горячую клавишу: Параметры системы → Клавиатура → Комбинации клавиш → FastShot."
