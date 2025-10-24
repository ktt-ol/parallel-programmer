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
            Reg::Pup => 5,
            Reg::Out => 10,
            Reg::Inp => 15,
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
            self.spi.write_low(chip, 0x05, 0b1000_1100).await; // IOCON? BANK=1 HAEN=1 ODR=1
            self.spi.write_low(chip, 0x0A, 0b1000_1100).await; // IOCON? BANK=1 HAEN=1 ODR=1
            self.spi.write_low(chip, 0x0A, 0b0000_0000).await; // OLATA
            self.spi.write_low(chip, 0x12, 0b0000_0000).await; // GPINTENB
        }
        self.spi.write_low(Chip::C2, 0x05, 0b0000_1100).await; // IOCON HAEN=1 ODR=1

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
        self.cache
            .get(chip, bank, Reg::Inp)
            .map(|&b| b & (1 << pin) != 0)
            .unwrap_or(false)
    }

    /// Change bits in given register.
    pub async fn write(&mut self, chip: Chip, bank: Bank, reg: Reg, change: impl FnOnce(&mut u8)) {
        if let Some(cached) = self.cache.get_mut(chip, bank, reg) {
            let mut val = *cached;
            change(&mut val);
            if val != *cached {
                *cached = val;
                self.spi.write_low(chip, bank as u8 + reg as u8, val).await;
            }
        }
    }

    /// Change bits in register of all chips.
    pub async fn write_all(&mut self, reg: Reg, change: bit_reorder::WithBits<'_>) {
        let mut c = self.cache.for_reg(reg);
        let old = c.to_owned();
        change.apply(&mut c);
        for chip in [Chip::C0, Chip::C1, Chip::C2] {
            for bank in [Bank::A, Bank::B] {
                if chip != Chip::C2 || bank != Bank::B {
                    let i = cache::Idx::new(chip, bank);
                    if c[i] != old[i] {
                        self.spi.write_low(chip, bank as u8 + reg as u8, c[i]).await;
                    }
                }
            }
        }
    }

    /// Middle level register write.
    pub async fn read(&mut self, chip: Chip, bank: Bank, reg: Reg) -> u8 {
        let val = self.spi.read_low(chip, bank as u8 + reg as u8).await;
        if let Some(cached) = self.cache.get_mut(chip, bank, reg) {
            *cached = val;
        }
        val
    }
}

trait ReadWriteLow {
    /// Low-level register write.
    async fn write_low(&mut self, chip: Chip, reg: u8, value: u8);
    /// Low-level register read.
    async fn read_low(&mut self, chip: Chip, reg: u8) -> u8;
}

impl ReadWriteLow for Spi {
    /// Low-level register write.
    async fn write_low(&mut self, chip: Chip, reg: u8, value: u8) {
        let header = 0b_0100_000_0 | ((chip as u8) << 1);
        self.write(&[header, reg, value]).await.unwrap()
    }

    /// Low-level register read.
    async fn read_low(&mut self, chip: Chip, reg: u8) -> u8 {
        let header = 0b_0100_000_1 | ((chip as u8) << 1);
        let mut buf = [header, reg, 0];
        self.transfer_in_place(&mut buf).await.unwrap();
        buf[2]
    }
}

mod cache {
    use super::{Bank, Chip, Reg};
    use core::ops;

    pub struct Cache {
        data: [u8; 20],
    }

    impl Cache {
        pub fn new() -> Self {
            Self { data: [0; 20] }
        }

        pub fn get(&self, chip: Chip, bank: Bank, reg: Reg) -> Option<&u8> {
            cache_index(chip, bank, reg).map(|i| &self.data[i])
        }

        pub fn get_mut(&mut self, chip: Chip, bank: Bank, reg: Reg) -> Option<&mut u8> {
            cache_index(chip, bank, reg).map(|i| &mut self.data[i])
        }

