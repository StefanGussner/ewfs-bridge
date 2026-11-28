#!/usr/bin/env python3
"""Save timestamped output from the EWFS receiver's USB console."""

import argparse
from datetime import datetime, timezone
from pathlib import Path
import time

import serial


def record(port, log, mode, seconds):
    def save(data):
        line = data.decode("ascii", errors="replace").strip()
        if line:
            timestamp = datetime.now(timezone.utc).isoformat(timespec="milliseconds")
            print(f"{timestamp} {line}", file=log, flush=True)
        if line.startswith("ERR "):
            raise SystemExit(line)
        return line

    port.write(f"{mode}\n".encode("ascii"))
    status = save(port.readline())
    if not status.startswith("READY "):
        raise SystemExit(status or "No reply from the EWFS firmware.")
    print(status, flush=True)

    until = time.monotonic() + seconds
    bursts = 0
    try:
        while time.monotonic() < until:
            line = save(port.readline())
            if line.startswith("PULSES_US "):
                bursts += 1
            elif line.startswith("OK "):
                print(line)
                return bursts
    except KeyboardInterrupt:
        pass

    port.write(b"\x03")
    until = time.monotonic() + 2
    while time.monotonic() < until:
        line = save(port.readline())
        if line.startswith("PULSES_US "):
            bursts += 1
        elif line.startswith("OK "):
            print(line)
            return bursts
    raise SystemExit("Timed out waiting for the board to acknowledge the stop command.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("port", help="ESP32 native USB serial port")
    parser.add_argument("output", type=Path, help="New file to save the capture in")
    parser.add_argument("--mode", choices=("raw", "capture"), default="raw")
    parser.add_argument("--seconds", type=int, default=60)
    args = parser.parse_args()
    if not 1 <= args.seconds <= 600:
        parser.error("--seconds must be between 1 and 600")

    with serial.Serial(args.port, 115200, timeout=0.5, exclusive=True) as port:
        with args.output.open("x", encoding="utf-8") as log:
            port.reset_input_buffer()
            bursts = record(port, log, args.mode, args.seconds)
    print(f"Saved {bursts} bursts to {args.output}")


if __name__ == "__main__":
    main()
