#!/bin/sh
# Erstes Programm der eigenen Sitzung, als /usr/libexec/niwoe-compositor-start: was zu einem Desktop gehört.
# Gestartet von niwoe-session, das auch die Umgebung setzt.
log=${XDG_STATE_HOME:-$HOME/.local/state}/niwoe

# Was der Bus startet (das Portal, Programme per Klick auf eine Meldung), soll diesen Bildschirm finden.
# Unter systemd auch, was dessen Benutzersitzung startet; dort läuft PipeWire schon.
systemd=
[ -d /run/systemd/system ] && systemd=--systemd
dbus-update-activation-environment $systemd WAYLAND_DISPLAY DISPLAY NIRI_SOCKET XDG_CURRENT_DESKTOP \
    XDG_SESSION_TYPE XDG_DATA_DIRS XCURSOR_THEME XCURSOR_SIZE XDPW_PERSIST_MODE

# Ohne DISPLAY: nur für den Piepton von X11 liefe sonst von Anfang an ein X-Server.
[ -n "$systemd" ] || env -u DISPLAY pipewire &
niwoe-polkit-agent >"$log/polkit.log" 2>&1 &
exec niwoe-shell >"$log/shell.log" 2>&1
