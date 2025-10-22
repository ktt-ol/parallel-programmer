//! Register-level handling of three MCP23S17/MCP23S08 chips.

use embassy_embedded_hal::shared_bus::asynch::spi::SpiDevice;
use embassy_stm32::{gpio::Output, mode::Async, spi::Spi as RawSpi};
use embassy_sync::blocking_mutex::raw::NoopRawMutex;
use embedded_hal_async::spi::SpiDevice as SpiDeviceTrait;

use pin_table::{Bank, Chip};

pub type Spi = SpiDevice<'static, NoopRawMutex, RawSpi<'static, Async>, Output<'static>>;
pub use cache::Cache;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reg {
    Dir = 0x00,
    Pup = 0x06,
    Inp = 0x09,
    Out = 0x0A,
}

impl Reg {
    fn idx(&self) -> usize {
        match self {
            Reg::Dir => 0,
            Reg::Pup => 1,
            Reg::Out => 2,
            Reg::Inp => 3,
        }
    }
}


pub struct Ports {
    spi: Spi,
    cache: Cache,
}

impl Ports {
    /// Initialize port expanders connected to the SPI bus.
    pub fn new(spi: Spi) -> Self {
        Self {
            spi,
            cache: Cache::new(),
        }
    }

    /// Port expander initialization.
    pub async fn initialize(&mut self) {
        // Switch chips to 8+8 dual-bank mode.
        // Both S17 do require this, S08 does not.
        for chip in [Chip::C0, Chip::C1] {
            self.write_low(chip, 0x05, 0b1000_1100).await; // IOCON? BANK=1 HAEN=1 ODR=1
            self.write_low(chip, 0x0A, 0b1000_1100).await; // IOCON? BANK=1 HAEN=1 ODR=1
            self.write_low(chip, 0x0A, 0b0000_0000).await; // OLATA
            self.write_low(chip, 0x12, 0b0000_0000).await; // GPINTENB
        }
        self.write_low(Chip::C2, 0x05, 0b0000_1100).await; // IOCON HAEN=1 ODR=1

        // Initialize the cache.
        for chip in [Chip::C0, Chip::C1, Chip::C2] {
            for &bank in if chip == Chip::C2 {
                &[Bank::A][..]
            } else {
                &[Bank::A, Bank::B][..]
            } {
                for reg in [Reg::Dir, Reg::Pup, Reg::Out, Reg::Inp] {
                    self.read(chip, bank, reg).await;
                }
            }
        }
    }

    /// Read cached pin value.
    pub fn read_pin_cached(&self, (chip, bank, pin): (Chip, Bank, u8)) -> bool {
        self.cache.get(chip, bank, Reg::Inp).map(|&b| b & (1 << pin) != 0).unwrap_or(false)
    }

    /// Change bits in given register.
    pub async fn write(&mut self, chip: Chip, bank: Bank, reg: Reg, change: impl FnOnce(&mut u8)) {
        if let Some(cached) = self.cache.get_mut(chip, bank, reg) {
            let mut val = *cached;
            change(&mut val);
            if val != *cached {
                *cached = val;
                self.write_low(chip, bank as u8 + reg as u8, val).await;
            }
        }
    }

    /// Middle level register write.
    pub async fn read(&mut self, chip: Chip, bank: Bank, reg: Reg) -> u8 {
        let val = self.read_low(chip, bank as u8 + reg as u8).await;
        if let Some(cached) = self.cache.get_mut(chip, bank, reg) {
            *cached = val;
        }
        val
    }

    /// Low-level register write.
    async fn write_low(&mut self, chip: Chip, reg: u8, value: u8) {
        let header = 0b_0100_000_0 | ((chip as u8) << 1);
        self.spi.write(&[header, reg, value]).await.unwrap()
    }

    /// Low-level register read.
    async fn read_low(&mut self, chip: Chip, reg: u8) -> u8 {
        let header = 0b_0100_000_1 | ((chip as u8) << 1);
        let mut buf = [header, reg, 0];
        self.spi.transfer_in_place(&mut buf).await.unwrap();
        buf[2]
    }
}

mod cache {
    use super::{Chip, Bank, Reg};

    pub struct Cache {
        data: [u8; 20],
    }

    impl Cache {
        pub fn new() -> Self {
            Self {
                data: [0; 20],
            }
        }

        pub fn get(&self, chip: Chip, bank: Bank, reg: Reg) -> Option<&u8> {
            cache_index(chip, bank, reg).map(|i| &self.data[i])
        }

        pub fn get_mut(&mut self, chip: Chip, bank: Bank, reg: Reg) -> Option<&mut u8> {
            cache_index(chip, bank, reg).map(|i| &mut self.data[i])
        }
    }

    fn cache_index(chip: Chip, bank: Bank, reg: Reg) -> Option<usize> {
        let idx = reg.idx() + ((bank as usize) >> 4) * 4 + (chip as usize) * 8;
        if idx < 20 { Some(idx) } else { None }
    }
}
