//! Platform peripherals.

use embassy_stm32::{
    adc::{Adc, AdcChannel, AnyAdcChannel},
    gpio::Output,
    mode::Async,
    peripherals,
    usart::UartTx,
};
use embassy_time::Timer;
use smart_leds::{RGB, SmartLedsWriteAsync, colors};
use ws2812_uart::Ws2812;

use crate::port_expander::{Ports, Reg};
use pin_table::{ALL_SIZES, Bank, Chip, PackageSize};

pub use crate::port_expander::bit_reorder::{BitReorder, WithBits};

pub struct Platform {
    pub leds: Leds,
    pub pins: Pins,
    pub voltage: Voltage,
}

pub struct Leds {
    ws2812: Ws2812<UartTx<'static, Async>>,
    colors: [RGB<u8>; 8],
}

impl Leds {
    pub fn new(ws2812: Ws2812<UartTx<'static, Async>>) -> Self {
        Self {
            ws2812,
            colors: [colors::BLACK; 8],
        }
    }

    pub async fn set_color(&mut self, led: u32, color: RGB<u8>) {
        if led >= 1 && led <= 8 {
            self.colors[led as usize - 1] = color;
        }
        self.ws2812.write(self.colors.iter().cloned()).await.ok();
    }
}

pub struct Pins {
    enabled: bool,
    power_on: Output<'static>,
    reset: Output<'static>,
    ports: Ports,
    package_size: Option<PackageSize>,
}

impl Pins {
    pub fn new(power_on: Output<'static>, reset: Output<'static>, ports: Ports) -> Self {
        Self {
            enabled: false,
            power_on,
            reset,
            package_size: None,
            ports,
        }
    }

    pub async fn enable(&mut self) {
        if self.enabled {
            return;
        }

        self.reset.set_low();
        Timer::after_millis(1).await;
        self.power_on.set_high();
        Timer::after_millis(1).await;
        self.reset.set_high();

        self.enabled = true;

        self.ports.initialize().await;
        self.ports
            .write(Chip::C2, Bank::A, Reg::Out, |b| *b |= 0b1000_0000)
            .await; // LED initially off
        self.ports
            .write(Chip::C2, Bank::A, Reg::Dir, |b| *b &= 0b0111_1111)
            .await; // LED is output

        for ps in ALL_SIZES {
            if self.ports.read_pin_cached(ps.power_pin()) {
                self.package_size = Some(ps);
                self.set_green_led(true).await;
                break;
            }
        }
    }

    pub async fn disable(&mut self) {
        self.reset.set_low();
        self.power_on.set_low();
        self.enabled = false;
        self.package_size = None;
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub fn package_size(&self) -> Option<PackageSize> {
        if self.is_enabled() {
            self.package_size
        } else {
            None
        }
    }

    pub async fn get_set_pin(&mut self, pin: u8, value: Option<bool>) -> bool {
        let package = self.package_size.unwrap_or(PackageSize::JP1);
        if let Some((chip, bank, bit)) = package.pin2reg(pin) {
            if let Some(value) = value {
                self.ports
                    .write(chip, bank, Reg::Out, |b| {
                        if value {
                            *b |= 1 << bit
                        } else {
                            *b &= !(1 << bit)
                        }
                    })
                    .await;
                self.ports
                    .write(chip, bank, Reg::Pup, |b| *b &= !(1 << bit))
                    .await;
                self.ports
                    .write(chip, bank, Reg::Dir, |b| *b &= !(1 << bit))
                    .await;
            } else {
                self.ports
                    .write(chip, bank, Reg::Pup, |b| *b |= 1 << bit)
                    .await;
                self.ports
                    .write(chip, bank, Reg::Dir, |b| *b |= 1 << bit)
                    .await;
            }
            self.ports.read(chip, bank, Reg::Inp).await & (1 << bit) != 0
        } else {
            false
        }
    }

    pub async fn set_pins(&mut self, bits: WithBits<'_>) {
        self.ports.write_all(Reg::Out, bits).await;
    }

    pub async fn set_green_led(&mut self, state: bool) {
        self.ports
            .write(Chip::C2, Bank::A, Reg::Out, |b| {
                if !state {
                    *b |= 0b_1000_0000
                } else {
                    *b &= 0b_0111_1111
                }
            })
            .await
    }
}

pub struct Voltage {
    adc: Adc<'static, peripherals::ADC1>,
    pin: AnyAdcChannel<peripherals::ADC1>,
}

impl Voltage {
    pub fn new(
        adc: Adc<'static, peripherals::ADC1>,
        pin: impl AdcChannel<peripherals::ADC1>,
    ) -> Self {
        Self {
            adc,
            pin: pin.degrade_adc(),
        }
    }

    pub async fn read(&mut self) -> &'static str {
        let v = self.adc.read(&mut self.pin).await as u32 * 3300 / 2048;
        match v {
            0..500 => "0",
            3000..3600 => "3.3",
            4500..5500 => "5",
            _ => "BAD",
        }
    }
}
