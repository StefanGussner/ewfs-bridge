//! Published EWFS Handsender 8K pulse format.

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
        let command = groups(&pulses[a + 1..b], COMMAND_BITS);
        let sender_hi = groups(&pulses[b + 1..c], SENDER_GROUP_BITS);
        let sender_lo = groups(&pulses[c + 1..d], SENDER_GROUP_BITS);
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
                            sender: u32::from(high.word) << SENDER_GROUP_BITS | u32::from(low.word),
                        });
                    }
                }
            }
        }
        indices = [b, c, d, syncs.next()?];
    }
}

const COMMAND_BITS: usize = 14;
const SENDER_GROUP_BITS: usize = 9;

// CC1101 packet mode clocks these bits out at about 4,500 symbols/s, MSB first.
// Four symbols give an 889 µs Manchester half-bit and 22 give a 4,889 µs sync.
const HALF_BIT_SYMBOLS: usize = 4;
const SYNC_SYMBOLS: usize = 22;
pub const TX_BYTES: usize =
    (4 * SYNC_SYMBOLS + (COMMAND_BITS + 2 * SENDER_GROUP_BITS) * 2 * HALF_BIT_SYMBOLS).div_ceil(8);

#[derive(Clone, Copy)]
pub enum Movement {
    Up,
    Down,
    Stop,
}

impl HandheldFrame {
    pub fn for_movement(sender: u32, channel: u8, movement: Movement) -> Option<Self> {
        if sender >= 1 << (2 * SENDER_GROUP_BITS) || !(1..=8).contains(&channel) {
            return None;
        }
        let (prefix, operation) = match movement {
            Movement::Up => (0b01110100, 0b111),
            Movement::Down => (0b01110100, 0b110),
            Movement::Stop => (0b00110100, 0b001),
        };
        let command_word = (prefix << 6) | (u16::from(8 - channel) << 3) | operation;
        Some(Self {
            command_word,
            sender,
        })
    }

    pub fn tx_packet(self) -> [u8; TX_BYTES] {
        let mut packet = [0; TX_BYTES];
        let mut offset = 0;
        let mut append = |high: bool, count: usize| {
            if high {
                for bit in offset..offset + count {
                    packet[bit / 8] |= 0x80 >> (bit % 8);
                }
            }
            offset += count;
        };

        for (word, bits) in [
            (u32::from(self.command_word), COMMAND_BITS),
            (self.sender >> SENDER_GROUP_BITS, SENDER_GROUP_BITS),
            (self.sender, SENDER_GROUP_BITS),
        ] {
            append(true, SYNC_SYMBOLS);
            for bit in (0..bits).rev() {
                let one = word & (1 << bit) != 0;
                append(!one, HALF_BIT_SYMBOLS);
                append(one, HALF_BIT_SYMBOLS);
            }
        }
        append(true, SYNC_SYMBOLS);
        packet
    }
}

fn sync_matches(pulse: i16, before: bool, after: bool) -> bool {
    let expected = SYNC_US + HALF_BIT_US * (i32::from(before) + i32::from(after));
    i32::from(pulse).abs_diff(expected) <= SYNC_TOLERANCE_US
}

fn groups(pulses: &[i16], bits: usize) -> [Option<Group>; 2] {
    let mut halves = [false; 2 * COMMAND_BITS];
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

    #[test]
    fn encodes_the_published_control_words() {
        for (channel, movement, word) in [
            (1, Movement::Up, 0b01110100111111),
            (2, Movement::Down, 0b01110100110110),
            (2, Movement::Stop, 0b00110100110001),
            (5, Movement::Up, 0b01110100011111),
            (8, Movement::Stop, 0b00110100000001),
        ] {
            assert_eq!(
                HandheldFrame::for_movement(0x12345, channel, movement)
                    .unwrap()
                    .command_word,
                word
            );
        }
        assert!(HandheldFrame::for_movement(0x40000, 1, Movement::Up).is_none());
        assert!(HandheldFrame::for_movement(0x12345, 0, Movement::Up).is_none());
        assert!(HandheldFrame::for_movement(0x12345, 9, Movement::Up).is_none());
    }

    #[test]
    fn cc1101_symbols_form_the_reference_waveform() {
        let sender = 0b000110101_001010100;
        let frame = HandheldFrame::for_movement(sender, 2, Movement::Stop).unwrap();
        let packet = frame.tx_packet();
        let (reference, len) = waveform(["00110100110001", "000110101", "001010100"]);
        let mut pulses = [0i16; 75];
        let mut count = 0;
        for high in packet
            .into_iter()
            .flat_map(|byte| (0..8).rev().map(move |bit| byte & (1 << bit) != 0))
        {
            let width = if high { 222 } else { -222 };
            if count > 0 && (pulses[count - 1] > 0) == high {
                pulses[count - 1] += width;
            } else {
                pulses[count] = width;
                count += 1;
            }
        }
        assert_eq!(count, len);
        for (&actual, expected) in pulses[..count].iter().zip(reference) {
            assert!(actual.abs_diff(expected) <= 125, "{actual} vs {expected}");
        }
        assert_eq!(decode_handheld(&pulses[..count]), Some(frame));
    }
}
