//! The icons of other programs, read from their files.

use crate::desktop::{self, wide};
use crate::store::Store;
use crate::apps;
use image::RgbaImage;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits, HBITMAP, ReleaseDC,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO, LR_DEFAULTCOLOR, PrivateExtractIconsW};

/// Enough for every place an icon is shown at, also on a sharp display.
const SIZE: i32 = 64;

/// The icon of the program at `path`.
pub fn of_file(path: &Path) -> Option<RgbaImage> {
    from_program(path).or_else(|| from_package(path))
}

/// The icon of an app that has a profile, by its file name. It is kept in ClickHub's folder, as the
/// program itself can move with an update.
///
/// `search` is whether to look for the program on this PC if the icon is not kept yet.
pub fn of_app(exe: &str, search: bool, store: &Store) -> Option<RgbaImage> {
    let kept = store.icon_file(exe);
    if let Some(icon) = read_png(&kept) {
        return Some(icon);
    }
    if !search {
        return None;
    }
    let open = desktop::open_programs().into_iter().find(|p| p.exe == exe).map(|p| p.path);
    let path = open.or_else(|| apps::in_start_menu().into_iter().map(|(_, p)| p).find(|p| desktop::exe_name(p) == exe))?;
    let icon = of_file(&path)?;
    keep(&icon, exe, store);
    Some(icon)
}

pub fn keep(icon: &RgbaImage, exe: &str, store: &Store) {
    let file = store.icon_file(exe);
    // Without it there is a letter instead, which is not worth a message.
    let _ = file.parent().map(std::fs::create_dir_all);
    let _ = icon.save_with_format(file, image::ImageFormat::Png);
}

fn read_png(path: &Path) -> Option<RgbaImage> {
    let image = image::load_from_memory_with_format(&std::fs::read(path).ok()?, image::ImageFormat::Png).ok()?;
    Some(image.into_rgba8())
}

fn from_program(path: &Path) -> Option<RgbaImage> {
    let mut name = wide(path.to_str()?);
    if name.len() > 260 {
        return None;
    }
    name.resize(260, 0);
    let (mut icon, mut id): (HICON, u32) = (null_mut(), 0);
    // SAFETY: the name fills the buffer this wants, and there is room for one icon.
    let found = unsafe { PrivateExtractIconsW(name.as_ptr(), 0, SIZE, SIZE, &mut icon, &mut id, 1, LR_DEFAULTCOLOR) };
    if found == 0 || found == u32::MAX || icon.is_null() {
        return None;
    }
    // SAFETY: the icon is ours, and so are the two bitmaps that it is made of.
    unsafe {
        let mut parts: ICONINFO = std::mem::zeroed();
        let known = GetIconInfo(icon, &mut parts) != 0;
        let color = pixels(parts.hbmColor);
        let mask = pixels(parts.hbmMask);
        if known {
            DeleteObject(parts.hbmColor);
            DeleteObject(parts.hbmMask);
        }
        DestroyIcon(icon);
        let (mut color, mask) = (color?, mask?);
        if color.pixels().all(|p| p.0[3] == 0) {
            // An old icon, where the mask says what is see-through.
            for (to, from) in color.pixels_mut().zip(mask.pixels()) {
                to.0[3] = if from.0[0] == 0 { 255 } else { 0 };
            }
        }
        color.pixels().any(|p| p.0[3] > 0).then_some(color)
    }
}

/// # Safety
/// `bitmap` is null or a bitmap.
unsafe fn pixels(bitmap: HBITMAP) -> Option<RgbaImage> {
    if bitmap.is_null() {
        return None;
    }
    let mut data = vec![0u8; (SIZE * SIZE * 4) as usize];
    // SAFETY: the header describes `data` exactly. The height is negative for top to bottom.
    let lines = unsafe {
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: SIZE,
            biHeight: -SIZE,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..std::mem::zeroed()
        };
        let screen = GetDC(null_mut());
        let lines = GetDIBits(screen, bitmap, 0, SIZE as u32, data.as_mut_ptr().cast(), &mut info, DIB_RGB_COLORS);
        ReleaseDC(null_mut(), screen);
        lines
    };
    if lines != SIZE {
        return None;
    }
    data.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p.swap(0, 2));
    RgbaImage::from_raw(SIZE as u32, SIZE as u32, data)
}

/// Apps from the Store have their icon in a picture next to the program.
fn from_package(program: &Path) -> Option<RgbaImage> {
    let folder = program.ancestors().skip(1).take(4).find(|f| f.join("AppxManifest.xml").is_file())?;
    let logo = folder.join(logo_in(&std::fs::read_to_string(folder.join("AppxManifest.xml")).ok()?)?);
    // The name in the manifest stands for a family: Logo.scale-200.png, Logo.targetsize-48.png, …
    let stem = format!("{}.", logo.file_stem()?.to_str()?.to_lowercase());
    let files = std::fs::read_dir(logo.parent()?).ok()?.flatten().map(|f| f.path());
    let names = files.filter_map(|f| Some((f.file_name()?.to_str()?.to_lowercase(), f)));
    let family = names.filter(|(name, _)| name.starts_with(&stem) && name.ends_with(".png"));
    let (_, best) = family.max_by_key(|(name, _)| fitness(name))?;
    read_png(&best)
}

fn logo_in(manifest: &str) -> Option<PathBuf> {
    let (_, rest) = manifest.split_once("Square44x44Logo=\"")?;
    Some(rest.split_once('"')?.0.into())
}

