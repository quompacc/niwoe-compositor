#!/bin/sh
# Öffnet das Probefenster mit einem Terminal und einem Firefox mit eigenem, leerem Profil.
cd "$(dirname "$0")" || exit 1
profil="${XDG_CACHE_HOME:-$HOME/.cache}/niwoe-compositor/firefox"
mkdir -p "$profil"
[ -x target/fest/release/niwoe-compositor ] || cargo build --release --target-dir target/fest || exit 1
exec target/fest/release/niwoe-compositor kitty "firefox --new-instance --profile $profil about:blank"
