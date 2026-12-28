#!/bin/sh
# Startet den eigenen Kompositor als richtige Sitzung, ohne niri. Von einer Konsole aus:
#
#   1. im Desktop abmelden   2. Strg+Alt+F2, anmelden   3. exec ~/Projekte/niwoe-compositor/sitzung.sh
#
# Mit exec endet die Anmeldung zusammen mit der Sitzung. Zurück geht es mit Super+Umschalt+E, dann
# Strg+Alt+F1. Es gelten die eigenen Einstellungen und Dateien, nichts wird installiert.
hier=$(dirname "$(realpath "$0")")
cd "$HOME" || exit 1
if [ -n "$WAYLAND_DISPLAY$DISPLAY" ]; then
    echo "Das hier braucht eine Konsole ohne Desktop (Strg+Alt+F2). Im Desktop: probieren.sh" >&2
    exit 1
fi
# Zwei Leisten desselben Benutzers kämen sich in die Quere.
if pgrep -u "$(id -u)" -x niri >/dev/null; then
    echo "niri läuft noch. Bitte dort zuerst abmelden." >&2
    exit 1
fi
kompositor="$hier/target/fest/release/niwoe-compositor"
[ -x "$kompositor" ] || { echo "Es fehlt: $kompositor" >&2; exit 1; }

# Eine neuere Leiste nebenan geht vor, wie in probieren.sh.
neu="$hier/../niwoe-shell-leiste/target/fest/release"
if [ -x "$neu/niwoe-shell" ]; then
    PATH="$(realpath "$neu"):$PATH"
    NIWOE_PLAYER_LUA="$(realpath "$neu/../../../system/player/niwoe.lua")"
    export NIWOE_PLAYER_LUA
fi

flatpak=${XDG_DATA_HOME:-$HOME/.local/share}/flatpak/exports/share:/var/lib/flatpak/exports/share
export XDG_DATA_DIRS="$flatpak:${XDG_DATA_DIRS:-/usr/local/share:/usr/share}"
export XDG_CONFIG_DIRS="$hier/system/xdg:${XDG_CONFIG_DIRS:-/etc/xdg}"
export XDG_CURRENT_DESKTOP=NIWOE XDG_SESSION_TYPE=wayland XDPW_PERSIST_MODE=transient

log=${XDG_STATE_HOME:-$HOME/.local/state}/niwoe
mkdir -p "$log" && chmod 700 "$log"
export kompositor start="$hier/system/start.sh"
exec dbus-run-session sh -c '
if command -v gnome-keyring-daemon >/dev/null; then
    (gnome-keyring-daemon --start --components=secrets >/dev/null 2>&1 &)
fi
exec "$kompositor" --session "$start"' >"$log/kompositor.log" 2>&1
