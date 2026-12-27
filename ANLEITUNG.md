# WAREMA EWFS mit Home Assistant

[Komplettpaket herunterladen](https://github.com/StefanGussner/ewfs-bridge/releases/latest/download/EWFS.zip) · [Einkaufsliste und Anleitung als PDF](https://github.com/StefanGussner/ewfs-bridge/releases/latest/download/EWFS-Home-Assistant.pdf)

Ein USB-Funkadapter kann bis zu acht Kanäle eines Handsenders steuern. Das Modul funkt wie der Handsender. Du kannst deine Fernbedienung weiter verwenden und musst an den Motoren nichts umbauen.

**Vor dem Bestellen** schau bitte auf die Rückseite deiner Fernbedienung. Getestet ist der WAREMA EWFS Handsender 8K (Art. 2035343, 433,92 MHz). Bei einem anderen Modell bitte zuerst die Kompatibilität klären. Die Anleitung setzt einen bereits eingelernten Handsender voraus. Bewegt ein Kanal mehrere Rollläden, bleiben sie auch in Home Assistant eine Gruppe.

Die Anleitung ist für einen Linux-Rechner mit USB, Python 3.11 oder neuer und Home Assistant im Host-Netzwerk gedacht, z. B. einen Raspberry Pi mit Home Assistant Container. **Bei Home Assistant OS** brauchst du eine andere Einbindung für den Python-Dienst. Klär das vor dem Kauf. Der ESP32 wird per USB gesteuert und versorgt.

## Einkaufsliste

| Anzahl | Teil | Worauf du achten solltest |
|---|---|---|
| 1 | [Hailege YD-ESP32-C3](https://www.amazon.de/dp/B0CJY1ZY38) | 4 MB Flash, zwei USB-C-Buchsen, native Buchse „USB“. Beim damaligen Set lagen die Stiftleisten lose bei. Wenn du nicht löten möchtest, achte auf bereits angelötete Pins. |
| 1 | [Ebyte E07-M1101D-SMA](https://www.amazon.de/dp/B07P8S9M4W) | CC1101, 433 MHz, SPI, 2×4 Pins und SMA-Buchse |
| 1 | [433-MHz-Antenne](https://www.amazon.de/dp/B06ZZ379PK) | Standard-SMA-Stecker mit Mittelstift. RP-SMA passt elektrisch nicht. |
| 7 | [Kurze Jumperkabel](https://www.amazon.de/dp/B01EV70C78) | Buchse auf Buchse (Female–Female), 2,54 mm |
| 1 | USB-C-Datenkabel | Passend zum Rechner. Ein reines Ladekabel funktioniert nicht. |

Die Links stammen aus dem ursprünglichen Warenkorb. Vergleiche die gewählte Variante mit den Angaben oben. Bei losen Stiftleisten brauchst du Lötkolben und Elektroniklot. Ein Kunststoffgehäuse ist optional. Einen Logikanalysator brauchst du zum Nachbauen nicht.

## 1 · Verkabeln

USB abziehen. Falls nötig, Stiftleisten anlöten. Richte dich nach den aufgedruckten Nummern und der [Pinbelegung von Ebyte](https://www.cdebyte.com/products/E07-M1101D-SMA/2). Die Antenne vor dem Einschalten anschrauben.

| Ebyte | YD-ESP32-C3 |
|---|---|
| 1 GND | GND |
| 2 VCC | **3,3 V** (niemals 5 V) |
| 3 GDO0 | **frei lassen** |
| 4 CSN | GPIO10 |
| 5 SCK | GPIO6 |
| 6 MOSI | GPIO7 |
| 7 MISO | GPIO5 |
| 8 GDO2 | GPIO4 |

Datenkabel am ESP32 in die Buchse **USB** stecken. Die Buchse **COM** bleibt frei. Die Platinen für den Dauerbetrieb isoliert befestigen und die Kabel gegen Zug sichern.

## 2 · Firmware aufspielen

Lade das Komplettpaket **EWFS.zip** herunter und entpacke den Ordner EWFS in dein Home-Verzeichnis auf dem Linux-Rechner. Die automatisch erzeugten Quellcode-Archive enthalten keine fertige Firmware. Für die folgenden Schritte brauchst du Lese- und Schreibzugriff auf den seriellen Port. Auf Raspberry Pi OS ist dafür meist die Gruppe `dialout` zuständig.

```sh
cd ~/EWFS
sha256sum -c SHA256SUMS
python3 -m venv .venv
.venv/bin/python -m pip install 'esptool>=5,<6' pyserial
ls -l /dev/serial/by-id/
```

Der Prüfsummentest muss OK melden. Vergleiche die Geräteliste bei abgezogenem und eingestecktem Board. Setze unten den vollständigen Pfad deines ESP32 ein. Der Schreibvorgang ersetzt die bisherige Firmware auf diesem Board. Das fertige Image enthält Bootloader, Partitionstabelle und Anwendung. Rust brauchst du dafür nicht.

```sh
PORT='/dev/serial/by-id/DEIN-ESP32'
.venv/bin/python -m esptool --chip esp32c3 --port "$PORT" --before usb-reset --after watchdog-reset write-flash 0x0 ewfs-c3.bin
```

Bei Verbindungsproblemen BOOT halten, RST kurz drücken, BOOT loslassen und den Port erneut prüfen. Nach erfolgreichem Flashen bei Bedarf RST drücken. [Anleitung von Espressif](https://docs.espressif.com/projects/esptool/en/latest/esp32c3/esptool/basic-commands.html)

## 3 · Eigene Fernbedienung einlesen

Wähle einen bekannten Kanal, während die Rollläden stillstehen. Ersetze die 2 und den Namen im Beispiel. Bleib im selben Terminal, damit PORT gesetzt bleibt.

```sh
umask 077
.venv/bin/python tools/einrichten.py "$PORT" 2 "Wohnzimmer"
```

Das Hilfsprogramm prüft das Funkmodul mit stummgeschalteter Endstufe. Drücke bei jeder der beiden Aufforderungen innerhalb von zwölf Sekunden einmal kurz **STOP** auf deinem Handsender. Warte dazwischen, bis das Programm dich erneut dazu auffordert. Es sendet keine Fahrbefehle und ändert keine Zuordnung im Motor.

Bei zwei übereinstimmenden Signalen entsteht **ewfs.json**. Bewahre die Datei und die daraus erzeugte YAML privat auf. Bei einem Fehler prüfe die Kanalnummer, GDO2 und die Antenne. Versuche es mit der Fernbedienung nahe am Modul erneut. Übernimm nur Kanäle deiner eigenen Anlage.

## 4 · In Home Assistant einbinden

Erzeuge das Paket und starte den Dienst zum Testen im Vordergrund.

```sh
.venv/bin/python tools/home_assistant.py package ewfs.json > ewfs_shutters.yaml
.venv/bin/python tools/home_assistant.py serve ewfs.json
```

Der Dienst lauscht lokal auf 127.0.0.1, Port 8765. Nur ein Programm gleichzeitig darf den USB-Port nutzen. Home Assistant muss denselben lokalen Netzwerkzugang haben, bei Docker also Host-Netzwerk.

1. Kopiere **ewfs_shutters.yaml** in den Ordner **packages** neben der configuration.yaml von Home Assistant. Lege den Ordner bei Bedarf an.
2. Wenn Pakete noch nicht aktiviert sind, ergänze die folgende Einstellung in configuration.yaml. Gibt es schon einen Abschnitt `homeassistant:`, füge nur die eingerückte Zeile dort ein. Bei einer anderen Paketstruktur beachte die [Home-Assistant-Dokumentation](https://www.home-assistant.io/docs/configuration/packages/).

```yaml
homeassistant:
  packages: !include_dir_named packages
```

3. Prüfe die Konfiguration in Home Assistant und starte Home Assistant neu. Suche unter den Entitäten nach dem gewählten Namen. Teste zuerst **Stopp**, dann bei freier Sicht und freiem Fahrweg eine kurze Fahrt und **Stopp**. Halte die Fernbedienung bereit. Ein Funkbefehl dauert etwa eine Sekunde. Die Anzeige ist eine Schätzung, der Motor meldet seine Position nicht zurück.
4. Für weitere bereits belegte Kanäle desselben Handsenders ergänze in ewfs.json den Abschnitt `"covers"`, z. B. `"covers": {"2": "Wohnzimmer", "3": "Küche"}`. Erzeuge die YAML neu, ersetze die bisherige Datei, prüfe die Konfiguration und starte Dienst und Home Assistant neu.

Lass Wetterstationen und Windschutz aktiv. Fährt der Rollladen nur schrittweise herunter, prüfe zuerst die Wetterstation und die Hinweise für deinen Empfänger. Keine automatischen Wiederholungen zum Übergehen einer Schutzfunktion einrichten.

## 5 · Optional beim Hochfahren starten

Unter Linux mit systemd zuerst den Testdienst mit Strg+C beenden. Die mitgelieferte Benutzer-Unit setzt den Ordner ~/EWFS voraus.

```sh
mkdir -p ~/.config/systemd/user
cp ewfs.service ~/.config/systemd/user/
systemctl --user daemon-reload
systemctl --user enable --now ewfs.service
systemctl --user status ewfs.service --no-pager
```

Für den Start ohne Benutzeranmeldung kannst du mit `loginctl enable-linger "$USER"` den Benutzerdienst beim Booten starten lassen. Das gilt für alle aktivierten Dienste dieses Benutzerkontos.

## Optional selbst kompilieren

Im Ordner EWFS mit rustup und espflash 4.7.0 ausführen. Die Toolchain steht in rust-toolchain.toml. Die Datei .cargo/config.toml muss mit entpackt sein.

```sh
cargo build --release --locked
espflash save-image --chip esp32c3 --flash-size 4mb --merge --skip-padding target/riscv32imc-unknown-none-elf/release/ewfs-bridge eigener-build.bin
```
