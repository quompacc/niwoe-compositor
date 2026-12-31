# niwoe-compositor

Der eigene Kompositor von NIWOE, in Rust auf [Smithay](https://github.com/Smithay/smithay). Er soll niri ablösen.

**Stand:** Er läuft als eigene Sitzung, seit dem 29.12.2026 auch auf echter Hardware (NVIDIA, zwei 4K-Bildschirme), und
in einem Fenster auf einem anderen Desktop.

## Als eigene Sitzung

Als Paket `niwoe-compositor` neben niri. Es wird mit den Paketen der Leiste gebaut:

    NIWOE_COMPOSITOR=../niwoe-compositor packaging/arch/build.sh     # in niwoe-shell-leiste

Ist es installiert, startet es als „NIWOE“; unten im Anmeldebildschirm wechselt ein Klick oder `←`/`→` zu „NIWOE mit
niri“. Jeder Benutzer hat seine eigene Wahl. Die ISO aus `niwoe-os` bringt es mit. Beenden mit `Super+Umschalt+E`. Protokoll:
`~/.local/state/niwoe/compositor.log`. Die Befehlstaste ist `Super`.

X11-Programme laufen über `xwayland-satellite`, das erst mit dem ersten solchen Programm startet.

## Bauen

Er nutzt die Bausteine der Leiste aus [niwoe-shell](https://github.com/quompacc/niwoe-shell). Das Repo muss daneben
liegen, im Ordner `niwoe-shell-leiste`:

    git clone https://github.com/quompacc/niwoe-shell niwoe-shell-leiste
    git clone https://github.com/quompacc/niwoe-compositor
    cd niwoe-compositor && cargo build --release

## Im Fenster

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
| Startmenü, Leiste | `Leertaste`, `I`, `S`, `N`, `B`, `E`, Strg+`V` | Startmenü, Einstellungen, Seitenleiste, Meldungen, Browser, Dateien, Zwischenablage |
| | `Tab`, `Enter`, Umschalt+`F`, Umschalt+`E` | nächstes Fenster, Terminal, Vollbild, beenden |

Regeln, die immer gelten: Ein Fenster öffnet dort, wo man ist. Kein Fenster wandert wegen eines anderen. Was mit den
Tasten geht, geht auch mit der Maus (Anordnen: Einstellungen, „Schreibtisch“). Programme mit eigenen Fensterknöpfen (Firefox) bekommen
unsere nicht dazu.

Ohne Befehlstaste: `Druck` für das Bildschirmfoto, `Alt+Leertaste` für die Suche, die Tasten für Ton, Helligkeit und
Musik (auch gesperrt) und `Strg+Alt+F1` bis `F12` für die Konsolen.

## Mehrere Bildschirme

Eine Arbeitsfläche geht über alle Bildschirme und wird gemeinsam gewechselt, wie in KDE; so rechnet auch die Leiste.
Jeder hat seinen eigenen Maßstab. Ein Fenster gehört zu einem Bildschirm und darf auf zweien liegen. Wird seiner
abgesteckt, rückt es ganz sichtbar auf den ersten und kehrt an seinen Platz zurück, sobald der Bildschirm wieder da ist.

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
- `shadow.rs`: der Schatten um ein Fenster, mit den Werten der Shell. Liegt das Fenster in „Kompakt“ neben anderen, hat
  es keinen.
- `awake.rs`: ein Film hält den Bildschirm wach, solange man ihn sieht. `lock.rs`: Sperre; stirbt der Sperrbildschirm,
  bleibt zu und er wird neu gestartet. `programs.rs`: startet Programme.
- `real/`: Bildschirme und Eingabe ohne anderen Desktop. Kommt ein Bild nicht an (Standby, Grafikfehler), wird der
  Bildschirm neu eingerichtet. Geht der Start nicht, endet er mit Code 3, und `niwoe-session` nimmt niri.
- `layers.rs`: Leiste, Startmenü, Hintergrundbild und Meldungen der Shell.
- `lock.rs`: die Sperre. Ab der Anfrage bekommt nur noch der Sperrbildschirm (`niwoe-lock`) Tasten und Klicks. Stürzt er
  ab, bleibt gesperrt, und ein neuer darf übernehmen. „Gesperrt“ kommt erst, wenn jeder Bildschirm die Fenster nicht mehr zeigt.
- `capture/`: Bilder für andere. `mod.rs` macht die Kopie, einmal für beide Protokolle: `wlr.rs` für Bildschirmfoto und
  Aufnahme, `ext.rs` für die Freigabe. Wer zusieht, bekommt ein Bild, sobald sich etwas ändert, sonst nichts.
  Gesperrt zeigt der Bildschirm nur die Sperre, und Fenster werden nicht kopiert.
  `private.rs`: Das Fenster des Passwortmanagers ist in jeder Kopie schwarz, auch sein kleines Bild über der Taskleiste.
- `cursor.rs`: der Mauszeiger, wo ihn kein anderer Desktop zeichnet.
- `ipc.rs`: spricht mit der Shell so wie niri; Unbekanntes wird abgelehnt.
- `monitors.rs`, `desk/screens.rs`: mehrere Bildschirme.
- `real/`: die eigene Sitzung. Grafikkarte, Bildschirme mit ihren Auflösungen, Maus und Tastatur, Wechsel der Konsole.
  Gezeichnet wird im Takt des Bildschirms, und nur bei Änderungen. Es wird eine Grafikkarte benutzt: die, mit der der
  Rechner startet.
- `fences.rs`: übernimmt ein Bild erst, wenn die Grafikkarte damit fertig ist.
- `keys.rs`: welche Taste was tut.
- `nested.rs`: im Fenster. `probe.rs`: ohne Bildschirm nach Skript, mit echten Programmen und Bildern.

## Bildschirm freigeben

Ein Programm fragt das Portal, das Portal (`xdg-desktop-portal-wlr`) fragt `niwoe-screenshot --share`, und dort wählt
man Bildschirm oder Fenster. Solange jemand zusieht, steht „Freigegeben“ in der Leiste; ein Klick darauf beendet es.
Ohne diese Wahl sieht kein Programm aus einem Sandkasten (Flatpak) den Bildschirm, die Fensterliste oder den Verlauf
der Zwischenablage. Die Einstellungen dafür liegen in `system/`; `system/start.sh` und `system/probe.sh` sagen
dem Bus, welcher Bildschirm gemeint ist.

## Neben niri

Entschieden am 28.12.2026: eine Shell, zwei Sitzungen. „NIWOE“ läuft mit diesem Kompositor und wird gepflegt; „NIWOE mit
niri“ bleibt als Paket für alle, die Kacheln wollen, gekennzeichnet als nicht mehr aktiv weiterentwickelt. Kein eigener
Branch: Die Shell spricht mit beiden dieselbe Sprache. Wo dieser Kompositor installiert ist, ist er Standard.

## Bis er niri ablöst

1. Bildschirm spiegeln; mehrere Grafikkarten; variable Bildrate.
2. Eingabemethoden.
3. Übersicht, Gesten, Bewegungen, runde Ecken.
