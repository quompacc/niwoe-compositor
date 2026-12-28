#!/bin/sh
# Öffnet das Probefenster: der eigene Kompositor mit der NIWOE-Leiste. Ist nebenan eine neuere gebaut
# (niwoe-shell-leiste/target/fest), nimmt er die, sonst die installierte.
#
# Die Leiste darin ist eine zweite. Damit sie der echten nichts wegnimmt, hat die Probe ein eigenes
# Heimverzeichnis und einen eigenen Sitzungsbus. Den Systembus erreicht sie nicht: Netzwerk,
# Bluetooth und Ausschalten wirken in der Probe also nicht. Neu anfangen: den Ordner $eigen löschen.
cd "$(dirname "$0")" || exit 1
eigen="${XDG_CACHE_HOME:-$HOME/.cache}/niwoe-compositor"
heim="$eigen/heim"
lauf="${XDG_RUNTIME_DIR:?}/niwoe-probe"
mkdir -p "$heim/.config/niwoe" "$eigen/schemas" "$eigen/leer" "$lauf"
chmod 700 "$lauf"
[ -x target/fest/release/niwoe-compositor ] || cargo build --release --target-dir target/fest || exit 1

# Beim ersten Mal Darstellung und Farben wie auf dem Rechner; danach merkt sich die Probe ihre eigenen.
if [ ! -e "$heim/.config/niwoe/config.toml" ]; then
    {
        echo '[general]'
        sed -n '/^\[general\]/,/^\[[^g]/{/^layout = /p;/^theme = /p}' \
            "${XDG_CONFIG_HOME:-$HOME/.config}/niwoe/config.toml"
        printf '\n[input]\n'
        grep -E '^keyboard_layout = ' "${XDG_CONFIG_HOME:-$HOME/.config}/niwoe/config.toml"
    } >"$heim/.config/niwoe/config.toml"
fi

# Wie bei der ersten echten Anmeldung (niwoe-session): die Vorlagen für niri und kitty. Aus der von
# niri liest die Leiste die Kurzbefehle, die von kitty macht das Terminal zu Glas.
vorlage() {
    [ -e "$heim/.config/$2" ] || { mkdir -p "$heim/.config/${2%/*}" && cp "$1" "$heim/.config/$2"; }
}
vorlage /etc/niwoe/niri/config.kdl niri/config.kdl
vorlage /etc/niwoe/kitty/kitty.conf kitty/kitty.conf

# Wer in der Probe was freigibt: siehe die beiden Dateien. Ohne das Paket xdg-desktop-portal-wlr gibt es
# hier keine Bildschirmfreigabe, alles andere geht.
mkdir -p "$heim/.config/xdg-desktop-portal" "$heim/.config/xdg-desktop-portal-wlr"
cp system/xdg/xdg-desktop-portal/niwoe-portals.conf "$heim/.config/xdg-desktop-portal/niwoe-portals.conf"
cp system/xdg-desktop-portal-wlr.conf "$heim/.config/xdg-desktop-portal-wlr/NIWOE"

# Firefox zeigt nur die Fensterknöpfe, die GTK vorgibt, und das ist sonst allein das Schließen.
schemas=/usr/share/glib-2.0/schemas
cp "$schemas/org.gnome.desktop.enums.xml" "$eigen/schemas/" &&
    sed "s/'appmenu:close'/'appmenu:minimize,maximize,close'/" \
        "$schemas/org.gnome.desktop.wm.preferences.gschema.xml" \
        >"$eigen/schemas/org.gnome.desktop.wm.preferences.gschema.xml" &&
    glib-compile-schemas "$eigen/schemas"

neu="$PWD/../niwoe-shell-leiste/target/fest/release"
if [ -x "$neu/niwoe-shell" ]; then
    PATH="$neu:$PATH"
    # Its player reads its controls from a file of its own.
    export NIWOE_PLAYER_LUA="$(realpath "$neu/../../../system/player/niwoe.lua")"
    # Name und Symbol der Einstellungen und des Stores, solange die installierte Leiste sie nicht hat.
    mkdir -p "$heim/.local/share/applications"
    cp "$neu"/../../../system/shell/*.desktop "$heim/.local/share/applications/"
fi

# Alle Programme schreiben in eine Datei, wie in der echten Sitzung. Hier erscheint nur, was den
# Kompositor selbst betrifft.
protokoll="$eigen/protokoll.log"
echo "Protokoll: $protokoll"
env -u NIRI_SOCKET -u DISPLAY -u DBUS_SESSION_BUS_ADDRESS -u GTK_USE_PORTAL \
    -u XDG_CONFIG_HOME -u XDG_DATA_HOME -u XDG_STATE_HOME -u XDG_CACHE_HOME \
    HOME="$heim" XDG_RUNTIME_DIR="$lauf" XDG_CONFIG_DIRS="$eigen/leer" \
    WAYLAND_DISPLAY="$XDG_RUNTIME_DIR/${WAYLAND_DISPLAY:?}" \
    DBUS_SYSTEM_BUS_ADDRESS=unix:path=/nicht-erreichbar \
    GSETTINGS_SCHEMA_DIR="$eigen/schemas" \
    XDG_CURRENT_DESKTOP=NIWOE XDG_SESSION_TYPE=wayland XDPW_PERSIST_MODE=transient \
    dbus-run-session target/fest/release/niwoe-compositor system/probe.sh "$@" >"$protokoll" 2>&1
ende=$?
grep -E '(WARN|ERROR).*niwoe_compositor' "$protokoll"
exit $ende
