# Regeln

- Der Nutzer hat am 28.12.2026 einen eigenen Kompositor bestellt; das hebt „kein Smithay“ aus `niwoe-shell` auf.
- Aus niri, COSMIC, KDE und GNOME nur die Methode übernehmen, keinen Code.
- `desk/` bleibt frei von Wayland. Jede Fensterregel bekommt dort einen Test.
- Kein Fenster wandert wegen eines anderen. Nichts geht nur mit der Tastatur.
- Aussehen (Farbe, Rundung, Schatten, Unschärfe, Glas, Maße) kommt nur aus `niwoe-tokens`, nie aus eigenen Konstanten hier (Nutzer, 30.12.2026). Fehlt dort ein Wert, wird er dort ergänzt.
- Nur neu zeichnen, wenn sich etwas ändert. Keine Datei über 600 Zeilen. Neue Abhängigkeiten nur nach Rückfrage.
- Nie in der laufenden Sitzung testen, sondern mit `--probe`; das Fenster (`nested`) darin starten.
- Vor jedem Commit: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`.
