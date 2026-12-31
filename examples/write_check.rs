//! Prove that flash writes work on the connected mouse without touching any setting.
//! Uses macro sector 15, only if it is blank and unused, and puts it back afterwards.
use anyhow::ensure;
use clickhub::{hidpp::UsbTransport, onboard::*};

fn main() -> anyhow::Result<()> {
    const SCRATCH: u16 = 15;
    let mut mouse = Mouse::new(Box::new(UsbTransport::open()?))?;
    // `--blank` clears the sector first, in case an earlier run was interrupted.
    if std::env::args().any(|a| a == "--blank") {
        mouse.write_sector(SCRATCH, &vec![0; SECTOR_SIZE])?;
    }
    let before = mouse.dump()?;
    let original = before.sectors[SCRATCH as usize].clone();
    let blank = |v: u8| original.iter().all(|b| *b == v);
    ensure!(blank(0) || blank(0xff), "sector {SCRATCH} is in use; not testing");
    let used = (1..=SLOTS).any(|s| {
        before.sectors[s][32..160].chunks(4).any(|b| b[0] == 0 && b[1] as u16 == SCRATCH)
    });
    ensure!(!used, "a button points at sector {SCRATCH}; not testing");

    let mut pattern: Vec<u8> =
        (0..SECTOR_SIZE).map(|i| (i as u8).wrapping_mul(37) ^ 0x5a).collect();
    seal(&mut pattern);
    let started = std::time::Instant::now();
    let wrote = mouse.write_sector(SCRATCH, &pattern);
    println!("write + verify: {wrote:?} in {:?}", started.elapsed());
    let restored = mouse.write_sector(SCRATCH, &original);
    println!("restore: {restored:?}");
    ensure!(mouse.dump()? == before, "flash differs from before the test");
    println!("flash identical to before, {:?}", mouse.status()?);
    wrote.and(restored)
}
