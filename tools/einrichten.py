"""Liest zwei STOP-Signale der eigenen Fernbedienung. Sendet keine Fahrbefehle."""
import argparse
import json
from pathlib import Path
import re
import sys
import time

import serial


def antwort(usb):
    zeile = usb.readline().decode("ascii", "replace").strip()
    if not zeile:
        raise ValueError("Keine Antwort. USB-Buchse, Datenkabel und Port prüfen.")
    if zeile.startswith("ERR"):
        raise ValueError(zeile)
    return zeile


def empfangen(usb, kanal):
    usb.write(b"capture\n")
    if not antwort(usb).startswith("READY "):
        raise ValueError("Empfänger nicht bereit.")
    print(f"Jetzt auf Kanal {kanal} einmal kurz STOP drücken.", flush=True)
    sender = None
    while True:
        zeile = antwort(usb)
        if zeile.startswith("OK capture ended"):
            if sender is None:
                raise ValueError("Kein passendes STOP-Signal. Kanal prüfen und erneut starten.")
            return sender
        treffer = re.fullmatch(
            rf"EWFS_CANDIDATE \d+ms sender=0x([0-3][0-9a-f]{{4}}) channel={kanal} command=stop word=0x[0-9a-f]{{4}}",
            zeile,
        )
        if treffer:
            sender = treffer[1]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("port", type=Path)
    parser.add_argument("kanal", type=int, choices=range(1, 9))
    parser.add_argument("name")
    args = parser.parse_args()
    ziel = Path("ewfs.json")
    if ziel.exists():
        parser.error("ewfs.json existiert bereits. Bitte zuerst umbenennen oder bearbeiten.")
    if not args.port.is_absolute() or not args.name.strip():
        parser.error("Absoluten Gerätepfad und einen Namen angeben.")
    with serial.Serial(str(args.port), 115200, timeout=15, write_timeout=2, exclusive=True) as usb:
        usb.reset_input_buffer()
        for befehl, erwartet in [(b"info\n", "OK CC1101 PARTNUM=0x00 "),
                                 (b"tx-check\n", "OK transmit check completed with PA muted")]:
            usb.write(befehl)
            info = antwort(usb)
            print(info, flush=True)
            if not info.startswith(erwartet):
                raise ValueError("Funkmodul und Verkabelung prüfen.")
        sender = empfangen(usb, args.kanal)
        print("Taste loslassen und auf die zweite Aufforderung warten.", flush=True)
        time.sleep(2)
        if empfangen(usb, args.kanal) != sender:
            raise ValueError("Unterschiedliche Sender erkannt. Bitte erneut versuchen.")
    daten = {"serial_port": str(args.port), "sender": sender,
             "covers": {str(args.kanal): args.name.strip()}}
    with ziel.open("x", encoding="utf-8") as datei:
        json.dump(daten, datei, ensure_ascii=False, indent=2)
        datei.write("\n")
    print("ewfs.json gespeichert. Die Datei enthält deine Senderkennung. Bitte privat halten.")


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, serial.SerialException) as fehler:
        sys.exit(str(fehler))
