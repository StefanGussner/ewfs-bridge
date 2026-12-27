#!/usr/bin/env python3
"""Serve paired EWFS shutters over local HTTP or generate a Home Assistant package."""

import argparse
from http import HTTPStatus
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import re
from threading import Lock


def read_config(path):
    config = json.loads(path.read_text())
    if not isinstance(config, dict):
        raise ValueError("expected a configuration object")
    port = config.get("serial_port")
    sender = config.get("sender")
    covers = config.get("covers")
    if not isinstance(port, str) or not Path(port).is_absolute():
        raise ValueError("serial_port must be an absolute device path")
    if not isinstance(sender, str) or not re.fullmatch(r"[0-9a-fA-F]{1,5}", sender):
        raise ValueError("sender must be an 18-bit hexadecimal ID without a prefix")
    if int(sender, 16) > 0x3FFFF:
        raise ValueError("sender must fit in 18 bits")
    if not isinstance(covers, dict) or not covers:
        raise ValueError("covers must map each paired channel to its name")
    for channel, name in covers.items():
        if not re.fullmatch(r"[1-8]", channel) or not isinstance(name, str) or not name.strip():
            raise ValueError("covers must map channels 1–8 to nonblank names")
    return port, f"{int(sender, 16):05x}", covers


def serve(port, sender, covers, http_port):
    import serial

    serial_lock = Lock()

    class Handler(BaseHTTPRequestHandler):
        def do_POST(self):
            route = re.fullmatch(r"/cover/([1-8])/(up|down|stop)", self.path)
            if not route or route[1] not in covers:
                self.send_error(HTTPStatus.NOT_FOUND, "Unknown shutter or movement")
                return

            channel, move = route.groups()
            if not serial_lock.acquire(timeout=10):
                self.send_error(HTTPStatus.SERVICE_UNAVAILABLE, "EWFS bridge is busy")
                return
            try:
                with serial.Serial(port, 115200, timeout=3, write_timeout=1, exclusive=True) as usb:
                    usb.reset_input_buffer()
                    usb.write(f"send {sender} {channel} {move}\n".encode("ascii"))
                    reply = usb.readline().decode("ascii", errors="replace").strip()
            except OSError as error:
                self.log_error("Serial connection failed: %s", error)
                self.send_error(HTTPStatus.SERVICE_UNAVAILABLE, "EWFS USB connection unavailable")
                return
            finally:
                serial_lock.release()

            expected = f"OK transmitted sender=0x{sender} channel={channel} command={move} word="
            if not reply.startswith(expected):
                self.log_error("Radio refused command: %s", reply or "no response")
                self.send_error(HTTPStatus.BAD_GATEWAY, "EWFS radio did not confirm transmission")
                return
            self.send_response(HTTPStatus.NO_CONTENT)
            self.end_headers()

    with ThreadingHTTPServer(("127.0.0.1", http_port), Handler) as server:
        server.serve_forever()


def package(sender, covers, http_port, supervised_close=False):
    lines = [
        "rest_command:",
        "  ewfs_transmit:",
        f'    url: "http://127.0.0.1:{http_port}/cover/{{{{ channel }}}}/{{{{ movement }}}}"',
        "    method: POST",
        "    timeout: 15",
        "script:",
        "  ewfs_move:",
        "    alias: EWFS move shutter",
        "    mode: parallel",
        "    max: 12",
        "    sequence:",
    ]
    if supervised_close:
        lines.extend([
            '      - if: "{{ movement in [\'up\', \'stop\'] }}"',
            "        then:",
            "          - action: script.turn_off",
            "            target:",
            '              entity_id: "script.ewfs_supervised_close_{{ channel }}"',
        ])
    transmit_actions = [
        "      - action: rest_command.ewfs_transmit",
        "        data:",
        '          channel: "{{ channel }}"',
        '          movement: "{{ movement }}"',
        "        response_variable: result",
        '      - if: "{{ result.status != 204 }}"',
        "        then:",
        "          - stop: EWFS bridge did not confirm transmission",
        "            error: true",
    ]
    lines.extend(transmit_actions)
    if supervised_close:
        for channel, name in sorted(covers.items()):
            lines.extend([
                f"  ewfs_supervised_close_{channel}:",
                f"    alias: {json.dumps(f'{name} supervised close')}",
                "    icon: mdi:window-shutter",
                "    mode: single",
                "    variables:",
                f"      channel: {channel}",
                "      movement: down",
                "    sequence:",
                "      - repeat:",
                "          count: 5",
                "          sequence:",
            ])
            lines.extend(f"      {line}" for line in transmit_actions)
            lines.extend([
                '            - if: "{{ not repeat.last }}"',
                "              then:",
                "                - delay:",
                "                    seconds: 6",
            ])
    lines.extend([
        "template:",
        "  - cover:",
    ])
    for channel, name in sorted(covers.items()):
        lines.extend([
            f"      - name: {json.dumps(name)}",
            f"        unique_id: ewfs_{sender}_{channel}",
            "        device_class: shutter",
        ])
        for action, movement in (("open", "up"), ("close", "down"), ("stop", "stop")):
            lines.extend([
                f"        {action}_cover:",
                "          action: script.ewfs_move",
                "          data:",
                f"            channel: {channel}",
                f"            movement: {movement}",
            ])
    return "\n".join(lines)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=("serve", "package"))
    parser.add_argument("config", type=Path)
    parser.add_argument("--http-port", type=int, default=8765)
    parser.add_argument(
        "--supervised-close",
        action="store_true",
        help="include per-shutter scripts for five attended DOWN commands",
    )
    args = parser.parse_args()
    if not 1 <= args.http_port <= 65535:
        parser.error("HTTP port must be between 1 and 65535")

    try:
        port, sender, covers = read_config(args.config)
    except (OSError, ValueError) as error:
        parser.error(str(error))

    if args.mode == "package":
        print(package(sender, covers, args.http_port, args.supervised_close))
    else:
        serve(port, sender, covers, args.http_port)


if __name__ == "__main__":
    main()
