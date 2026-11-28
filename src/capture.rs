use esp_hal::{gpio::Input, time::Instant};

const GLITCH_US: u64 = 130;
const FRAME_GAP_US: u64 = 7_600;
const MAX_PULSES: usize = 100;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    Handheld,
    Raw,
}

pub struct Frame {
    // Positive is carrier on, negative is carrier off, both in microseconds.
    data: [i16; MAX_PULSES],
    len: usize,
}

impl Frame {
    fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn pulses(&self) -> &[i16] {
        &self.data[..self.len]
    }

    fn clear(&mut self) {
        self.len = 0;
    }

    fn push(&mut self, high: bool, width: u64) {
        let pulse = width as i16;
        self.data[self.len] = if high { pulse } else { -pulse };
        self.len += 1;
    }

    fn matches(&self, filter: Filter) -> bool {
        if filter == Filter::Raw {
            return self.len >= 8;
        }

        // The published handheld captures contain long sync highs and
        // Manchester-sized pulses.
        let syncs = self.pulses().iter().filter(|&&pulse| pulse >= 3500).count();
        let data = self
            .pulses()
            .iter()
            .filter(|pulse| (450..=2700).contains(&pulse.unsigned_abs()))
            .count();
        syncs >= 3 && data >= 24
    }
}

pub fn listen(
    pin: &Input<'_>,
    start: Instant,
    window_us: u64,
    filter: Filter,
    mut cancelled: impl FnMut() -> bool,
) -> Option<Frame> {
    let mut frame = Frame {
        data: [0; MAX_PULSES],
        len: 0,
    };
    let mut high = pin.is_high();
    let mut edge_at = start.elapsed().as_micros();
    let mut poll_at = edge_at;
    let mut candidate_at = None;
    let mut overflow = false;
    loop {
        let now = start.elapsed().as_micros();
        if now >= window_us {
            return None;
        }
        if now >= poll_at {
            poll_at = now + 2_000;
            if cancelled() {
                return None;
            }
        }

        let observed = pin.is_high();
        if observed == high {
            candidate_at = None;
            if !high && now - edge_at >= FRAME_GAP_US {
                if frame.matches(filter) && !overflow {
                    return Some(frame);
                }
                frame.clear();
                overflow = false;
            }
            continue;
        }

        let edge = *candidate_at.get_or_insert(now);
        if now - edge < GLITCH_US {
            continue;
        }
        let width = edge - edge_at;
        if !high && width >= FRAME_GAP_US {
            if frame.matches(filter) && !overflow {
                return Some(frame);
            }
            frame.clear();
            overflow = false;
        } else if !frame.is_empty() || (high && (filter == Filter::Raw || width >= 3500)) {
            if frame.len == MAX_PULSES || width > i16::MAX as u64 {
                overflow = true;
            } else if !overflow {
                frame.push(high, width);
            }
        }
        high = observed;
        edge_at = edge;
        candidate_at = None;
    }
}
