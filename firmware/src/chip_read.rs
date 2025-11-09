use core::mem::replace;
use embassy_usb_driver::EndpointError;
use heapless::{String, Vec, format};
use smart_leds::{RGB, colors};

use pin_table::PackageSize;

use crate::{
    platform::{BitReorder, Leds, Pins},
    worker::UsbPrint,
};

#[derive(Debug, Default, Clone)]
pub struct Pinout {
    pub size: PackageSize,
    pub a: Vec<u8, 24>,
    pub d: Vec<u8, 24>,
    pub ones: Vec<u8, 24>,
    pub zeroes: Vec<u8, 24>,
}

pub async fn chip_read(
    chip: &Pinout,
    pins: &mut Pins,
    leds: &mut Leds,
    usb: &mut impl UsbPrint,
) -> Result<(), EndpointError> {
    if pins.package_size() != Some(chip.size) {
        usb.write(format!("WRONG SIZE\r\n").unwrap()).await?;
        return Ok(());
    }

    for led in 0..7 {
        leds.set_color(led, colors::BLACK).await
    }

    // Set data pins as inputs.
    for pin in &chip.d {
        pins.get_set_pin(*pin, None).await;
    }

    // Set address pins as outputs.
    for pin in &chip.a {
        pins.get_set_pin(*pin, Some(false)).await;
    }

    // Set constant value pins.
    for pin in &chip.ones {
        pins.get_set_pin(*pin, Some(true)).await;
    }
    for pin in &chip.zeroes {
        pins.get_set_pin(*pin, Some(false)).await;
    }

    let (addr_order, data_order) = if let (Some(aord), Some(dord)) = (
        BitReorder::new(&chip.size, &chip.a),
        BitReorder::new(&chip.size, &chip.d),
    ) {
        (aord, dord)
    } else {
        usb.write(format!("WRONG PINOUT").unwrap()).await?;
        return Ok(());
    };

    let mut buf: String<64> = String::new();
    let mut progress = 1;
    let mut i = 0;

    let max = match chip.d.len() {
        0..8 => 16,
        8..16 => 8,
        16..32 => 4,
        _ => unreachable!(),
    };

    let num_bytes = 1u32 << chip.a.len();
    for addr in 0..num_bytes {
        let p = addr * 32 / num_bytes;
        if p != progress {
            progress = p;
            leds.set_color(
                8 - p / (32 / 8),
                RGB::new(0, 0, ((p % (32 / 8)) as u8 + 1) * 2),
            )
            .await;
        }

        pins.set_pins(addr_order.with(addr)).await;
        let d = pins.get_pins(&data_order).await;

        if i == 0 {
            let a = addr as usize;
            let s: String<6> = format!("{a:06x}").unwrap();
            buf.push_str(&s).unwrap();
        }

        let s: String<8> = match chip.d.len() {
            0..9 => format!(" {d:02X}"),
            9..17 => format!(" {d:04X}"),
            17..24 => format!(" {d:06X}"),
            _ => unreachable!(),
        }
        .unwrap();
        buf.push_str(&s).unwrap();

        i += 1;

        if i == max || addr == num_bytes - 1 {
            i = 0;
            buf.push_str("\r\n").unwrap();
            usb.write(replace(&mut buf, String::new())).await?;
        }
    }
    usb.write(format!("{num_bytes:06x} $\r\n").unwrap()).await?;

    for led in 1..=8 {
        leds.set_color(led, RGB::new(0, 8, 0)).await
    }

    // Reset constant value pins.
    for pin in chip.zeroes.iter().rev() {
        pins.get_set_pin(*pin, None).await;
    }
    for pin in chip.ones.iter().rev() {
        pins.get_set_pin(*pin, None).await;
    }

    Ok(())
}
