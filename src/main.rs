#![no_std]
#![no_main]

mod capture;
mod ewfs;
mod radio;

use capture::Filter;
use core::fmt::Write;
use core::panic::PanicInfo;
use esp_hal::{
    Blocking,
    delay::Delay,
    gpio::{DriveStrength, Input, InputConfig, Level, Output, OutputConfig},
    time::Instant,
    usb_serial_jtag::UsbSerialJtag,
};
use ewfs::{HandheldFrame, Movement};
use radio::Radio;

esp_bootloader_esp_idf::esp_app_desc!();

type Console = UsbSerialJtag<'static, Blocking>;

#[esp_hal::main]
fn main() -> ! {
    let pins = esp_hal::init(esp_hal::Config::default());
    let recv = Input::new(pins.GPIO4, InputConfig::default());
    let mut usb = UsbSerialJtag::new(pins.USB_DEVICE);
    let spi_output = OutputConfig::default().with_drive_strength(DriveStrength::_40mA);
    let mut radio = Radio::new(
        pins.SPI2,
        Output::new(pins.GPIO10, Level::High, spi_output),
        Output::new(pins.GPIO6, Level::High, spi_output),
        Output::new(pins.GPIO7, Level::Low, spi_output),
        Input::new(pins.GPIO5, InputConfig::default()),
    );

    let mut line = [0; 32];
    let mut length = 0;
    let mut overflow = false;
    loop {
        match usb.read_byte() {
            Ok(b'\r' | b'\n') => {
                if overflow {
                    let _ = writeln!(usb, "ERR command too long\r");
                } else if length > 0 {
                    handle_command(&line[..length], &mut usb, &mut radio, &recv);
                }
                length = 0;
                overflow = false;
            }
            Ok(3) => {
                length = 0;
                overflow = false;
            }
            Ok(8 | 127) if !overflow => length = length.saturating_sub(1),
            Ok(byte) if !overflow && length < line.len() => {
                line[length] = byte;
                length += 1;
            }
            Ok(_) => overflow = true,
            Err(_) => Delay::new().delay_millis(1),
        }
    }
}

fn handle_command(line: &[u8], usb: &mut Console, radio: &mut Radio, recv: &Input<'_>) {
    match line {
        b"help" => {
            let _ = writeln!(
                usb,
                "Commands: info, capture, raw, tx-check, send <sender-hex> <channel> <up|down|stop>\r"
            );
        }
        b"info" => match radio.identify() {
            Ok(id) => {
                let _ = writeln!(
                    usb,
                    "OK CC1101 PARTNUM=0x{:02x} VERSION=0x{:02x}\r",
                    id.part, id.version
                );
            }
            Err(error) => {
                let _ = writeln!(usb, "ERR {error}\r");
            }
        },
        b"capture" => receive(usb, radio, recv, Filter::Handheld),
        b"raw" => receive(usb, radio, recv, Filter::Raw),
        b"tx-check" => {
            let frame = HandheldFrame::for_movement(0x12345, 2, Movement::Stop).unwrap();
            transmit(usb, radio, frame, true);
        }
        [b's', b'e', b'n', b'd', b' ', args @ ..] => match parse_movement(args) {
            Some(frame) => transmit(usb, radio, frame, false),
            None => {
                let _ = writeln!(
                    usb,
                    "ERR use send <18-bit hex sender> <channel 1-8> <up|down|stop>\r"
                );
            }
        },
        _ => {
            let _ = writeln!(usb, "ERR unknown command. Try help\r");
        }
    }
}

fn parse_movement(args: &[u8]) -> Option<HandheldFrame> {
    let mut args = core::str::from_utf8(args).ok()?.split_ascii_whitespace();
    let sender = args.next()?;
    let sender = u32::from_str_radix(sender.strip_prefix("0x").unwrap_or(sender), 16).ok()?;
    let channel = args.next()?.parse().ok()?;
    let movement = match args.next()? {
        "up" => Movement::Up,
        "down" => Movement::Down,
        "stop" => Movement::Stop,
        _ => return None,
    };
    if args.next().is_some() {
        return None;
    }
    HandheldFrame::for_movement(sender, channel, movement)
}

fn transmit(usb: &mut Console, radio: &mut Radio, frame: HandheldFrame, muted: bool) {
    match radio.transmit(&frame.tx_packet(), muted) {
        Ok(()) if muted => {
            let _ = writeln!(usb, "OK transmit check completed with PA muted\r");
        }
        Ok(()) => {
            let _ = writeln!(usb, "OK transmitted {frame}\r");
        }
        Err(error) => {
            let _ = writeln!(usb, "ERR {error}\r");
        }
    }
}

fn receive(usb: &mut Console, radio: &mut Radio, recv: &Input<'_>, filter: Filter) {
    if let Err(error) = radio.start_rx() {
        let _ = writeln!(usb, "ERR {error}\r");
        return;
    }
    let window_us = match filter {
        Filter::Handheld => {
            let _ = writeln!(
                usb,
                "READY press the remote within 12 seconds (Ctrl-C to stop)\r"
            );
            12_000_000
        }
        Filter::Raw => {
            let _ = writeln!(
                usb,
                "READY raw capture at 433.92 MHz for up to 10 minutes (Ctrl-C to stop)\r"
            );
            600_000_000
        }
    };

    let start = Instant::now();
    let mut count = 0;
    let mut cancelled = false;
    while let Some(frame) = capture::listen(recv, start, window_us, filter, || {
        cancelled = matches!(usb.read_byte(), Ok(3));
        cancelled
    }) {
        let decoded = ewfs::decode_handheld(frame.pulses());
        if filter == Filter::Handheld && decoded.is_none() {
            continue;
        }
        let elapsed_ms = start.elapsed().as_millis();
        let mut line = PulseLine::new();
        let _ = write!(line, "PULSES_US {elapsed_ms}ms");
        for pulse in frame.pulses() {
            let _ = write!(line, " {pulse}");
        }
        let _ = writeln!(line, "\r");
        let _ = usb.write(&line.buffer[..line.len]);
        if let Some(frame) = decoded {
            let _ = writeln!(usb, "EWFS_CANDIDATE {elapsed_ms}ms {frame}\r");
        }
        count += 1;
        if filter == Filter::Handheld {
            break;
        }
    }

    if let Err(error) = radio.idle() {
        let _ = writeln!(usb, "ERR {error}\r");
    } else if count == 0 && filter == Filter::Handheld && !cancelled {
        let _ = writeln!(usb, "ERR no decodable EWFS frame found in 12 seconds\r");
    } else {
        let _ = writeln!(usb, "OK capture ended with {count} bursts\r");
    }
}

struct PulseLine {
    // 100 signed i16 durations (at most 7 bytes each including the space),
    // plus the timestamp, label and line ending.
    buffer: [u8; 768],
    len: usize,
}

impl PulseLine {
    fn new() -> Self {
        Self {
            buffer: [0; 768],
            len: 0,
        }
    }
}

impl Write for PulseLine {
    fn write_str(&mut self, text: &str) -> core::fmt::Result {
        let end = self.len + text.len();
        self.buffer
            .get_mut(self.len..end)
            .ok_or(core::fmt::Error)?
            .copy_from_slice(text.as_bytes());
        self.len = end;
        Ok(())
    }
}

#[panic_handler]
fn panic(_info: &PanicInfo<'_>) -> ! {
    loop {
        core::hint::spin_loop();
    }
}
