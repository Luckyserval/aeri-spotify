//! What Soloist plays, for the pictures that follow the sound: Windows gives a program what
//! another one plays (Windows 10 2004 on). Only listened to; what's heard never changes.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
use std::time::Duration;

/// Soloist's process, or 0 while it isn't running.
static CHILD: AtomicU32 = AtomicU32::new(0);
/// The volume Soloist was last given, which the tap takes back out.
static VOLUME: AtomicU8 = AtomicU8::new(100);
static PLAYING: AtomicBool = AtomicBool::new(false);
static RUNNING: AtomicBool = AtomicBool::new(false);

unsafe extern "C" {
    fn aeri_soloist_audio(
        pid: u32,
        context: *mut c_void,
        control: extern "C" fn(*mut c_void) -> u32,
        process: extern "C" fn(*mut c_void, *mut f32, usize, u32),
        event: extern "C" fn(*mut c_void, u32),
    ) -> i32;
}

/// Soloist started with this process id, or ended (0).
pub fn set_child(pid: u32) {
    CHILD.store(pid, Ordering::Release);
}

pub fn set_playing(playing: bool, volume: u8) {
    VOLUME.store(volume, Ordering::Relaxed);
    PLAYING.store(playing, Ordering::Release);
}

/// Soloist's sound is wanted and there's some to be had.
fn wanted() -> bool {
    super::listening() && super::spotify() && CHILD.load(Ordering::Acquire) != 0
}

/// Every frame: start listening once it's wanted. It ends on its own when it no longer is.
pub fn sync() {
    if !wanted() || RUNNING.swap(true, Ordering::AcqRel) {
        return;
    }
    let started = std::thread::Builder::new().name("soloist-loopback".into()).spawn(|| {
        while wanted() {
            let mut pid = CHILD.load(Ordering::Acquire);
            // SAFETY: `pid` outlives the call, which is over before any callback could follow.
            let code = unsafe { aeri_soloist_audio(pid, (&raw mut pid).cast(), control, process, event) };
            super::tap().clear();
            if code != 0 && wanted() {
                log::warn!("classic: couldn't listen to Soloist for the display ({code:#x})");
                // The bars stay flat meanwhile; the music isn't touched.
                std::thread::sleep(Duration::from_secs(20));
            }
        }
        RUNNING.store(false, Ordering::Release);
    });
    if let Err(e) = started {
        log::warn!("classic: no thread to listen to Soloist: {e}");
        RUNNING.store(false, Ordering::Release);
    }
}

/// Bit 0: stop. Bit 1: playing.
extern "C" fn control(context: *mut c_void) -> u32 {
    // SAFETY: `sync`'s `pid`, alive for the whole call.
    let pid = unsafe { *context.cast::<u32>() };
    let stop = !wanted() || CHILD.load(Ordering::Acquire) != pid;
    u32::from(stop) | (u32::from(PLAYING.load(Ordering::Acquire)) << 1)
}

extern "C" fn process(_: *mut c_void, data: *mut f32, count: usize, _rate: u32) {
    // SAFETY: the buffer is ours for this call.
    let samples = unsafe { std::slice::from_raw_parts(data, count) };
    let gain = soloist_gain(VOLUME.load(Ordering::Relaxed));
    super::tap().push(samples, if gain > 0.0 { 1.0 / gain } else { 0.0 });
}

extern "C" fn event(_: *mut c_void, event: u32) {
    match event {
        1 => log::info!("classic: listening to Soloist for the display"),
        2 => super::tap().clear(),
        _ => {}
    }
}

/// The gain Soloist applies at a volume: 0.5 dB per percent down to 10 %, then a straight
/// fade to silence.
fn soloist_gain(volume: u8) -> f32 {
    let volume = f32::from(volume.min(100));
    if volume >= 10.0 { 10f32.powf((volume - 100.0) / 40.0) } else { volume / 10.0 * 10f32.powf(-90.0 / 40.0) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_volume_curve_is_soloists() {
        for (volume, db) in [(100, 0.0), (72, -14.0), (40, -30.0), (10, -45.0), (5, -51.02), (1, -65.0)] {
            let is = 20.0 * soloist_gain(volume).log10();
            assert!((is - db).abs() < 0.05, "{volume}%: {is} dB");
        }
        assert_eq!(soloist_gain(0), 0.0);
    }

    /// Listens to a real program: another process plays a tone too faint to hear.
    #[test]
    #[ignore = "needs a sound device"]
    fn another_programs_sound_reaches_the_tap() {
        use std::os::windows::process::CommandExt;
        let wav = std::env::temp_dir().join(format!("aeri-loopback-{}.wav", std::process::id()));
        let samples: Vec<u8> = (0..48_000 * 5).flat_map(|i| (((i as f32 * 0.06).sin() * 60.0) as i16).to_le_bytes()).collect();
        let mut bytes = b"RIFF".to_vec();
        bytes.extend((36 + samples.len() as u32).to_le_bytes());
        bytes.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        bytes.extend(48_000u32.to_le_bytes());
        bytes.extend(96_000u32.to_le_bytes());
        bytes.extend(b"\x02\0\x10\0data");
        bytes.extend((samples.len() as u32).to_le_bytes());
        bytes.extend(samples);
        std::fs::write(&wav, bytes).unwrap();
        let mut player = std::process::Command::new("powershell")
            .args(["-NoProfile", "-Command", &format!("(New-Object Media.SoundPlayer '{}').PlaySync()", wav.display())])
            .creation_flags(0x0800_0000)
            .spawn()
            .unwrap();
        set_child(player.id());
        set_playing(true, 100);
        super::super::set_spotify(true);
        super::super::listen(true);
        sync();
        let heard = (0..60).any(|_| {
            std::thread::sleep(Duration::from_millis(100));
            super::super::tap().window(512, 0).iter().any(|s| s.abs() > 0.0005)
        });
        super::super::listen(false);
        set_child(0);
        let _ = player.kill();
        let _ = player.wait();
        let _ = std::fs::remove_file(wav);
        assert!(heard);
    }
}
