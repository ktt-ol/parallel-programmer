//! Main command-line loop.

use embassy_usb::class::cdc_acm::{Receiver, Sender};
use embassy_usb_driver::{Driver, EndpointError};
use heapless::{String, format};

use crate::{
    chip_read::{Pinout, chip_read},
    parser::{Command, Parser, PinList, PowerCmd},
    platform::Platform,
};

#[derive(Debug, Clone, Copy)]
pub struct Disconnected;

impl From<EndpointError> for Disconnected {
    fn from(e: EndpointError) -> Self {
        match e {
            EndpointError::Disabled => Disconnected,
            EndpointError::BufferOverflow => panic!("USB buffer overflow"),
        }
    }
}

pub async fn main_loop<'d>(
    usb_tx: &mut Sender<'d, impl Driver<'d>>,
    usb_rx: &mut Receiver<'d, impl Driver<'d>>,
    platform: &mut Platform,
) -> Result<(), Disconnected> {
    let mut inbuf = [0; 64];
    let mut parser = Parser::new();

    let mut pinout = Pinout::default();

    loop {
        let size = usb_rx.read_packet(&mut inbuf).await?;
        let input = &inbuf[..size];

        for byte in input {
            if let Some(cmd) = parser.feed(*byte) {
                let reply = match cmd {
                    Command::Led { index, color } => {
                        platform.leds.set_color(index, color).await;
                        String::new()
                    }

                    Command::Voltage => {
                        let v = platform.voltage.read().await;
                        format!("V{v}\r\n").unwrap()
                    }

                    Command::Power(p) => {
                        let voltage = match p {
                            PowerCmd::On => {
                                platform.pins.enable().await;
                                Some(platform.voltage.read().await)
                            }
                            PowerCmd::Off => {
                                platform.pins.disable().await;
                                None
                            }
                            PowerCmd::Check => Some(platform.voltage.read().await),
                        };
                        let s = if platform.pins.is_enabled() { '1' } else { '0' };
                        let npins: String<4> = if let Some(size) = platform.pins.package_size() {
                            format!(" N{}", size as u8).unwrap()
                        } else {
                            String::new()
                        };
                        let voltage: String<6> = if let Some(voltage) = voltage {
                            format!(" V{voltage}").unwrap()
                        } else {
                            String::new()
                        };
                        format!("P{s}{npins}{voltage}\r\n").unwrap()
                    }

                    Command::Pin { pin, value } => {
                        let v = platform.pins.get_set_pin(pin, value).await;
                        let v = if v { '1' } else { '0' };
                        format!("{pin}={v}\r\n").unwrap()
                    }

                    Command::SetPinCount { package } => {
                        pinout.size = package;
                        String::new()
                    }

                    Command::SetPinList { pinlist, pins } => {
                        *(match pinlist {
                            PinList::Address => &mut pinout.a,
                            PinList::Data => &mut pinout.d,
                            PinList::Ones => &mut pinout.ones,
                            PinList::Zeroes => &mut pinout.zeroes,
                        }) = pins;
                        String::new()
                    }

                    Command::ChipRead => {
                        chip_read(&pinout, &mut platform.pins, &mut platform.leds, usb_tx).await?;
                        String::new()
                    }

                    Command::SyntaxError => {
                        format!("SYNTAX ERROR\r\n").unwrap()
                    }
                };

                if !reply.is_empty() {
                    usb_tx.write(reply).await?;
                }
            }
        }
    }
}

pub(crate) trait UsbPrint {
    async fn write(&mut self, text: String<64>) -> Result<(), EndpointError>;
}

impl<'d, D> UsbPrint for Sender<'d, D>
where
    D: Driver<'d>,
{
    async fn write(&mut self, text: String<64>) -> Result<(), EndpointError> {
        self.write_packet(&text.as_bytes()).await
    }
}
