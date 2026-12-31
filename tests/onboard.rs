//! Codec and flash-writing tests against a real G502 HERO dump, using a fake mouse.
mod common;

use clickhub::macros::{Macro, Repeat, Step};
use clickhub::onboard::*;
use common::{FakeMouse, dump, rom};

fn key(usage: u8, down: bool) -> Step {
    Step::Key { usage, down }
}

#[test]
fn reads_the_real_configuration() {
    let loaded = decode(&dump(), &rom());
    let slot = &loaded.config.slots[1];
    assert_eq!(slot.display_name(1), "Default");
    assert_eq!(slot.dpi, [1200, 2400, 3200]);
    assert_eq!((slot.default_dpi, slot.shift_dpi, slot.interval_ms), (2, 0, 1));
    let names: Vec<String> = slot.buttons[0].iter().map(Binding::describe).collect();
    assert_eq!(
        names,
        ["Left click", "Right click", "Middle click", "Macro", "Macro", "Middle click", "Win + D",
         "Back", "Profile cycle", "Macro", "Enter"]
    );
    assert_eq!(slot.lights[0].effect, Effect::Cycle);
    assert_eq!((slot.lights[0].period_ms, slot.lights[0].brightness), (8000, 100));
    assert_eq!(loaded.config.slots[3].lights[1].color, [0xff, 0xdc, 0x00]);
    // The three macro buttons point at blank flash; the real macros are orphaned next to it.
    assert!(loaded.config.macros.values().all(Macro::is_empty));
    let orphans: Vec<String> = loaded.orphans.iter().map(Macro::describe).collect();
    assert_eq!(orphans, ["Ctrl + Tab", "Shift", "Ctrl + W"]);
}

#[test]
fn unchanged_config_is_byte_identical() {
    let dump = dump();
    let loaded = decode(&dump, &rom());
    assert_eq!(encode(&loaded.config, &dump).unwrap(), dump);
}

#[test]
fn edits_round_trip_and_touch_only_their_slot() {
    let dump = dump();
    let mut config = decode(&dump, &rom()).config;
    let slot = &mut config.slots[4];
    slot.name = "Gaming ✓".into();
    slot.dpi = vec![400, 800, 1600, 3200, 25600];
    slot.default_dpi = 2;
    slot.shift_dpi = 0;
    slot.interval_ms = 2;
    slot.buttons[0][3] = Binding::Key { mods: 0x03, usage: 0x17 };
    slot.buttons[0][4] = Binding::Media(0x00e9);
    slot.buttons[1][8] = Binding::Function(FN_G_SHIFT);
    slot.buttons[0][10] = Binding::Disabled;
    slot.lights[0] =
        Light { effect: Effect::Breathing, color: [1, 2, 3], period_ms: 4500, brightness: 60 };
    slot.lights[1].effect = Effect::Off;

    let out = encode(&config, &dump).unwrap();
    let changed: Vec<usize> = (0..SECTORS).filter(|&i| out.sectors[i] != dump.sectors[i]).collect();
    assert_eq!(changed, [5]);
    let back = decode(&out, &rom()).config;
    let (a, b) = (&back.slots[4], &config.slots[4]);
    assert_eq!((&a.name, &a.dpi, a.interval_ms), (&b.name, &b.dpi, b.interval_ms));
    assert_eq!((a.default_dpi, a.shift_dpi), (2, 0));
    assert_eq!(a.buttons, b.buttons);
    assert_eq!(a.lights[0], b.lights[0]);
    assert_eq!(a.lights[1].effect, Effect::Off);
    // On the mouse itself the logo comes first, then the primary zone.
    assert_eq!(out.sectors[5][208], 0x00);
    assert_eq!(out.sectors[5][219..223], [0x0a, 1, 2, 3]);
}

#[test]
fn recovered_macro_moves_to_a_checksummed_sector_then_stays_put() {
    let dump = dump();
    let loaded = decode(&dump, &rom());
    let mut config = loaded.config;
    config.macros.insert(100, loaded.orphans[0].clone());
    config.slots[1].buttons[0][3] = Binding::Macro(100);
    let out = encode(&config, &dump).unwrap();
    assert!(is_sealed(&out.sectors[6]));
    let mut back = decode(&out, &rom()).config;
    let Binding::Macro(id) = back.slots[1].buttons[0][3] else { panic!() };
    assert_eq!(back.macros[&id].describe(), "Ctrl + Tab");
    // Binding it to another button now only rewrites that slot.
    back.slots[2].buttons[0][3] = Binding::Macro(id);
    let again = encode(&back, &out).unwrap();
    let changed: Vec<usize> = (0..SECTORS).filter(|&i| again.sectors[i] != out.sectors[i]).collect();
    assert_eq!(changed, [3]);
}

