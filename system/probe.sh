#!/bin/sh
# Läuft im Probefenster, vor der Leiste (siehe probieren.sh): was es für die Bildschirmfreigabe braucht.

# Was der Bus startet (das Portal), soll das Probefenster sehen und nicht den Desktop außen.
dbus-update-activation-environment WAYLAND_DISPLAY NIRI_SOCKET \
    XDG_CURRENT_DESKTOP XDG_SESSION_TYPE XDPW_PERSIST_MODE

# Ein eigenes PipeWire, nur für Bilder. Unter eigenem Namen: das übliche startet einen WirePlumber, der
# die echten Tongeräte und Kameras des Rechners öffnet.
if [ -x /usr/libexec/xdg-desktop-portal-wlr ]; then
    mkdir -p "$HOME/.config/pipewire" "$HOME/.config/wireplumber/wireplumber.conf.d"
    cp /usr/share/pipewire/pipewire.conf "$HOME/.config/pipewire/probe.conf"
    cat >"$HOME/.config/wireplumber/wireplumber.conf.d/probe.conf" <<EOF
wireplumber.profiles = {
  probe = {
    inherits = [ main ]
    hardware.audio = disabled
    hardware.bluetooth = disabled
    hardware.video-capture = disabled
  }
}
EOF
    pipewire -c probe.conf &
    bilder=$!
    # WirePlumber endet mit PipeWire.
    trap 'kill $bilder' EXIT
    sleep 0.3
    wireplumber -p probe &
fi

niwoe-shell
