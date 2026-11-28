//! Decoder for the published EWFS Handsender 8K pulse format.

use core::fmt;

const HALF_BIT_US: i32 = 890;
const SYNC_US: i32 = 5_000;
const DATA_TOLERANCE_US: u32 = 225;
const SYNC_TOLERANCE_US: u32 = 430;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HandheldFrame {
    pub command_word: u16,
    pub sender: u32,
}

impl HandheldFrame {
    fn channel(self) -> Option<u16> {
        // The channel bits have been verified for the handheld control word.
        let handheld = (self.command_word >> 6) & 0b111111 == 0b110100;
        handheld.then_some(8 - ((self.command_word >> 3) & 7))
    }

    fn command(self) -> &'static str {
        match self.command_word & 7 {
            0b111 => "up",
            0b110 => "down",
            0b001 => "stop",
            0b101 => "comfort",
            _ => "unknown",
        }
    }
}

impl fmt::Display for HandheldFrame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "sender=0x{:05x}", self.sender)?;
        if let Some(channel) = self.channel() {
            write!(f, " channel={channel} command={}", self.command())?;
        }
        write!(f, " word=0x{:04x}", self.command_word)
    }
}

#[derive(Clone, Copy)]
struct Group {
    word: u16,
    leading_high: bool,
    trailing_high: bool,
}

pub fn decode_handheld(pulses: &[i16]) -> Option<HandheldFrame> {
    // The waveform contains four long highs. A high Manchester half-bit
    // immediately before or after a sync is part of that same pulse.
    let mut syncs = pulses
        .iter()
        .enumerate()
        .filter_map(|(index, &pulse)| (4_500..=7_350).contains(&pulse).then_some(index));
    let mut indices = [syncs.next()?, syncs.next()?, syncs.next()?, syncs.next()?];

    loop {
        let [a, b, c, d] = indices;
        let command = groups(&pulses[a + 1..b], 14);
        let sender_hi = groups(&pulses[b + 1..c], 9);
        let sender_lo = groups(&pulses[c + 1..d], 9);
        for command in command.into_iter().flatten() {
            if !sync_matches(pulses[a], false, command.leading_high) {
                continue;
            }
            for high in sender_hi.into_iter().flatten() {
                if !sync_matches(pulses[b], command.trailing_high, high.leading_high) {
                    continue;
                }
                for low in sender_lo.into_iter().flatten() {
                    if sync_matches(pulses[c], high.trailing_high, low.leading_high)
                        && sync_matches(pulses[d], low.trailing_high, false)
                    {
                        return Some(HandheldFrame {
                            command_word: command.word,
                            sender: u32::from(high.word) << 9 | u32::from(low.word),
                        });
                    }
                }
            }
        }
        indices = [b, c, d, syncs.next()?];
    }
}

fn sync_matches(pulse: i16, before: bool, after: bool) -> bool {
    let expected = SYNC_US + HALF_BIT_US * (i32::from(before) + i32::from(after));
    i32::from(pulse).abs_diff(expected) <= SYNC_TOLERANCE_US
}

fn groups(pulses: &[i16], bits: usize) -> [Option<Group>; 2] {
    let mut halves = [false; 28];
    let mut used = 0;
    for (index, &pulse) in pulses.iter().enumerate() {
        if index > 0 && (pulse > 0) == (pulses[index - 1] > 0) {
            return [None; 2];
        }
        let width = i32::from(pulse).abs();
        let count = if width.abs_diff(HALF_BIT_US) <= DATA_TOLERANCE_US {
            1
        } else if width.abs_diff(2 * HALF_BIT_US) <= DATA_TOLERANCE_US {
            2
        } else {
            return [None; 2];
        };
        let end = used + count;
        if end > bits * 2 {
            return [None; 2];
        }
        halves[used..end].fill(pulse > 0);
        used = end;
    }

    let missing = bits * 2 - used;
    [false, true].map(|leading_high| {
        let trailing = missing.checked_sub(usize::from(leading_high))?;
        if trailing > 1 {
            return None;
        }
        let trailing_high = trailing != 0;
        let mut cells = leading_high
            .then_some(true)
            .into_iter()
            .chain(halves[..used].iter().copied())
            .chain(trailing_high.then_some(true));
        let mut word = 0;
        for _ in 0..bits {
            let left = cells.next()?;
            let right = cells.next()?;
            if left == right {
                return None;
            }
            word = (word << 1) | u16::from(right);
        }
        Some(Group {
            word,
            leading_high,
            trailing_high,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn waveform(words: [&str; 3]) -> ([i16; 75], usize) {
        let mut pulses = [0i16; 75];
        let mut len = 0;
        let mut add = |positive: bool, width: i16| {
            let pulse = if positive { width } else { -width };
            if len > 0 && (pulses[len - 1] > 0) == positive {
                pulses[len - 1] += pulse;
            } else {
                pulses[len] = pulse;
                len += 1;
            }
        };
        // Published aircontrol encoding, independently expanded into RF levels.
        for word in words {
            add(true, 5_000);
            for bit in word.bytes() {
                add(bit == b'0', 890);
                add(bit == b'1', 890);
            }
        }
        add(true, 5_000);
        (pulses, len)
    }

    #[test]
    fn decodes_reference_stop_with_sync_merges_and_timing_error() {
        let (mut pulses, len) = waveform(["00110100111001", "000110101", "001010100"]);
        for (index, pulse) in pulses[..len].iter_mut().enumerate() {
            *pulse += if index % 2 == 0 { 52 } else { -96 };
        }
        let frame = decode_handheld(&pulses[..len]).unwrap();
        assert_eq!(frame.command_word, 0b00110100111001);
        assert_eq!(frame.sender, 0b000110101_001010100);
        assert_eq!(frame.channel(), Some(1));
        assert_eq!(frame.command(), "stop");
    }

    #[test]
    fn rejects_a_corrupted_middle_sync() {
        let (mut pulses, len) = waveform(["01110100110110", "000110101", "001010100"]);
        let middle = pulses[..len]
            .iter_mut()
            .filter(|pulse| **pulse > 4500)
            .nth(1)
            .unwrap();
        *middle = 4_600;
        assert!(decode_handheld(&pulses[..len]).is_none());
    }

    #[test]
    fn omits_handheld_fields_for_an_unknown_control_word() {
        let (pulses, len) = waveform(["00100100111001", "000110101", "001010100"]);
        let frame = decode_handheld(&pulses[..len]).unwrap();
        assert_eq!(frame.channel(), None);
    }
}
