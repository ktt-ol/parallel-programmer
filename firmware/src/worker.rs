//! Main command-line loop.

use embassy_usb::class::cdc_acm::{Sender, Receiver};
use embassy_usb_driver::{Driver, EndpointError};
use heapless::{String, Vec, format};

use pin_table::pinout::Pinout;

use crate::{
    chip_read::chip_read,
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

    let mut address_pins: Vec<u8, 24> = Vec::new();
    let mut data_pins: Vec<u8, 24> = Vec::new();

    loop {
        let size = usb_rx.read_packet(&mut inbuf).await?;
        let input = &inbuf[..size];

        for byte in input {
            if let Some(cmd) = parser.feed(*byte) {
                match cmd {
                    Command::Led { index, color } => {
                        platform.leds.set_color(index, color).await;
                    }

                    Command::Voltage => {
                        let v = platform.voltage.read().await;
                        usb_tx.write(format!("V{v}\r\n").unwrap()).await?;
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
                        usb_tx.write(format!("P{s}{npins}{voltage}\r\n").unwrap())
                            .await?;
                    }

                    Command::Pin { pin, value } => {
                        let v = platform.pins.get_set_pin(pin, value).await;
                        let v = if v { '1' } else { '0' };
                        usb_tx.write(format!("{pin}={v}\r\n").unwrap()).await?;
                    }

                    Command::SetPinList { pinlist, pins } => {
                        *(match pinlist {
                            PinList::Address => &mut address_pins,
                            PinList::Data => &mut data_pins,
                        }) = pins;
                    }

                    Command::ChipRead => {
                        let pinout = Pinout {
                            a: &address_pins,
                            d: &data_pins,
                            ..pin_table::pinout::M27C_32_20
                        };
                        chip_read(&pinout, &mut platform.pins, &mut platform.leds, usb_tx).await?;
                    }

                    Command::SyntaxError => {
                        usb_tx.write(format!("SYNTAX ERROR\r\n").unwrap()).await?;
                    }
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
