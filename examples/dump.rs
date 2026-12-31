//! Read-only: save the mouse's flash to a JSON file. `cargo run --example dump -- out.json`
use clickhub::{hidpp::UsbTransport, onboard::Mouse};

fn main() -> anyhow::Result<()> {
    let path = std::env::args().nth(1).unwrap_or_else(|| "dump.json".into());
    let mut mouse = Mouse::new(Box::new(UsbTransport::open()?))?;
    let started = std::time::Instant::now();
    let dump = mouse.dump()?;
    println!("{:?}, read in {:?}", mouse.status()?, started.elapsed());
    std::fs::write(&path, serde_json::to_string(&dump)?)?;
    std::fs::write(format!("{path}.rom"), serde_json::to_string(&mouse.factory_profile()?)?)?;
    Ok(())
}
