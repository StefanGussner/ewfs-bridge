use core::fmt;
use esp_hal::{
    Blocking,
    delay::Delay,
    gpio::{Input, Output},
    peripherals::SPI2,
    spi::master::{Config, Spi},
    time::Rate,
};

use crate::ewfs::TX_BYTES;

const SRES: u8 = 0x30;
const SRX: u8 = 0x34;
const STX: u8 = 0x35;
const SIDLE: u8 = 0x36;
const SFTX: u8 = 0x3b;
const PARTNUM: u8 = 0x30;
const VERSION: u8 = 0x31;
const MARCSTATE: u8 = 0x35;
const TXBYTES: u8 = 0x3a;
const PATABLE: u8 = 0x3e;
const TX_FIFO_BURST: u8 = 0x7f;
const TX_PACKET_BYTES: usize = TX_BYTES + 1; // end the last sync with a low byte
const TX_PACKET_US: u32 = (TX_PACKET_BYTES as u32 * 8 * 1_000_000).div_ceil(4_500);
const TX_REPEATS: usize = 10;

// FREQ assumes the Ebyte module's 26 MHz crystal.
const EWFS_COMMON: &[(u8, u8)] = &[
    (0x02, 0x2e), // IOCFG0: high impedance
    (0x07, 0x00), // PKTCTRL1: no packet filtering
    (0x0a, 0x00), // CHANNR
    (0x0d, 0x10), // FREQ2
    (0x0e, 0xb0), // FREQ1
    (0x0f, 0x71), // FREQ0: 433.92 MHz
    (0x12, 0x30), // MDMCFG2: OOK, no hardware preamble or sync
    (0x18, 0x18), // MCSM0: calibrate when entering RX or TX from idle
];

const EWFS_RX: &[(u8, u8)] = &[
    (0x00, 0x0d), // IOCFG2: asynchronous receive data
    (0x08, 0x30), // PKTCTRL0: asynchronous serial mode
    (0x10, 0xa6), // MDMCFG4: ~135 kHz RX bandwidth
    (0x11, 0x83), // MDMCFG3: ~2.4 kBaud with exponent 6
    (0x1b, 0x05), // AGCCTRL2: TI DN022 starting point
    (0x1c, 0x00), // AGCCTRL1
    (0x1d, 0x91), // AGCCTRL0
];

const EWFS_TX: &[(u8, u8)] = &[
    (0x00, 0x2e),                  // IOCFG2: high impedance
    (0x06, TX_PACKET_BYTES as u8), // PKTLEN
    (0x08, 0x00),                  // PKTCTRL0: fixed length, no CRC or whitening
    (0x10, 0xa7),                  // MDMCFG4: symbol rate exponent 7
    (0x11, 0x6b),                  // MDMCFG3: 4,500.4 symbols/s with exponent 7
    (0x17, 0x00),                  // MCSM1: return to idle after the packet
    (0x22, 0x11),                  // FREND0: select PATABLE[1] for OOK high
];

pub struct Radio {
    cs: Output<'static>,
    spi: Spi<'static, Blocking>,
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
    Spi(esp_hal::spi::Error),
    UnexpectedId(ChipId),
    RegisterMismatch {
        address: u8,
        expected: u8,
        actual: u8,
    },
    NotReceiving(u8),
    PowerTableMismatch,
    TxQueueMismatch {
        expected: usize,
        actual: u8,
    },
    TxUnderflow,
    TxIncomplete {
        state: u8,
        bytes: u8,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ReadyTimeout => f.write_str("CC1101 MISO stayed high after CSN went low"),
            Self::Spi(error) => write!(f, "ESP32 SPI transfer failed: {error:?}"),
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
            Self::PowerTableMismatch => f.write_str("CC1101 power table verification failed"),
            Self::TxQueueMismatch { expected, actual } => write!(
                f,
                "CC1101 TX FIFO contained {actual} bytes after loading {expected}"
            ),
            Self::TxUnderflow => f.write_str("CC1101 transmit FIFO underflow"),
            Self::TxIncomplete { state, bytes } => write!(
                f,
                "CC1101 did not finish transmitting (MARCSTATE=0x{state:02x}, TXBYTES=0x{bytes:02x})"
            ),
        }
    }
}

