//! Parsing DFA for input strings.

use core::mem::replace;
use heapless::Vec;
use num_enum::TryFromPrimitive;
use smart_leds::RGB;

use pin_table::PackageSize;

/// Parser for incoming bytes.
pub struct Parser {
    state: State,
}

/// Command (parsing result).
#[derive(Debug)]
pub enum Command {
    /// Set LED color.
    Led { index: u32, color: RGB<u8> },
    /// Check supply voltage (5, 3.3 or 0 V).
    Voltage,
    /// Port expander power commands.
    Power(PowerCmd),
    /// Pin get/set commands.
    Pin { pin: u8, value: Option<bool> },
    /// Set runtime pin count.
    SetPinCount { package: PackageSize },
    /// Set runtime pin list.
    SetPinList { pinlist: PinList, pins: Vec<u8, 24> },
    /// Read the whole chip if possible.
    ChipRead,
    /// Syntax error. Do nothing.
    SyntaxError,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerCmd {
    On,
    Off,
    Check,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinList {
    Address,
    Data,
    Ones,
    Zeroes,
}

/// Internal parser state.
enum State {
    Initial,

    Led(Number<8>),
    LedEq(u32),
    LedColor(u32, Color),

    Voltage,
    VoltageAsk,

    Power,
    PowerCmd(PowerCmd),

    Pin(Number<40>),
    PinEq(u32),
    PinValue(u32, Option<bool>),

    SetPinCount,
    SetPinCountValue(Number<40>),

    SetPinList(PinList),
    SetPinListValue(PinList, Vec<u8, 24>, Number<40>),

    ChipRead,
}

impl State {
    fn finalize(self) -> Option<Command> {
        match self {
            State::LedColor(index, color) => Some(Command::Led {
                index,
                color: color.value(),
            }),
            State::VoltageAsk => Some(Command::Voltage),
            State::PowerCmd(cmd) => Some(Command::Power(cmd)),
            State::PinValue(pin, value) => Some(Command::Pin {
                pin: pin as u8,
                value,
            }),
            State::SetPinCountValue(value) => Some(
                if let Ok(package) = PackageSize::try_from_primitive(value.value() as u8) {
                    Command::SetPinCount { package }
                } else {
                    Command::SyntaxError
                },
            ),
            State::SetPinListValue(pinlist, mut values, last_value) => {
                Some(if values.push(last_value.value() as u8).is_ok() {
                    Command::SetPinList {
                        pinlist,
                        pins: values,
                    }
                } else {
                    Command::SyntaxError
                })
            }
            State::ChipRead => Some(Command::ChipRead),
            _ => None,
        }
    }
}

impl Parser {
    pub fn new() -> Self {
        Self {
            state: State::Initial,
        }
    }

    pub fn feed(&mut self, byte: u8) -> Option<Command> {
        if let Ok((state, cmd)) = next_state(replace(&mut self.state, State::Initial), byte) {
            self.state = state;
            cmd
        } else {
            self.state = State::Initial;
            Some(Command::SyntaxError)
        }
    }
}

#[derive(Debug)]
struct SyntaxError;

fn next_state(state: State, byte: u8) -> Result<(State, Option<Command>), SyntaxError> {
    Ok(match byte {
        b' ' | b'\r' | b'\n' => (State::Initial, state.finalize()),
        byte => (
            match (state, byte) {
                (State::Initial, b'L' | b'l') => State::Led(Number::new()),
                (State::Led(n), b'1'..=b'8') => State::LedEq(n.feed(byte)?.value()),
                (State::LedEq(n), b'=') => State::LedColor(n, Color::new()),
                (State::LedColor(n, c), b'0'..=b'9' | b'A'..=b'F' | b'a'..=b'f') => {
                    State::LedColor(n, c.feed(byte)?)
                }

                (State::Initial, b'N' | b'n') => State::SetPinCount,
                (State::SetPinCount, b'=') => State::SetPinCountValue(Number::new()),
                (State::SetPinCountValue(n), b'0'..=b'9') => State::SetPinCountValue(n.feed(byte)?),

                (State::Initial, b'V' | b'v') => State::Voltage,
                (State::Voltage, b'?') => State::VoltageAsk,

                (State::Initial, b'P' | b'p') => State::Power,
                (State::Power, b'0') => State::PowerCmd(PowerCmd::Off),
                (State::Power, b'1') => State::PowerCmd(PowerCmd::On),
                (State::Power, b'?') => State::PowerCmd(PowerCmd::Check),

                (State::Initial, b'0'..=b'9') => State::Pin(Number::new().feed(byte)?),
                (State::Pin(n), b'0'..=b'9') => State::Pin(n.feed(byte)?),
                (State::Pin(n), b'?') => State::PinValue(n.value(), None),
                (State::Pin(n), b'=') => State::PinEq(n.value()),
                (State::PinEq(n), b'0') => State::PinValue(n, Some(false)),
                (State::PinEq(n), b'1') => State::PinValue(n, Some(true)),

                (State::Initial, b'A' | b'a') => State::SetPinList(PinList::Address),
                (State::Initial, b'D' | b'd') => State::SetPinList(PinList::Data),
                (State::Initial, b'H' | b'h') => State::SetPinList(PinList::Ones),
                (State::Initial, b'Z' | b'z') => State::SetPinList(PinList::Zeroes),
                (State::SetPinList(l), b'=') => {
                    State::SetPinListValue(l, Vec::new(), Number::new())
                }
                (State::SetPinListValue(l, v, n), b'0'..=b'9') => {
                    State::SetPinListValue(l, v, n.feed(byte)?)
                }
                (State::SetPinListValue(l, mut v, n), b',') => {
                    v.push(n.value() as u8).map_err(|_| SyntaxError)?;
                    State::SetPinListValue(l, v, Number::new())
                }

                (State::Initial, b'R' | b'r') => State::ChipRead,

                (_, _) => return Err(SyntaxError),
            },
            None,
        ),
    })
}

/// Number parser.
struct Number<const MAX: u32> {
    value: u32,
}

impl<const MAX: u32> Number<MAX> {
    fn new() -> Self {
        Self { value: 0 }
    }

    fn feed(mut self, byte: u8) -> Result<Self, SyntaxError> {
        if byte >= b'0' && byte <= b'9' {
            let v = self.value * 10 + (byte - b'0') as u32;
            if v <= MAX {
                self.value = v;
            } else {
                return Err(SyntaxError);
            }
        } else {
            return Err(SyntaxError);
        }
        Ok(self)
    }

    fn value(self) -> u32 {
        self.value
    }
}

/// Color code parser.
struct Color {
    value: u32,
}

impl Color {
    fn new() -> Self {
        Self { value: 0 }
    }

    fn feed(mut self, byte: u8) -> Result<Self, SyntaxError> {
        let v = match byte {
            b'0'..=b'9' => Some(byte - b'0'),
            b'A'..=b'F' => Some(byte - b'A' + 0x0A),
            b'a'..=b'f' => Some(byte - b'a' + 0x0A),
            _ => None,
        };

        if let Some(v) = v {
            let v = self.value * 16 + v as u32;
            if v <= 0xffffff {
                self.value = v;
            } else {
                return Err(SyntaxError);
            }
        } else {
            return Err(SyntaxError);
        }

        Ok(self)
    }

    fn value(self) -> RGB<u8> {
        let [b, g, r, _] = self.value.to_le_bytes();
        RGB::new(r, g, b)
    }
}
