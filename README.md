# niwoe-compositor

Der eigene Kompositor von NIWOE, in Rust auf [Smithay](https://github.com/Smithay/smithay). Er soll niri ablösen.

**Stand: Probe.** Er läuft in einem Fenster auf einem anderen Desktop, noch nicht als eigene Sitzung.

    ./probieren.sh [Programm …]

Darin läuft eine zweite NIWOE-Leiste mit eigenem Heimverzeichnis (`~/.cache/niwoe-compositor/heim`). Netzwerk,
Bluetooth und Ausschalten sind in der Probe abgeklemmt. Was die Programme melden, steht in
`~/.cache/niwoe-compositor/protokoll.log`; Hinweise zu Netzwerk, Bus und PipeWire darin kommen von dieser Trennung.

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
| Schloss im Startmenü | `L` | sperren |
| | `Tab`, `Enter`, Umschalt+`F`, Umschalt+`E` | nächstes Fenster, Terminal, Vollbild, beenden |

Regeln, die immer gelten: Ein Fenster öffnet dort, wo man ist. Kein Fenster wandert wegen eines anderen. Was mit den
Tasten geht, geht auch mit der Maus; noch ohne Maus: Anordnen. Programme mit eigenen Fensterknöpfen (Firefox) bekommen
unsere nicht dazu.

## Aufbau

- `desk/`: wo die Fenster sind. Kennt kein Wayland, alles darin ist ohne Bildschirm getestet.
- `windows.rs`, `handlers.rs`: bringt die Programme dorthin, wo `desk` sie haben will.
- `input.rs`, `hud.rs`, `scene.rs`: Eingabe, Knopfleiste, Bild.
- `look.rs`, `paint.rs`: Farben, Form und Knöpfe aus denselben Quellen wie Leiste und Programme (`niwoe-tokens`,
  `niwoe-ui`, `niwoe-scene`), dazu Tastatur und Mauszeiger; folgt den Einstellungen sofort. Ist die Datei gerade
  kaputt, bleibt alles, wie es war.
- `screen.rs`: Skalierung, Drehung und „aus“. Die Einstellungsseite probiert Änderungen über `ipc.rs`; was man behält,
  steht in der Einstellungsdatei und gilt beim nächsten Start wieder. Aus ist der Bildschirm bis zur nächsten Eingabe,
  Programme zeichnen so lange nicht.
- `glass.rs`, `shaders/`: Glas. Zeigt unscharf, was wirklich dahinter liegt, auch andere Fenster. Welche Fläche Glas
  ist, sagt das Programm (`ext-background-effect-v1`); nur kitty sagt es nicht und steht dort in einer Liste.
- `layers.rs`: Leiste, Startmenü, Hintergrundbild und Meldungen der Shell.
- `lock.rs`: die Sperre. Ab der Anfrage bekommt nur noch der Sperrbildschirm (`niwoe-lock`) Tasten und Klicks. Stürzt er
  ab, bleibt gesperrt, und ein neuer darf übernehmen. In der eigenen Sitzung kommt „gesperrt“ erst, wenn jeder Bildschirm das Bild zeigt.
- `capture/`: Bilder für andere. `mod.rs` macht die Kopie, einmal für beide Protokolle: `wlr.rs` für Bildschirmfoto und
  Aufnahme, `ext.rs` für die Freigabe. Wer zusieht, bekommt ein Bild, sobald sich etwas ändert, sonst nichts.
  Gesperrt zeigt der Bildschirm nur die Sperre, und Fenster werden nicht kopiert.
- `cursor.rs`: der Mauszeiger, wo ihn kein anderer Desktop zeichnet.
- `ipc.rs`: spricht mit der Shell so wie niri; Unbekanntes wird abgelehnt.
- `nested.rs`: im Fenster. `probe.rs`: ohne Bildschirm nach Skript, mit echten Programmen und Bildern.

## Bildschirm freigeben

Ein Programm fragt das Portal, das Portal (`xdg-desktop-portal-wlr`) fragt `niwoe-screenshot --share`, und dort wählt
man Bildschirm oder Fenster. Solange jemand zusieht, steht „Freigegeben“ in der Leiste; ein Klick darauf beendet es.
Ohne diese Wahl sieht kein Programm aus einem Sandkasten (Flatpak) den Bildschirm, die Fensterliste oder den Verlauf
der Zwischenablage. Die Einstellungen dafür liegen in `system/`; die eigene Sitzung muss sie einrichten und dem Bus wie
`system/probe.sh` sagen, welcher Bildschirm gemeint ist.

## Neben niri

Entschieden am 28.12.2026: eine Shell, zwei Sitzungen. „NIWOE“ läuft mit diesem Kompositor und wird gepflegt; „NIWOE mit
niri“ bleibt als Paket für alle, die Kacheln wollen, gekennzeichnet als nicht mehr aktiv weiterentwickelt. Kein eigener
Branch: Die Shell spricht mit beiden dieselbe Sprache. Bis dieser Kompositor als echte Sitzung läuft, bleibt niri Standard.

## Bis er niri ablöst

1. Eigene Sitzung: Bildschirme, Grafikkarte, Maus und Tastatur direkt; mehrere Bildschirme. Erst dort wirken
   Zeigertempo, Touchpad, Auflösung und Anordnung, weil im Fenster der Desktop außen darüber bestimmt.
2. X11-Programme, Eingabemethoden, Spiele (Mauszeiger festhalten).
3. Übersicht, Gesten, Bewegungen, runde Ecken und Schatten.
