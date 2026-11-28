use core::fmt;
use esp_hal::{
    delay::Delay,
    gpio::{Input, Level, Output},
};

const SRES: u8 = 0x30;
const SRX: u8 = 0x34;
const SIDLE: u8 = 0x36;
const PARTNUM: u8 = 0x30;
const VERSION: u8 = 0x31;
const MARCSTATE: u8 = 0x35;

// CC1101 asynchronous OOK. FREQ assumes the Ebyte module's 26 MHz crystal.
const EWFS_RX: &[(u8, u8)] = &[
    (0x00, 0x0d), // IOCFG2: asynchronous receive data
    (0x02, 0x2e), // IOCFG0: high impedance in RX
    (0x07, 0x00), // PKTCTRL1: no packet filtering
    (0x08, 0x30), // PKTCTRL0: asynchronous serial mode
    (0x0a, 0x00), // CHANNR
    (0x0d, 0x10), // FREQ2
    (0x0e, 0xb0), // FREQ1
    (0x0f, 0x71), // FREQ0: 433.92 MHz
    (0x10, 0xa6), // MDMCFG4: ~135 kHz RX bandwidth
    (0x11, 0x83), // MDMCFG3: ~2.4 kBaud with exponent 6
    (0x12, 0x30), // MDMCFG2: OOK, no sync detector
    (0x18, 0x18), // MCSM0: calibrate when entering RX from idle
    (0x1b, 0x05), // AGCCTRL2: TI DN022 starting point
    (0x1c, 0x00), // AGCCTRL1
    (0x1d, 0x91), // AGCCTRL0
];

pub struct Radio {
    cs: Output<'static>,
    clock: Output<'static>,
    mosi: Output<'static>,
    miso: Input<'static>,
    delay: Delay,
}

#[derive(Clone, Copy)]
pub struct ChipId {
    pub part: u8,
    pub version: u8,
}

pub enum Error {
    ReadyTimeout,
    UnexpectedId(ChipId),
    RegisterMismatch {
        address: u8,
        expected: u8,
        actual: u8,
    },
    NotReceiving(u8),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ReadyTimeout => f.write_str("CC1101 MISO stayed high after CSN went low"),
            Self::UnexpectedId(id) => write!(
                f,
                "unexpected CC1101 ID: PARTNUM=0x{:02x} VERSION=0x{:02x}",
                id.part, id.version
            ),
            Self::RegisterMismatch {
                address,
                expected,
                actual,
            } => write!(
                f,
                "register 0x{address:02x} read 0x{actual:02x}, expected 0x{expected:02x}"
            ),
            Self::NotReceiving(state) => {
                write!(f, "CC1101 did not enter RX (MARCSTATE=0x{state:02x})")
            }
        }
    }
}

impl Radio {
    pub fn new(
        cs: Output<'static>,
        clock: Output<'static>,
        mosi: Output<'static>,
        miso: Input<'static>,
    ) -> Self {
        Self {
            cs,
            clock,
            mosi,
            miso,
            delay: Delay::new(),
        }
    }

    pub fn identify(&mut self) -> Result<ChipId, Error> {
        self.reset()?;
        let id = ChipId {
            part: self.read_status(PARTNUM)?,
            version: self.read_status(VERSION)?,
        };
        if id.part == 0 && !matches!(id.version, 0 | 0xff) {
            Ok(id)
        } else {
            Err(Error::UnexpectedId(id))
        }
    }

    pub fn start_rx(&mut self) -> Result<(), Error> {
        self.identify()?;
        for &(address, expected) in EWFS_RX {
            let mut actual = 0;
            for _ in 0..3 {
                self.transaction(&[address, expected])?;
                self.delay.delay_micros(25);
                actual = self.transaction(&[0x80 | address, 0])?;
                if actual == expected {
                    break;
                }
            }
            if actual != expected {
                return Err(Error::RegisterMismatch {
                    address,
                    expected,
                    actual,
                });
            }
        }
        self.transaction(&[SRX])?;
        let mut state = 0;
        for _ in 0..25 {
            state = self.read_status(MARCSTATE)? & 0x1f;
            if state == 0x0d {
                return Ok(());
            }
            self.delay.delay_millis(1);
        }
        Err(Error::NotReceiving(state))
    }

    pub fn idle(&mut self) -> Result<(), Error> {
        self.transaction(&[SIDLE])?;
        Ok(())
    }

    fn reset(&mut self) -> Result<(), Error> {
        self.cs.set_high();
        self.clock.set_high();
        self.mosi.set_low();
        self.cs.set_low();
        self.delay.delay_micros(5);
        self.cs.set_high();
        self.delay.delay_micros(50);
        self.clock.set_low();

        self.cs.set_low();
        let result = self.wait_ready().and_then(|()| {
            self.exchange(SRES);
            self.wait_ready()
        });
        self.cs.set_high();
        result
    }

    fn read_status(&mut self, address: u8) -> Result<u8, Error> {
        // Set the burst bit because status addresses overlap command strobes.
        self.transaction(&[0xc0 | address, 0])
    }

    fn transaction(&mut self, bytes: &[u8]) -> Result<u8, Error> {
        self.cs.set_low();
        self.delay.delay_micros(2);
        let result = self.wait_ready().map(|()| {
            let mut last = 0;
            for &byte in bytes {
                last = self.exchange(byte);
            }
            last
        });
        self.delay.delay_micros(2);
        self.cs.set_high();
        // Leave a definite chip-select gap between back-to-back writes
        // and their readbacks, even when the optimizer inlines both.
        self.delay.delay_micros(10);
        result
    }

    fn wait_ready(&self) -> Result<(), Error> {
        for _ in 0..5000 {
            if self.miso.is_low() {
                return Ok(());
            }
            self.delay.delay_micros(1);
        }
        Err(Error::ReadyTimeout)
    }

    fn exchange(&mut self, byte: u8) -> u8 {
        // Slow mode-0 SPI keeps the ready handshake on the same MISO pin
        // and makes the first traces easy to inspect on a logic analyzer.
        let mut received = 0;
        for shift in (0..8).rev() {
            self.mosi.set_level(Level::from(byte & (1 << shift) != 0));
            self.delay.delay_micros(2);
            self.clock.set_high();
            self.delay.delay_micros(2);
            received = (received << 1) | u8::from(self.miso.is_high());
            self.clock.set_low();
        }
        received
    }
}
