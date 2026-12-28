#!/bin/sh
# Öffnet das Probefenster mit einem Terminal und einem Firefox mit eigenem, leerem Profil.
cd "$(dirname "$0")" || exit 1
eigen="${XDG_CACHE_HOME:-$HOME/.cache}/niwoe-compositor"
mkdir -p "$eigen/firefox" "$eigen/schemas"
[ -x target/fest/release/niwoe-compositor ] || cargo build --release --target-dir target/fest || exit 1

# Firefox zeigt nur die Fensterknöpfe, die GTK vorgibt, und das ist sonst allein das Schließen.
# Die Vorgabe gilt nur für dieses Probefenster, die Einstellungen des Nutzers bleiben unberührt.
schemas=/usr/share/glib-2.0/schemas
cp "$schemas/org.gnome.desktop.enums.xml" "$eigen/schemas/" &&
    sed "s/'appmenu:close'/'appmenu:minimize,maximize,close'/" \
        "$schemas/org.gnome.desktop.wm.preferences.gschema.xml" \
        >"$eigen/schemas/org.gnome.desktop.wm.preferences.gschema.xml" &&
    glib-compile-schemas "$eigen/schemas"

exec target/fest/release/niwoe-compositor kitty \
    "env -u GTK_USE_PORTAL GSETTINGS_SCHEMA_DIR=$eigen/schemas firefox --new-instance --profile $eigen/firefox about:blank"