        pub fn for_reg(&mut self, reg: Reg) -> CacheSlice<'_> {
            let data = &mut self.data[reg.idx()..reg.idx() + 5];
            let data = data.try_into().unwrap();
            CacheSlice { data }
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Idx(u8);

    impl Idx {
        pub fn new(chip: Chip, bank: Bank) -> Self {
            assert!(chip != Chip::C2 || bank != Bank::B);
            Self(((bank as u8) >> 4) + (chip as u8) * 2)
        }
    }

    pub struct CacheSlice<'t> {
        data: &'t mut [u8; 5],
    }

    impl CacheSlice<'_> {
        pub(super) fn to_owned(&self) -> RegBytes {
            RegBytes {
                data: self.data.clone(),
            }
        }
    }

    impl ops::Index<Idx> for CacheSlice<'_> {
        type Output = u8;
        fn index(&self, idx: Idx) -> &Self::Output {
            &self.data[idx.0 as usize]
        }
    }

    impl ops::IndexMut<Idx> for CacheSlice<'_> {
        fn index_mut(&mut self, idx: Idx) -> &mut Self::Output {
            &mut self.data[idx.0 as usize]
        }
    }

    impl<'t> ops::BitAndAssign<&'t RegBytes> for CacheSlice<'_> {
        fn bitand_assign(&mut self, rhs: &'t RegBytes) {
            for i in 0..5 {
                self.data[i] &= rhs.data[i]
            }
        }
    }

    pub struct RegBytes {
        data: [u8; 5],
    }

    impl RegBytes {
        pub fn new(byte: u8) -> Self {
            Self { data: [byte; 5] }
        }
    }

    impl ops::Index<Idx> for RegBytes {
        type Output = u8;
        fn index(&self, idx: Idx) -> &Self::Output {
            &self.data[idx.0 as usize]
        }
    }

    impl ops::IndexMut<Idx> for RegBytes {
        fn index_mut(&mut self, idx: Idx) -> &mut Self::Output {
            &mut self.data[idx.0 as usize]
        }
    }

    fn cache_index(chip: Chip, bank: Bank, reg: Reg) -> Option<usize> {
        if chip != Chip::C2 || bank != Bank::B {
            Some(reg.idx() + Idx::new(chip, bank).0 as usize)
        } else {
            None
        }
    }
}

pub mod bit_reorder {
    use super::{
        Bank, Chip,
        cache::{CacheSlice, Idx, RegBytes},
    };
    use pin_table::PackageSize;

    /// Bit reorder engine.
    pub struct BitReorder {
        bits: usize,
        and_mask: RegBytes,
        selector_mask: [(Idx, u8); 24],
    }

    impl BitReorder {
        pub fn new(package: &PackageSize, pins: &[u8]) -> Option<Self> {
            let mut and_mask = RegBytes::new(0xff);
            let mut selector_mask = [(Idx::new(Chip::C0, Bank::A), 0); 24];
            for (i, &pin) in pins.iter().enumerate() {
                let (chip, bank, bit) = package.pin2reg(pin)?;
                let idx = Idx::new(chip, bank);
                and_mask[idx] &= !(1 << bit);
                selector_mask[i] = (idx, (1 << bit));
            }

            Some(Self {
                bits: pins.len(),
                and_mask,
                selector_mask,
            })
        }

        pub(super) fn apply(&self, slice: &mut CacheSlice, mut data: u32) {
            *slice &= &self.and_mask;
            for m in &self.selector_mask[0..self.bits] {
                if data & 1 != 0 {
                    slice[m.0] |= m.1
                }
                data >>= 1;
            }
        }

        pub fn with(&self, data: u32) -> WithBits<'_> {
            WithBits {
                reorder: self,
                data,
            }
        }
    }

    pub struct WithBits<'t> {
        reorder: &'t BitReorder,
        data: u32,
    }

    impl WithBits<'_> {
        pub(super) fn apply(&self, slice: &mut CacheSlice) {
            self.reorder.apply(slice, self.data)
        }
    }
}
