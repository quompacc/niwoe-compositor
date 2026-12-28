# niwoe-compositor

Der eigene Kompositor von NIWOE, in Rust auf [Smithay](https://github.com/Smithay/smithay). Er soll niri ablösen.

**Stand: Probe.** Er läuft in einem Fenster auf einem anderen Desktop, noch nicht als eigene Sitzung.

    ./probieren.sh

Im Probefenster ist `Alt` die Befehlstaste, weil `Super` dem Desktop außen gehört.

| Mit der Maus | Mit den Tasten | |
|---|---|---|
| Rand oder Ecke ziehen | `+` / `-` | Größe ändern, der angelegte Nachbar gibt nach |
| Griff in der Knopfleiste, oder Befehlstaste und ziehen | Pfeile | verschieben, an Rand oder Ecke anlegen |
| Befehlstaste und rechts ziehen | | Größe ändern, von überall im Fenster |
| Oberkante berühren, dann die Knöpfe | `M`, `F`, `Q` | minimieren, maximieren, schließen |
| Symbol unten | | minimiertes Fenster zurückholen |
| | `T` | Fenster nebeneinander anordnen oder frei |
| | `1`–`9`, mit Umschalt | Arbeitsfläche wechseln, Fenster dorthin schicken |
| | `Tab`, `Enter`, Umschalt+`F`, Umschalt+`E` | nächstes Fenster, Terminal, Vollbild, beenden |

Regeln, die immer gelten: Ein Fenster öffnet dort, wo man ist. Kein Fenster wandert wegen eines anderen. Was mit den
Tasten geht, geht auch mit der Maus. Noch ohne Maus: Arbeitsflächen und Anordnen, das übernimmt später die Leiste.

## Aufbau

- `desk/`: wo die Fenster sind. Kennt kein Wayland, alles darin ist ohne Bildschirm getestet.
- `windows.rs`, `handlers.rs`: bringt die Programme dorthin, wo `desk` sie haben will.
- `input.rs`, `hud.rs`, `scene.rs`: Eingabe, Knopfleiste, Bild.
- `nested.rs`: im Fenster. `probe.rs`: ohne Bildschirm nach Skript, mit echten Programmen und Bildern.

## Bis er niri ablöst

1. Eigene Sitzung: Bildschirme, Grafikkarte, Maus und Tastatur direkt; mehrere Bildschirme.
2. Was die Shell braucht: `layer-shell`, Sperre, Zwischenablage-Verlauf, Bildschirmfoto und -freigabe, Glas (Unschärfe),
   dazu eine Schnittstelle anstelle der von niri.
3. X11-Programme, Eingabemethoden, Spiele (Mauszeiger festhalten).
4. Übersicht, Gesten, Bewegungen, runde Ecken und Schatten.