impl Radio {
    pub fn new(
        peripheral: SPI2<'static>,
        mut cs: Output<'static>,
        clock: Output<'static>,
        mosi: Output<'static>,
        miso: Input<'static>,
    ) -> Self {
        let delay = Delay::new();
        // Power-on reset preamble. SCLK starts high and SI starts low.
        cs.set_low();
        delay.delay_micros(5);
        cs.set_high();
        delay.delay_micros(50);
        let spi = Spi::new(
            peripheral,
            Config::default().with_frequency(Rate::from_mhz(1)),
        )
        .unwrap()
        .with_sck(clock)
        .with_mosi(mosi)
        .with_miso(miso.peripheral_input());
        Self {
            cs,
            spi,
            miso,
            delay,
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
        self.configure(EWFS_RX)?;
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

    pub fn transmit(&mut self, packet: &[u8; TX_BYTES], muted: bool) -> Result<(), Error> {
        self.configure(EWFS_TX)?;
        // PATABLE[0] is off. PATABLE[1] is also off for the bench check.
        let high = if muted { 0 } else { 0x1d };
        self.transaction(&[0x40 | PATABLE, 0, high])?;
        if self.transaction(&[0x80 | PATABLE, 0])? != 0
            || self.transaction(&[0xc0 | PATABLE, 0, 0])? != high
        {
            return Err(Error::PowerTableMismatch);
        }

        let mut fifo = [0; TX_PACKET_BYTES + 1];
        fifo[0] = TX_FIFO_BURST;
        fifo[1..=TX_BYTES].copy_from_slice(packet);

        for repeat in 0..TX_REPEATS {
            if repeat > 0 {
                self.delay.delay_millis(10);
            }
            if let Err(error) = self.transmit_once(&fifo) {
                let _ = self.idle();
                return Err(error);
            }
        }
        Ok(())
    }

    fn transmit_once(&mut self, fifo: &[u8]) -> Result<(), Error> {
        self.transaction(&[SFTX])?;
        self.transaction(fifo)?;
        let queued = self.read_status(TXBYTES)?;
        if usize::from(queued) != TX_PACKET_BYTES {
            return Err(Error::TxQueueMismatch {
                expected: TX_PACKET_BYTES,
                actual: queued,
            });
        }
        self.transaction(&[STX])?;

        // Read the FIFO and MARCSTATE after the packet can finish. The CC1101
        // errata documents unreliable SPI reads of changing status fields.
        self.delay.delay_micros(TX_PACKET_US);
        let mut state = 0;
        let mut bytes = 0;
        for _ in 0..40 {
            state = self.read_status(MARCSTATE)? & 0x1f;
            bytes = self.read_status(TXBYTES)?;
            if bytes & 0x80 != 0 {
                return Err(Error::TxUnderflow);
            }
            if state == 0x01 && bytes == 0 {
                return Ok(());
            }
            self.delay.delay_millis(1);
        }
        Err(Error::TxIncomplete { state, bytes })
    }

    fn configure(&mut self, profile: &[(u8, u8)]) -> Result<(), Error> {
        self.identify()?;
        for &(address, expected) in EWFS_COMMON.iter().chain(profile) {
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
        Ok(())
    }

    pub fn idle(&mut self) -> Result<(), Error> {
        self.transaction(&[SIDLE])?;
        Ok(())
    }

    fn reset(&mut self) -> Result<(), Error> {
        self.cs.set_low();
        self.delay.delay_micros(2);
        let result = self.wait_ready().and_then(|()| {
            self.spi.transfer(&mut [SRES]).map_err(Error::Spi)?;
            self.wait_ready()
        });
        self.cs.set_high();
        self.delay.delay_micros(10);
        result
    }

    fn read_status(&mut self, address: u8) -> Result<u8, Error> {
        // Set the burst bit because status addresses overlap command strobes.
        self.transaction(&[0xc0 | address, 0])
    }

    fn transaction(&mut self, bytes: &[u8]) -> Result<u8, Error> {
        let mut buffer = [0; TX_PACKET_BYTES + 1];
        let buffer = &mut buffer[..bytes.len()];
        buffer.copy_from_slice(bytes);
        self.cs.set_low();
        self.delay.delay_micros(2);
        let result = self.wait_ready().and_then(|()| {
            self.spi.transfer(buffer).map_err(Error::Spi)?;
            Ok(buffer[buffer.len() - 1])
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
}
