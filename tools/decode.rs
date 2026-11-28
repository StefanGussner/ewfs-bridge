//! Apply the firmware's EWFS decoder to saved serial captures on the host.

#[path = "../src/ewfs.rs"]
pub mod ewfs;

use std::{env, fs, io, path::Path, process::ExitCode};

fn main() -> ExitCode {
    let mut paths = env::args_os().skip(1).peekable();
    if paths.peek().is_none() {
        eprintln!("Usage: ewfs-decode CAPTURE [CAPTURE ...]");
        return ExitCode::FAILURE;
    }

    let mut result = ExitCode::SUCCESS;
    for path in paths {
        let path = Path::new(&path);
        if let Err(error) = decode_file(path) {
            eprintln!("{}: {error}", path.display());
            result = ExitCode::FAILURE;
        }
    }
    result
}

fn decode_file(path: &Path) -> io::Result<()> {
    for line in fs::read_to_string(path)?.lines() {
        let Some((timestamp, payload)) = line.split_once("PULSES_US ") else {
            continue;
        };
        let mut fields = payload.split_whitespace();
        let Some(elapsed) = fields.next() else {
            continue;
        };
        let Ok(pulses) = fields.map(str::parse).collect::<Result<Vec<i16>, _>>() else {
            continue;
        };
        if let Some(frame) = ewfs::decode_handheld(&pulses) {
            println!("{}: {timestamp}{elapsed} {frame}", path.display());
        }
    }
    Ok(())
}
