#![no_std]

use num_enum::TryFromPrimitive;

#[cfg(test)]
mod pin_table;

/// Chip and bank address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ChipBank {
    C0A = 0,
    C0B = 1,
    C1A = 2,
    C1B = 3,
    C2 = 4,
}

/// Size of the IC package.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, TryFromPrimitive)]
#[repr(u8)]
pub enum PackageSize {
    JP11 = 8,
    JP9 = 14,
    JP8 = 16,
    JP7 = 18,
    JP6 = 20,
    JP5 = 24,
    JP4 = 28,
    JP3 = 32,
    JP2 = 36,
    #[default]
    JP1 = 40,
}

use PackageSize::*;
pub const ALL_SIZES: [PackageSize; 10] = [JP1, JP2, JP3, JP4, JP5, JP6, JP7, JP8, JP9, JP11];

impl PackageSize {
    /// Determine chip, bank and bit offset for given socket pin number.
    pub fn pin2reg(&self, pin: u8) -> Option<(ChipBank, u8)> {
        if pin == 0 || pin > *self as u8 {
            return None;
        }
        let socket_pin = pin + (40 - *self as u8) / 2;
        socket_pin2reg(socket_pin)
    }

    /// Get power pin chip, bank and bit.
    pub fn power_pin(&self) -> (ChipBank, u8) {
        self.pin2reg(*self as u8).unwrap()
    }
}

/// Determine chip, bank and bit offset for given socket pin number.
fn socket_pin2reg(pin: u8) -> Option<(ChipBank, u8)> {
    use ChipBank::*;
    match pin {
        1..=8 => Some((C0A, 8 - pin)),
        9..=11 => Some((C2, pin - 9)),
        12..=19 => Some((C1B, 19 - pin)),
        20 => None,
        21..=28 => Some((C1A, 28 - pin)),
        29..=32 => Some((C2, 35 - pin)),
        33..=40 => Some((C0B, 40 - pin)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::pin_table::PIN_TABLE;
    use super::{ALL_SIZES, ChipBank, PackageSize, socket_pin2reg};

    #[test]
    fn pin_numbering() {
        for p in 1..=40 {
            let v = if let Some((cb, pin)) = socket_pin2reg(p) {
                (cb, pin)
            } else {
                (ChipBank::C2, 99)
            };
            assert_eq!(v, PIN_TABLE[p as usize - 1]);
        }
    }

    #[test]
    fn invalid_pins() {
        assert_eq!(socket_pin2reg(0), None);
        assert_eq!(socket_pin2reg(20), None);
        for p in 41..=50 {
            assert_eq!(socket_pin2reg(p), None);
        }
    }

    #[test]
    fn power_pins() {
        for s in ALL_SIZES {
            use PackageSize::*;
            let pp = match s {
                JP1 => 40,
                JP2 => 38,
                JP3 => 36,
                JP4 => 34,
                JP5 => 32,
                JP6 => 30,
                JP7 => 29,
                JP8 => 28,
                JP9 => 27,
                JP11 => 24,
            };
            assert_eq!(Some(s.power_pin()), socket_pin2reg(pp));
        }
    }

    #[test]
    fn ground_pins() {
        for s in ALL_SIZES {
            assert_eq!(s.pin2reg(s as u8 / 2), None);
        }
    }
}
