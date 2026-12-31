//! Try the real Keychron K4's lights, without the window.
//!
//! `cargo run --example keyboard_check` only reads. Add an effect to set the lights, such as
//! `-- solid 00c8ff`, `-- sideways ff0000 12` (the last is the speed, up to 15), `-- cycle` or
//! `-- off`. `-- keys W=ff0000 A=ff0000 "Num 5=00ff00"` lights only those keys. `-- save <folder>`
//! copies the keyboard's memory, and `-- restore <folder>` puts it back.
use anyhow::{Context, Result};
use clickhub::keyboard::{Area, Effect, Keyboard, Look, Usb, place};

fn color(text: &str) -> Result<[u8; 3]> {
    let [_, r, g, b] = u32::from_str_radix(text, 16)?.to_be_bytes();
    Ok([r, g, b])
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut keyboard = Keyboard::new(Box::new(Usb::open()?));
    let file = |folder: &str, area: Area| format!("{folder}/{}.bin", format!("{area:?}").to_lowercase());
    match args.first().map(String::as_str) {
        None => {
            for area in Area::ALL {
                let data = keyboard.read(area)?;
                println!("{area:?}: {} bytes, {} in use", data.len(), data.iter().filter(|b| **b != 0).count());
            }
            Ok(())
        }
        Some("save") => {
            let folder = args.get(1).context("a folder")?;
            std::fs::create_dir_all(folder)?;
            for area in Area::ALL {
                std::fs::write(file(folder, area), keyboard.read(area)?)?;
            }
            Ok(())
        }
        Some("restore") => {
            let folder = args.get(1).context("a folder")?;
            // The information about the device is the one part that cannot be written.
            for area in Area::ALL.into_iter().filter(|a| *a != Area::Info) {
                keyboard.restore(area, &std::fs::read(file(folder, area))?)?;
            }
            Ok(())
        }
        Some("keys") => {
            let mut keys = vec![];
            for arg in &args[1..] {
                let (name, rgb) = arg.rsplit_once('=').context("key=color")?;
                keys.push((place(name).with_context(|| format!("{name} has no light"))?, color(rgb)?));
            }
            keyboard.show(&Look { effect: Effect::PerKey, keys, ..Look::default() })
        }
        Some(wanted) => {
            let same = |e: &Effect| format!("{e:?}").eq_ignore_ascii_case(wanted);
            let effect = Effect::ALL.into_iter().find(same).with_context(|| format!("one of {:?}", Effect::ALL))?;
            let mut look = Look { effect, colorful: args.len() < 2, ..Look::default() };
            if let Some(rgb) = args.get(1) {
                look.color = color(rgb)?;
            }
            if let Some(speed) = args.get(2) {
                look.speed = speed.parse()?;
            }
            keyboard.show(&look)
        }
    }
}