#[test]
fn new_macros_are_packed_and_survive() {
    let dump = dump();
    let mut config = decode(&dump, &rom()).config;
    // Ten macros of ~200 bytes: one per sector, plus small ones sharing the gaps.
    for id in 100..110u32 {
        let mut steps = vec![Step::Delay(id as u16)];
        for _ in 0..32 {
            steps.extend([key(4, true), key(4, false)]);
        }
        config.macros.insert(id, Macro { steps, repeat: Repeat::WhileHeld });
        config.slots[0].buttons[1][id as usize - 100] = Binding::Macro(id);
    }
    let click = Macro {
        steps: vec![
            key(0xe1, true),
            Step::Mouse { buttons: 1, down: true },
            Step::WaitRelease,
            Step::Mouse { buttons: 1, down: false },
            key(0xe1, false),
            Step::Media { usage: 0xe9, down: true },
            Step::Media { usage: 0xe9, down: false },
        ],
        repeat: Repeat::Once,
    };
    config.macros.insert(200, click.clone());
    config.slots[2].buttons[0][5] = Binding::Macro(200);

    let out = encode(&config, &dump).unwrap();
    let back = decode(&out, &rom()).config;
    let get = |slot: usize, layer: usize, b: usize| match back.slots[slot].buttons[layer][b] {
        Binding::Macro(id) => back.macros[&id].clone(),
        ref other => panic!("{other:?}"),
    };
    for i in 0..10 {
        assert_eq!(get(0, 1, i), config.macros[&(100 + i as u32)]);
    }
    assert_eq!(get(2, 0, 5), click);
    // Untouched (blank) macro buttons still work out to blank macros after the repack.
    assert!(get(1, 0, 3).is_empty());

    // An eleventh long macro cannot fit.
    config.macros.insert(300, Macro { steps: vec![Step::Delay(9); 70], repeat: Repeat::Once });
    config.slots[0].buttons[1][10] = Binding::Macro(300);
    assert!(encode(&config, &dump).unwrap_err().to_string().contains("do not fit"));
}

#[test]
fn undecodable_macros_are_never_overwritten() {
    let mut dump = dump();
    dump.sectors[7][..6].copy_from_slice(&[0x60, 0, 8, 0, 0, 0xff]);
    let mut config = decode(&dump, &rom()).config;
    config.slots[0].buttons[0][3] = Binding::Raw([0, 7, 0, 0]);
    config.macros.insert(50, Macro { steps: vec![key(9, true), key(9, false)], repeat: Repeat::Once });
    config.slots[0].buttons[0][4] = Binding::Macro(50);
    let out = encode(&config, &dump).unwrap();
    assert_eq!(out.sectors[6..8], dump.sectors[6..8]);
    assert_ne!(out.sectors[8], dump.sectors[8]);
}

#[test]
fn refuses_unsafe_configs() {
    let dump = dump();
    let mut config = decode(&dump, &rom()).config;
    config.slots[2].buttons[0][0] = Binding::Disabled;
    assert!(encode(&config, &dump).unwrap_err().to_string().contains("Left click"));
    let mut config = decode(&dump, &rom()).config;
    config.slots.iter_mut().for_each(|s| s.enabled = false);
    assert!(encode(&config, &dump).is_err());
}

#[test]
fn corrupt_flash_falls_back_to_factory() {
    let mut dump = dump();
    dump.sectors[0][5] ^= 1;
    dump.sectors[2][40] ^= 1;
    let config = decode(&dump, &rom()).config;
    assert_eq!(config.slots[1].dpi, [1200, 2400, 3200, 6400]);
    assert_eq!(config.slots.iter().map(|s| s.enabled).collect::<Vec<_>>(), [true, false, false, false, false]);
    let fixed = encode(&config, &dump).unwrap();
    assert_eq!(decode(&fixed, &rom()).config.slots[1].dpi, [1200, 2400, 3200, 6400]);
}

#[test]
fn writes_through_the_protocol_and_verifies() {
    let fake = FakeMouse::new();
    let mut mouse = Mouse::new(Box::new(fake.clone())).unwrap();
    assert_eq!(mouse.status().unwrap(), Status { onboard: false, active_slot: None, dpi: 2400 });
    let before = mouse.dump().unwrap();
    assert_eq!(before, dump());
    let mut config = decode(&before, &rom()).config;
    config.slots[0].dpi[0] = 1000;
    let after = encode(&config, &before).unwrap();
    assert_eq!(mouse.write_changes(&before, &after).unwrap(), 1);
    assert_eq!(mouse.dump().unwrap(), after);
    mouse.activate(3).unwrap();
    assert_eq!(mouse.status().unwrap(), Status { onboard: true, active_slot: Some(3), dpi: 2400 });

    // Restoring a backup rewrites sectors that never had a checksum.
    mouse.write_sector(6, &before.sectors[6]).unwrap();

    fake.state.lock().unwrap().drop_writes = true;
    assert!(mouse.write_sector(15, &vec![7; SECTOR_SIZE]).is_err());
}
