//! Try the PC's real lights and temperatures, without the window.
//!
//! `cargo run --example pc_check` only reads. Add an effect to set every light, such as
//! `-- solid 00c8ff`, `-- flash ff0000 2` or `-- rainbow`, or `release` to leave the fans to
//! another program.
use clickhub::pc::{Effect, Hardware, Lamp, Part, Real};

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut pc = Real::default();
    println!("Gigabyte Control Center is running: {}", pc.rival());
    println!("Graphics card: {:?} degrees", pc.card_degrees());
    for _ in 0..if args.is_empty() { 12 } else { 0 } {
        let processor = pc.processor();
        println!("Processor: {processor:?}");
        if processor != clickhub::pc::Processor::Unknown {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    let Some(wanted) = args.first() else { return Ok(()) };
    if wanted == "release" {
        return pc.release_fans();
    }
    let same = |e: &Effect| e.name().replace(' ', "").eq_ignore_ascii_case(wanted);
    let mut lamp = Lamp { effect: Effect::ALL.into_iter().find(same).expect("an effect"), ..Lamp::default() };
    if let Some(color) = args.get(1) {
        let [_, r, g, b] = u32::from_str_radix(color, 16)?.to_be_bytes();
        lamp.color = [r, g, b];
    }
    if let Some(seconds) = args.get(2) {
        lamp.seconds = seconds.parse()?;
    }
    println!("Fans: {:?}", pc.show(&[(Part::Fans, lamp)]));
    println!("Card: {:?}", pc.show(&[(Part::Logo, lamp), (Part::CardFans, lamp)]));
    Ok(())
}
