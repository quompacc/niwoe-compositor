# niwoe-compositor

Der eigene Kompositor von NIWOE, in Rust auf [Smithay](https://github.com/Smithay/smithay). Er soll niri ablösen.

**Stand: Probe.** Er läuft in einem Fenster auf einem anderen Desktop, noch nicht als eigene Sitzung.

    ./probieren.sh [Programm …]

Darin läuft eine zweite NIWOE-Leiste mit eigenem Heimverzeichnis (`~/.cache/niwoe-compositor/heim`). Netzwerk,
Bluetooth und Ausschalten sind in der Probe abgeklemmt.

Im Probefenster ist `Alt` die Befehlstaste, weil `Super` dem Desktop außen gehört.

| Mit der Maus | Mit den Tasten | |
|---|---|---|
| Rand oder Ecke ziehen | `+` / `-` | Größe ändern, der angelegte Nachbar gibt nach |
| Griff in der Knopfleiste, oder Befehlstaste und ziehen | Pfeile | verschieben, an Rand oder Ecke anlegen |
| Befehlstaste und rechts ziehen | | Größe ändern, von überall im Fenster |
| Oberkante berühren, dann die Knöpfe | `M`, `F`, `Q` | minimieren, maximieren, schließen |
| Symbol in der Leiste | | Programm starten, nach vorn holen, minimieren |
| | `T` | Fenster nebeneinander anordnen oder frei |
| | `1`–`9`, mit Umschalt | Arbeitsfläche wechseln, Fenster dorthin schicken |
| | `Tab`, `Enter`, Umschalt+`F`, Umschalt+`E` | nächstes Fenster, Terminal, Vollbild, beenden |

Regeln, die immer gelten: Ein Fenster öffnet dort, wo man ist. Kein Fenster wandert wegen eines anderen. Was mit den
Tasten geht, geht auch mit der Maus; noch ohne Maus: Anordnen. Programme mit eigenen Fensterknöpfen (Firefox) bekommen
unsere nicht dazu.

## Aufbau

- `desk/`: wo die Fenster sind. Kennt kein Wayland, alles darin ist ohne Bildschirm getestet.
- `windows.rs`, `handlers.rs`: bringt die Programme dorthin, wo `desk` sie haben will.
- `input.rs`, `hud.rs`, `scene.rs`: Eingabe, Knopfleiste, Bild.
- `look.rs`, `paint.rs`: Farben, Form und Knöpfe aus denselben Quellen wie Leiste und Programme (`niwoe-tokens`,
  `niwoe-ui`, `niwoe-scene`); folgt den Einstellungen sofort.
- `layers.rs`: Leiste, Startmenü, Hintergrundbild und Meldungen der Shell.
- `ipc.rs`: spricht mit der Shell so wie niri; Unbekanntes wird abgelehnt.
- `nested.rs`: im Fenster. `probe.rs`: ohne Bildschirm nach Skript, mit echten Programmen und Bildern.

## Bis er niri ablöst

1. Eigene Sitzung: Bildschirme, Grafikkarte, Maus und Tastatur direkt; mehrere Bildschirme.
2. Was der Shell noch fehlt: Glas (Unschärfe), Sperre, Meldung der Untätigkeit, Bildschirmfoto und -freigabe.
   Minimieren und Maximieren in den Fenstern der NIWOE-Programme.
3. X11-Programme, Eingabemethoden, Spiele (Mauszeiger festhalten).
4. Übersicht, Gesten, Bewegungen, runde Ecken und Schatten.
