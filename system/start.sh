#!/bin/sh
# Läuft in der eigenen Sitzung als erstes Programm (siehe sitzung.sh): was zu einem Desktop gehört.
hier=$(dirname "$0")
log=${XDG_STATE_HOME:-$HOME/.local/state}/niwoe

# Was der Bus startet (das Portal, Programme per Klick auf eine Meldung), soll diesen Bildschirm finden.
dbus-update-activation-environment WAYLAND_DISPLAY NIRI_SOCKET XDG_CURRENT_DESKTOP XDG_SESSION_TYPE \
    XDG_CONFIG_DIRS XDG_DATA_DIRS XCURSOR_THEME XCURSOR_SIZE XDPW_PERSIST_MODE

pipewire &
niwoe-polkit-agent >"$log/polkit.log" 2>&1 &
# Bildschirm freigeben; ohne das Paket gibt es das nicht, alles andere geht.
if [ -x /usr/libexec/xdg-desktop-portal-wlr ]; then
    /usr/libexec/xdg-desktop-portal-wlr -c "$hier/xdg-desktop-portal-wlr.conf" >"$log/freigabe.log" 2>&1 &
fi
exec niwoe-shell >"$log/shell.log" 2>&1
