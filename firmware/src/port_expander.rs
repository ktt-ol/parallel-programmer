//! Register-level handling of three MCP23S17/MCP23S08 chips.

use embassy_embedded_hal::shared_bus::asynch::spi::SpiDevice;
use embassy_stm32::{gpio::Output, mode::Async, spi::Spi as RawSpi};
use embassy_sync::blocking_mutex::raw::NoopRawMutex;
use embedded_hal_async::spi::SpiDevice as SpiDeviceTrait;

use pin_table::ChipBank;

pub type Spi = SpiDevice<'static, NoopRawMutex, RawSpi<'static, Async>, Output<'static>>;
pub use cache::Cache;

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reg {
    Dir = 0x00,
    Pup = 0x56,
    Inp = 0xA9,
    Out = 0xFA,
}

impl Reg {
    #[inline]
    const fn cache_idx(&self) -> usize {
        ((*self as u8) >> 4) as usize
    }

    #[inline]
    const fn address(&self) -> u8 {
        (*self as u8) & 0x0F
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
        use ChipBank::*;
        // Switch chips to 8+8 dual-bank mode.
        // Both S17 do require this, S08 does not.
        for chipbank in [C0A, C1A] {
            // IOCON? BANK=1 HAEN=1 ODR=1
            // IOCON? BANK=1 HAEN=1 ODR=1
            // OLATA =
            // GPINTENB = 0
            for (r, d) in [
                (0x05, 0b1000_1100),
                (0x0A, 0b1000_1100),
                (0x0A, 0),
                (0x12, 0),
            ] {
                self.spi.read_write_low(Op::W, chipbank, r, d).await;
            }
        }
        self.spi.read_write_low(Op::W, C2, 0x05, 0b0000_1100).await; // IOCON HAEN=1 ODR=1

        // Initialize the cache.
        for chipbank in [C0A, C1A, C0B, C1B, C2] {
            for reg in [Reg::Dir, Reg::Pup, Reg::Out, Reg::Inp] {
                self.read(chipbank, reg).await;
            }
        }
    }

    /// Read cached pin value.
    pub fn read_pin_cached(&self, (chipbank, pin): (ChipBank, u8)) -> bool {
        self.cache.get(chipbank, Reg::Inp) & (1 << pin) != 0
    }

    /// Change bits in given register.
    pub async fn write(&mut self, chipbank: ChipBank, reg: Reg, change: impl FnOnce(&mut u8)) {
        let cached = self.cache.get_mut(chipbank, reg);
        let mut val = *cached;
        change(&mut val);
        if val != *cached {
            *cached = val;
            self.spi
                .read_write_low(Op::W, chipbank, reg.address(), val)
                .await;
        }
    }

    /// Change bits in register of all chips.
    pub async fn write_all(&mut self, reg: Reg, change: bit_reorder::WithBits<'_>) {
        use ChipBank::*;
        let mut c = self.cache.for_reg(reg);
        let old = c.to_owned();
        change.apply(&mut c);
        for chipbank in [C0A, C0B, C1A, C1B, C2] {
            if c[chipbank] != old[chipbank] {
                self.spi
                    .read_write_low(Op::W, chipbank, reg.address(), c[chipbank])
                    .await;
            }
        }
    }

    /// Read all data pins at once.
    pub async fn read_all(&mut self, reg: Reg, pins: &bit_reorder::BitReorder) -> u32 {
        use ChipBank::*;
        for chipbank in [C0A, C0B, C1A, C1B, C2] {
            self.read(chipbank, reg).await;
        }
        let c = self.cache.for_reg(reg);
        pins.extract(&c)
    }

    /// Middle level register write.
    pub async fn read(&mut self, chipbank: ChipBank, reg: Reg) -> u8 {
        let val = self
            .spi
            .read_write_low(Op::R, chipbank, reg.address(), 0)
            .await;
        let cached = self.cache.get_mut(chipbank, reg);
        *cached = val;
        val
    }
}

#[repr(u8)]
enum Op {
    W = 0,
    R = 1,
}

trait ReadWriteLow {
    /// Low-level register read/write.
    async fn read_write_low(&mut self, op: Op, chipbank: ChipBank, reg: u8, value: u8) -> u8;
}

