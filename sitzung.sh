#!/bin/sh
# Startet den eigenen Kompositor als richtige Sitzung, ohne niri. Von einer Konsole aus:
#
#   1. im Desktop abmelden   2. Strg+Alt+F2, anmelden   3. exec ~/Projekte/niwoe-compositor/sitzung.sh
#
# Mit exec endet die Anmeldung zusammen mit der Sitzung. Zurück geht es mit Super+Umschalt+E, dann
# Strg+Alt+F1. Es gelten die eigenen Einstellungen und Dateien, nichts wird installiert.
hier=$(dirname "$(realpath "$0")")
cd "$HOME" || exit 1

# Nach exec käme sofort wieder die Anmeldung und niemand könnte es lesen.
halt() {
    printf '\n%s\n\nWeiter mit der Eingabetaste. ' "$1" >&2
    read -r _
    exit 1
}
if [ -n "$WAYLAND_DISPLAY$DISPLAY" ]; then
    halt "Das hier braucht eine Konsole ohne Desktop (Strg+Alt+F2). Im Desktop: probieren.sh"
fi
# Zwei Leisten desselben Benutzers kämen sich in die Quere.
if pgrep -u "$(id -u)" -x niri >/dev/null; then
    halt "Der Desktop läuft noch. Mit Strg+Alt+F1 dorthin zurück, im Startmenü abmelden, dann noch einmal."
fi
kompositor="$hier/target/fest/release/niwoe-compositor"
[ -x "$kompositor" ] || halt "Es fehlt: $kompositor"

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
dbus-run-session sh -c '
if command -v gnome-keyring-daemon >/dev/null; then
    (gnome-keyring-daemon --start --components=secrets >/dev/null 2>&1 &)
fi
exec "$kompositor" --session "$start"' >"$log/kompositor.log" 2>&1 && exit 0
tail -n 15 "$log/kompositor.log"
halt "Die Sitzung ist mit einem Fehler zu Ende gegangen. Alles steht in $log/kompositor.log"
