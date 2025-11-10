#![feature(impl_trait_in_assoc_type)]
#![no_std]
#![no_main]

mod chip_read;
mod parser;
mod platform;
mod port_expander;
mod worker;

use panic_halt as _;

use embassy_embedded_hal::shared_bus::asynch::spi::SpiDevice;
use embassy_executor::{Spawner, main};
use embassy_futures::join::join;
use embassy_stm32::{
    Config as DeviceConfig,
    adc::{Adc, InterruptHandler as AdcInterruptHandler, Resolution},
    bind_interrupts,
    gpio::{Level, Output, OutputOpenDrain, Speed},
    mode::Async,
    pac, peripherals,
    spi::{self, Config as SpiConfig, Spi},
    time::mhz,
    usart::{Config as UartConfig, DataBits, Parity, StopBits, UartTx},
    usb::{Driver as UsbDriver, InterruptHandler as UsbInterruptHandler},
};
use embassy_sync::{blocking_mutex::raw::NoopRawMutex, mutex::Mutex};
use embassy_usb::{
    Builder as UsbBuilder, Config as UsbConfig,
    class::cdc_acm::{CdcAcmClass, State as UsbState},
};
use static_cell::StaticCell;
use ws2812_uart::{Ws2812, device as led_device};

use crate::{platform::Platform, port_expander::Ports, worker::main_loop};

bind_interrupts!(struct Irqs {
    USB => UsbInterruptHandler<peripherals::USB>;
    ADC1 => AdcInterruptHandler<peripherals::ADC1>;
});

#[main]
async fn main(_spawner: Spawner) {
    // HSE oscillator 12 MHz, 48 MHz system frequency
    let mut config = DeviceConfig::default();
    {
        use embassy_stm32::rcc::*;
        config.rcc.hsi = false;
        config.rcc.hse = Some(Hse {
            freq: mhz(12),
            mode: HseMode::Bypass,
        });
        config.rcc.pll = Some(Pll {
            src: PllSource::HSE,
            prediv: PllPreDiv::DIV1,
            mul: PllMul::MUL4,
        });
        config.rcc.mux.usart2sw = mux::Usartsw::SYS;
        config.rcc.mux.usbsw = mux::Usbsw::PLL1_P;
        config.rcc.sys = Sysclk::PLL1_P;
        config.rcc.ahb_pre = AHBPrescaler::DIV1;
        config.rcc.apb1_pre = APBPrescaler::DIV1;
    }
    let dev = embassy_stm32::init(config);

    // Reconfigure pins for USB bus
    pac::SYSCFG.cfgr1().modify(|w| w.set_pa11_pa12_rmp(true));

    let power_on = Output::new(dev.PB1, Level::Low, Speed::Low);
    let mut fault = OutputOpenDrain::new(dev.PA3, Level::High, Speed::Low);
    let rst = Output::new(dev.PA1, Level::Low, Speed::Low);

    let led_uart = UartTx::new(dev.USART2, dev.PA2, dev.DMA1_CH4, {
        let mut cfg = UartConfig::default();
        cfg.invert_tx = true;
        cfg.baudrate = 3_750_000;
        cfg.data_bits = DataBits::DataBits8;
        cfg.parity = Parity::ParityNone;
        cfg.stop_bits = StopBits::STOP1;

        cfg
    })
    .unwrap();
    let ws2812: Ws2812<_, led_device::Ws2812> = Ws2812::new(led_uart);

    let spi = Spi::new(
        dev.SPI1,
        dev.PA5,
        dev.PA7,
        dev.PA6,
        dev.DMA1_CH3,
        dev.DMA1_CH2,
        {
            let mut config = SpiConfig::default();
            config.frequency = mhz(10);
            config.bit_order = spi::BitOrder::MsbFirst;
            config.mode = spi::MODE_0;
            config
        },
    );

    static SPI_BUS: StaticCell<Mutex<NoopRawMutex, Spi<Async>>> = StaticCell::new();
    let spi_bus = Mutex::new(spi);
    let spi_bus = SPI_BUS.init(spi_bus);

    let cs = Output::new(dev.PA4, Level::High, Speed::Medium);
    let spidev = SpiDevice::new(spi_bus, cs);

    let usb = UsbDriver::new(dev.USB, Irqs, dev.PA12, dev.PA11);

    let mut config_descriptor = [0; 256];
    let mut bos_descriptor = [0; 256];
    let mut control_buf = [0; 64];

    let mut usb_state = UsbState::new();
    let mut usb_builder = UsbBuilder::new(
        usb,
        {
            let mut config = UsbConfig::new(0x5824, 0x27dd); // obdev.at CDC-ACM
            config.manufacturer = Some("Mainframe");
            config.product = Some("Parallel Programmer");
            config.serial_number = Some("agalakhov@gmail.com");
            config
        },
        &mut config_descriptor,
        &mut bos_descriptor,
        &mut [],
        &mut control_buf,
    );
    let class = CdcAcmClass::new(&mut usb_builder, &mut usb_state, 64);
    let mut usb = usb_builder.build();

    let ports = Ports::new(spidev);

    let mut adc = Adc::new(dev.ADC1, Irqs);
    adc.set_resolution(Resolution::BITS12);

    let mut platform = Platform {
        leds: platform::Leds::new(ws2812),
        pins: platform::Pins::new(power_on, rst, ports),
        voltage: platform::Voltage::new(adc, dev.PA0),
    };

    let (mut tx, mut rx) = class.split();
    join(usb.run(), async {
        loop {
            fault.set_low();
            rx.wait_connection().await;
            fault.set_high();
            let _ = main_loop(&mut tx, &mut rx, &mut platform).await;
        }
    })
    .await;
}
