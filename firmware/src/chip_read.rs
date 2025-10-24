use embassy_usb_driver::EndpointError;
use heapless::{String, format};

use pin_table::pinout::Pinout;

use crate::{
    platform::{BitReorder, Pins},
    worker::UsbPrint,
};

pub async fn chip_read(
    chip: &Pinout,
    pins: &mut Pins,
    usb: &mut impl UsbPrint,
) -> Result<(), EndpointError> {
    if pins.package_size() != Some(chip.pins) {
        usb.write(format!("WRONG SIZE\r\n").unwrap()).await?;
        return Ok(());
    }

    // Set data pins as inputs.
    for pin in chip.d {
        pins.get_set_pin(*pin, None).await;
    }

    // Set constant value pins.
    for pin in chip.ones {
        pins.get_set_pin(*pin, Some(true)).await;
    }
    for pin in chip.cs {
        pins.get_set_pin(*pin, Some(false)).await;
    }

    // Set address pins as outputs.
    for pin in chip.a {
        pins.get_set_pin(*pin, Some(false)).await;
    }

    let (addr_order, data_order) = if let (Some(aord), Some(dord)) = (
        BitReorder::new(&chip.pins, chip.a),
        BitReorder::new(&chip.pins, chip.d),
    ) {
        (aord, dord)
    } else {
        usb.write(format!("WRONG PINOUT").unwrap()).await?;
        return Ok(());
    };

    let mut buf = [0u8; 16];

    let num_bytes = 1u32 << chip.a.len();
    for addr in 0..num_bytes {
        pins.set_pins(addr_order.with(addr)).await;
        let d = pins.get_pins(&data_order).await as u8; // TODO 16-bit

        let i = addr as usize % buf.len();
        buf[i] = d;
        if i == buf.len() - 1 {
            let a = addr as usize - (buf.len() - 1);
            let mut s: String<64> = format!("{a:06x}").unwrap();
            for b in buf {
                let c: String<4> = format!(" {b:02X}").unwrap();
                s.push_str(&c).unwrap();
            }
            s.push_str("\r\n").unwrap();
            usb.write(s).await?;
        }
    }
    usb.write(format!("{num_bytes:06x} $\r\n").unwrap()).await?;

    Ok(())
}
