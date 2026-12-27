# EWFS Bridge for Home Assistant

Control WAREMA EWFS shutters from Home Assistant over USB using an ESP32-C3
and a CC1101 radio. The bridge uses your own paired handheld remote’s sender
ID and supports up to eight channels. A group on the remote remains a group
in Home Assistant.

**[Einkaufsliste und Anleitung (PDF)](https://github.com/StefanGussner/ewfs-bridge/releases/latest/download/EWFS-Home-Assistant.pdf)** · **[Komplettpaket mit Firmware (ZIP)](https://github.com/StefanGussner/ewfs-bridge/releases/latest/download/EWFS.zip)** · [Anleitung auf Deutsch](ANLEITUNG.md)

Download **EWFS.zip** from the [latest release](https://github.com/StefanGussner/ewfs-bridge/releases/latest)
for the ready-to-flash image, setup tools and German installation guide.
The setup assumes a Linux host running the Python bridge alongside Home Assistant
with host networking. Home Assistant OS needs a different way to run the bridge.

Issues and pull requests are welcome. Keep sender IDs, captures, generated
configuration and raw serial logs out of public reports and commits.

## Hardware and development

Rust firmware for the YD-ESP32-C3 and the Ebyte E07-M1101D-SMA (CC1101).
It verifies the SPI wiring and captures EWFS pulses at 433.92 MHz. Reception
was bench-tested with STOP on channels 1 and 2 of a WAREMA Handsender 8K
(article 2035343). The firmware can also encode and transmit handheld
movement commands. UP and STOP were verified over the air on a shutter
individually paired to channel 2.

| ESP32-C3 | CC1101 | Jumper |
| --- | --- | --- |
| GND | 1 GND | Black |
| 3.3V | 2 VCC | Olive |
| GPIO10 | 4 CSN | Red |
| GPIO6 | 5 SCK | Orange |
| GPIO7 | 6 MOSI | Yellow |
| GPIO5 | 7 MISO | Blue |
| GPIO4 | 8 GDO2 | Teal |

Use the board's native `USB` socket for power, flashing and the console.
Leave the purple GDO0 wire disconnected. Transmission uses the CC1101's
SPI FIFO. Attach the 433 MHz antenna before any RF test.

```sh
export PATH="$HOME/.cargo/bin:$PATH"
cargo build --release
espflash flash --chip esp32c3 --port /dev/cu.usbmodemXXXX --before usb-reset --after watchdog-reset target/riscv32imc-unknown-none-elf/release/ewfs-bridge
```

Replace the sample port with your board’s native USB device path. The flash command writes the bootloader,
partition table and application.

Open the native serial port at 115200 and send each command with a newline.

- `info` resets the radio and reads PARTNUM and VERSION.
- `capture` verifies the OOK configuration, enters receive mode for up to
  12 seconds and returns the first burst the EWFS decoder can parse.
  Press a button on the original remote after the console prints READY.
- `raw` prints timestamped bursts at 433.92 MHz without requiring the
  handheld's sync pattern. Run it near each weather station to look for
  station traffic. It stops after 10 minutes or Ctrl-C.
- `tx-check` runs the transmit sequence with both RF power settings muted.
  It checks that the CC1101 loads and drains the FIFO and returns to idle.
- `send <sender-hex> <channel> <up|down|stop>` transmits on the air. Use the
  sender ID and channel learned by the shutter you intend to move. Channels
  are numbered 1–8. The result reports completion at the radio. EWFS
  handheld commands have no acknowledgment from the shutter.
- `help` lists the commands.

The capture line starts with `PULSES_US` and time since the capture began.
Positive durations represent
carrier on and negative durations carrier off. Save separate captures of
Up, Down and Stop to verify a new handheld model.
The timing filter uses the long sync pulses and Manchester pulse widths in
the [published handheld captures](https://github.com/karloscampus/EWFS_codes).
Compare unknown variants directly at GDO2 with a logic analyzer.

To save the timings with host timestamps, install `pyserial` and run:

```sh
mkdir -p captures
python3 tools/capture.py /dev/cu.usbmodemXXXX captures/south.txt --seconds 600
```

The capture tool uses the serial connection exclusively. Close any serial
monitor first. Raw output includes unrelated signals in the 433 MHz band.

The firmware prints `EWFS_CANDIDATE` after each burst it can decode. To
decode a saved log on a computer, including logs recorded before the decoder
was flashed, use the same decoder on the host:

```sh
rustc --edition=2024 tools/decode.rs -o target/ewfs-decode
target/ewfs-decode captures/*.txt
```

Repeated lines can be copies of the same transmission. Channel and command
labels apply to the published handheld control word. Other decodable frames
show the sender bits and raw word for comparison with labelled captures.

### Shutter and station setup

To control a shutter individually, its EWFS receiver needs an address or channel that
the other receivers haven't learned. Check the receiver model and its
pairing instructions before putting any receiver into learn mode. Leave
the south and west stations paired to their respective groups so wind
protection stays local to the original equipment.

Start with one individual shutter channel. A sender can address up to eight
shutters individually when all eight channels are available. WAREMA documents individual
and group pairing, including *Patentlernen* for compatible receivers that
share a supply, in sections 4.5 and 4.6 of its
[EWFS application guide](https://media.warema.com/dokumente/511633/816682_k.pdf).
Identify the shared feeder and check the motor's upper and lower limits
before using that procedure. The guide describes replacing a main channel
while retaining the secondary channels. Confirm the individual channel
and the existing weather-station response on the first shutter before
changing the others.

For stations, save separate captures of known south and west events before
mapping sender identities.
WAREMA documents weather-triggered movements and periodic heartbeats for
the eco. Captures are needed to determine which fields the stations send.
[WAREMA eco manual](https://media.warema.com/dokumente/516285/warema_2032994_alhb_de_v2.pdf)

## Home Assistant over USB

Plug the ESP32 into the host that runs Home Assistant. On Linux, use its
stable path under `/dev/serial/by-id/`. The bridge listens only on IPv4
loopback. A containerized Home Assistant can use that endpoint with host
networking.

Install `pyserial` for the Python interpreter running the bridge. Create
a local JSON configuration with the actual sender from your captures and
only the channels you have verified individually. The following values
are examples:

```json
{
  "serial_port": "/dev/serial/by-id/usb-Espressif_USB_JTAG_serial_debug_unit_1234-if00",
  "sender": "01234",
  "covers": {
    "2": "South Shutter East",
    "3": "South Shutter 2"
  }
}
```

Start the bridge in a service under an account with access to the serial
device. Run the package generator with the same configuration and HTTP
port. Use the resulting YAML as a Home Assistant package and check the
configuration before loading it.

```sh
python3 tools/home_assistant.py serve /path/to/ewfs.json
python3 tools/home_assistant.py package /path/to/ewfs.json > ewfs_shutters.yaml
```

The package creates one cover per paired channel with Open, Close, and
Stop controls. The radio confirms transmission. Home Assistant estimates
cover state from the commands it sends because the shutters provide no
position feedback over this connection.