/// How well a picture of a Store app does as an icon here.
fn fitness(name: &str) -> i32 {
    let number = |after: &str| {
        let (_, rest) = name.split_once(after)?;
        rest.split(|c: char| !c.is_ascii_digit()).next()?.parse::<i32>().ok()
    };
    let size = number("targetsize-").or_else(|| number("scale-").map(|s| 44 * s / 100)).unwrap_or(44);
    // Shrinking looks better than stretching.
    let size = if size >= SIZE { SIZE - (size - SIZE) / 8 } else { size };
    let odd = ["contrast", "lightunplated"].iter().any(|w| name.contains(w));
    // Those have no coloured plate around them.
    let bare = name.contains("altform-unplated");
    size + if bare { 40 } else { 0 } - if odd { 1000 } else { 0 }
}

/// The icon in another size, blue first as GPUI wants it.
pub fn resized(icon: &RgbaImage, size: u32) -> RgbaImage {
    let (w, h) = icon.dimensions();
    let step = w.max(h) as f32 / size as f32;
    // Icons that are not square stay in the middle.
    let (left, top) = ((w as f32 - step * size as f32) / 2.0, (h as f32 - step * size as f32) / 2.0);
    // The parts of the source's pixels, and how much of each, that end up in one new pixel.
    let covered = |from: f32, count: u32| {
        let to = from + step;
        (from.max(0.0) as u32..count.min(to.max(0.0).ceil() as u32))
            .map(move |i| (i, (to.min(i as f32 + 1.0) - from.max(i as f32)).max(0.0)))
    };
    RgbaImage::from_fn(size, size, |x, y| {
        let mut sum = [0.0f32; 4];
        for (sy, high) in covered(top + y as f32 * step, h) {
            for (sx, wide) in covered(left + x as f32 * step, w) {
                let [r, g, b, a] = icon.get_pixel(sx, sy).0.map(f32::from);
                let share = high * wide;
                // See-through pixels have no say in the colour.
                for (to, from) in sum.iter_mut().zip([b * a, g * a, r * a, a]) {
                    *to += from * share;
                }
            }
        }
        let [b, g, r, a] = sum;
        let color = |c: f32| if a > 0.0 { (c / a).round() as u8 } else { 0 };
        image::Rgba([color(b), color(g), color(r), (a / (step * step)).round().min(255.0) as u8])
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_have_icons() {
        let windows = PathBuf::from(std::env::var_os("WINDIR").unwrap());
        let icon = of_file(&windows.join("explorer.exe")).expect("an icon");
        assert_eq!(icon.dimensions(), (64, 64));
        assert!(icon.pixels().any(|p| p.0[3] == 255) && icon.pixels().any(|p| p.0[3] == 0));
        assert!(of_file(Path::new(r"C:\nowhere\game.exe")).is_none());
    }

    #[test]
    fn store_apps_use_their_best_picture() {
        let manifest = r#"<uap:VisualElements Square150x150Logo="A\Big.png" Square44x44Logo="A\Small.png">"#;
        assert_eq!(logo_in(manifest), Some(PathBuf::from(r"A\Small.png")));
        let names = [
            "small.png", "small.scale-100.png", "small.targetsize-16_altform-unplated.png",
            "small.targetsize-64_altform-unplated.png", "small.targetsize-256_altform-unplated.png",
            "small.targetsize-64_altform-lightunplated.png", "small.targetsize-64_contrast-black.png",
        ];
        let best = names.iter().max_by_key(|n| fitness(n)).unwrap();
        assert_eq!(*best, "small.targetsize-64_altform-unplated.png");
    }

    #[test]
    fn resizing_keeps_colours_clean() {
        // The left half is red, the right half is see-through green.
        let icon = RgbaImage::from_fn(64, 64, |x, _| image::Rgba(if x < 32 { [255, 0, 0, 255] } else { [0, 255, 0, 0] }));
        let small = resized(&icon, 21);
        assert_eq!(small.get_pixel(0, 10).0, [0, 0, 255, 255]);
        assert_eq!(small.get_pixel(20, 10).0[3], 0);
        let edge = small.get_pixel(10, 10).0;
        assert!(edge[..3] == [0, 0, 255] && (100..156).contains(&edge[3]), "{edge:?}");
        // Bigger works too, and a wide one keeps its shape.
        assert_eq!(resized(&icon, 90).get_pixel(5, 5).0, [0, 0, 255, 255]);
        let wide = resized(&RgbaImage::from_pixel(64, 32, image::Rgba([9, 9, 9, 255])), 32);
        assert_eq!((wide.get_pixel(16, 2).0[3], wide.get_pixel(16, 16).0[3]), (0, 255));
    }

    #[test]
    #[ignore = "a look at the icons of this PC: writes them to CLICKHUB_ICONS"]
    fn icons_of_this_pc() {
        let folder = PathBuf::from(std::env::var_os("CLICKHUB_ICONS").expect("a folder"));
        let open = desktop::open_programs().into_iter().map(|p| (p.name, p.path));
        for (name, path) in open.chain(apps::in_start_menu()) {
            match of_file(&path) {
                Some(icon) => icon.save(folder.join(format!("{}.png", desktop::exe_name(&path)))).unwrap(),
                None => println!("no icon: {name} {}", path.display()),
            }
        }
    }
}