impl ReadWriteLow for Spi {
    /// Low-level register read.
    async fn read_write_low(&mut self, op: Op, chipbank: ChipBank, reg: u8, value: u8) -> u8 {
        let chip = chipbank as u8 & 0b1111_1110;
        let reg = reg | ((chipbank as u8 & 1) << 4);
        let header = 0b_0100_000_0 | chip | op as u8;
        let mut buf = [header, reg, value];
        self.transfer_in_place(&mut buf).await.unwrap();
        buf[2]
    }
}

mod cache {
    use super::{ChipBank, Reg};
    use core::ops;

    pub struct Cache {
        data: [u8; 20],
    }

    impl Cache {
        pub const fn new() -> Self {
            Self { data: [0; 20] }
        }

        pub fn get(&self, chipbank: ChipBank, reg: Reg) -> &u8 {
            &self.data[cache_index(chipbank, reg)]
        }

        pub fn get_mut(&mut self, chipbank: ChipBank, reg: Reg) -> &mut u8 {
            &mut self.data[cache_index(chipbank, reg)]
        }

        pub fn for_reg(&mut self, reg: Reg) -> CacheSlice<'_> {
            let data = &mut self.data[reg.cache_idx()..reg.cache_idx() + 5];
            let data = data.try_into().unwrap();
            CacheSlice { data }
        }
    }

    pub struct CacheSlice<'t> {
        data: &'t mut [u8; 5],
    }

    impl CacheSlice<'_> {
        #[inline]
        pub(super) fn to_owned(&self) -> RegBytes {
            RegBytes {
                data: self.data.clone(),
            }
        }
    }

    impl ops::Index<ChipBank> for CacheSlice<'_> {
        type Output = u8;
        #[inline]
        fn index(&self, idx: ChipBank) -> &Self::Output {
            &self.data[idx as usize]
        }
    }

    impl ops::IndexMut<ChipBank> for CacheSlice<'_> {
        #[inline]
        fn index_mut(&mut self, idx: ChipBank) -> &mut Self::Output {
            &mut self.data[idx as usize]
        }
    }

    impl<'t> ops::BitAndAssign<&'t RegBytes> for CacheSlice<'_> {
        #[inline]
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
        #[inline]
        pub const fn new(byte: u8) -> Self {
            Self { data: [byte; 5] }
        }
    }

    impl ops::Index<ChipBank> for RegBytes {
        type Output = u8;
        #[inline]
        fn index(&self, idx: ChipBank) -> &Self::Output {
            &self.data[idx as usize]
        }
    }

    impl ops::IndexMut<ChipBank> for RegBytes {
        #[inline]
        fn index_mut(&mut self, idx: ChipBank) -> &mut Self::Output {
            &mut self.data[idx as usize]
        }
    }

    #[inline]
    fn cache_index(chipbank: ChipBank, reg: Reg) -> usize {
        reg.cache_idx() + chipbank as usize
    }
}

pub mod bit_reorder {
    use super::{
        ChipBank,
        cache::{CacheSlice, RegBytes},
    };
    use pin_table::PackageSize;

    /// Bit reorder engine.
    pub struct BitReorder {
        bits: usize,
        and_mask: RegBytes,
        selector_mask: [(ChipBank, u8); 24],
    }

    impl BitReorder {
        pub fn new(package: &PackageSize, pins: &[u8]) -> Option<Self> {
            let mut and_mask = RegBytes::new(0xff);
            let mut selector_mask = [(ChipBank::C0A, 0); 24];
            for (i, &pin) in pins.iter().enumerate() {
                let (chipbank, bit) = package.pin2reg(pin)?;
                and_mask[chipbank] &= !(1 << bit);
                selector_mask[i] = (chipbank, (1 << bit));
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

        pub(super) fn extract(&self, slice: &CacheSlice) -> u32 {
            let mut ret = 0;
            for m in self.selector_mask[0..self.bits].iter().rev() {
                ret <<= 1;
                if slice[m.0] & m.1 != 0 {
                    ret |= 1;
                }
            }
            ret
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
