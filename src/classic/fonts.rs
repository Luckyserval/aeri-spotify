//! The faces the skin's playlist and MilkDrop's captions are drawn with: both draw their own
//! letters, a pixel at a time, rather than egui's.

use std::path::PathBuf;

const INTER: &[u8] = include_bytes!("../../assets/fonts/Inter-Regular.ttf");
/// For what MilkDrop's captions stress.
#[cfg(windows)]
pub const BOLD: &[u8] = include_bytes!("../../assets/fonts/Inter-SemiBold.ttf");

/// Windows' faces for what Inter lacks: Arabic and Hebrew, symbols, emoji, Japanese, Chinese,
/// Korean, Thai and India's scripts.
const SYSTEM: [&str; 10] = ["segoeui.ttf", "seguisym.ttf", "seguiemj.ttf", "YuGothR.ttc", "msgothic.ttc", "msyh.ttc", "msjh.ttc", "malgun.ttf", "LeelawUI.ttf", "Nirmala.ttc"];

/// The faces in the order they're asked for a letter. `classic`: Arial first, which Winamp's
/// playlist was drawn in. They're mapped, not read, and stay so for the app's life.
pub fn faces(classic: bool) -> Vec<(&'static [u8], u32)> {
    let mut faces: Vec<(&'static [u8], u32)> = Vec::new();
    if classic && let Some(arial) = installed("arial.ttf") {
        faces.push((arial, 0));
    }
    faces.push((INTER, 0));
    faces.extend(SYSTEM.iter().filter_map(|name| installed(name)).map(|bytes| (bytes, 0)));
    faces
}

fn installed(name: &str) -> Option<&'static [u8]> {
    let path = PathBuf::from(std::env::var_os("SystemRoot")?).join("Fonts").join(name);
    let file = std::fs::File::open(path).ok()?;
    // SAFETY: an installed font, which Windows keeps open and doesn't let change under it.
    let map = unsafe { memmap2::Mmap::map(&file) }.ok()?;
    Some(&*Box::leak(Box::new(map)))
}
