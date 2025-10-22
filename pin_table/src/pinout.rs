//! Chip pinout definition.

use super::PackageSize;

#[derive(Debug)]
pub struct Pinout {
    pub pins: PackageSize,
    pub a: &'static [u8],
    pub d: &'static [u8; 8],
    pub cs: &'static [u8],
    pub ones: &'static [u8],
}

const D32: &[u8; 8] = &[13, 14, 15, 17, 18, 19, 20, 21];

pub const M27C_32_20: Pinout = Pinout {
    pins: PackageSize::JP3,
    a: &[12, 11, 10, 9, 8, 7, 6, 5, 27, 26, 23, 25, 4, 28, 29, 3, 2, 30, 31, 1],
    d: D32,
    cs: &[22, 24],
    ones: &[],
};
