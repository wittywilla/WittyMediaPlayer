//! `wittymediaplayer --check-start`: starts the player once with no window and no sound, and closes it again.
//!
//! It makes what a normal start makes: settings (in a folder of its own, gone afterwards), the look and its letters,
//! FFmpeg with the filters playback asks for, the disc reader and the drive helper, a sound output that is silent, and
//! the start page, drawn once by the processor and, where there is one, by the graphics card. The person's settings,
//! history and themes are neither read nor written, no sound device is opened, nothing asks the network, and no
//! display is needed, so CI and the packages' check run it on a bare computer.
//!
//! Each part says what was found on a line of its own. The last line is `check-start: ok …` or
//! `check-start: FAILED …`, and the exit code 0 or 1. It never takes longer than a minute.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use ffmpeg_next::filter;
use witty_paint::{Gpu, Marks, Pictures, Pixmap, Views};
use witty_scene::{Rgba, Scene, TextStyle};
use witty_shell::{App, Ask, Waker};
use witty_text::Text;
use wmp_core::settings::Settings;
use wmp_core::theme::Themes;
use wmp_engine::drives::DriveError;
use wmp_media::{MediaSource, NullSink, Status, build_info};

use crate::app::{Parts, Player};

/// The longest it may take.
const LIMIT: Duration = Duration::from_secs(60);
/// The start page, in points and pixels.
const SIZE: (u16, u16) = (1280, 800);
/// What playback asks FFmpeg for, and what is lost without it.
const FILTERS: [(&str, &str); 6] = [
    ("buffer", "pictures into a filter"),
    ("buffersink", "pictures out of a filter"),
    ("abuffer", "sound into a filter"),
    ("abuffersink", "sound out of a filter"),
    ("atempo", "another speed with its pitch kept"),
    ("bwdif", "interlaced video"),
];

/// Runs the check and returns the exit code.
pub fn run() -> i32 {
    let started = Instant::now();
    let folder = match own_folder() {
        Ok(folder) => folder,
        Err(why) => {
            println!("check-start: FAILED no folder of its own: {why}");
            return 1;
        }
    };
    let (done, end) = mpsc::channel();
    let its = folder.clone();
    // On a thread, so that a part that hangs is a failure and no wait without end.
    std::thread::spawn(move || {
        let found = catch_unwind(AssertUnwindSafe(|| check(&its)))
            .unwrap_or_else(|_| Err("a part of the player broke off (see above)".into()));
        let _ = done.send(found);
    });
    let found = end
        .recv_timeout(LIMIT)
        .unwrap_or_else(|_| Err(format!("it took longer than {} s", LIMIT.as_secs())));
    wmp_engine::drives::shutdown();
    if let Err(why) = std::fs::remove_dir_all(&folder) {
        println!("folder: {} is left behind: {why}", folder.display());
    }
    match found {
        Ok(()) => {
            println!(
                "check-start: ok in {:.1} s",
                started.elapsed().as_secs_f32()
            );
            0
        }
        Err(why) => {
            println!("check-start: FAILED {why}");
            1
        }
    }
}

/// A new folder for this run only.
fn own_folder() -> std::io::Result<PathBuf> {
    let folder =
        std::env::temp_dir().join(format!("wittymediaplayer-check-{}", std::process::id()));
    // Not `create_dir_all`: one that is there already is somebody else's.
    std::fs::create_dir(&folder)?;
    Ok(folder)
}

fn check(folder: &Path) -> Result<(), String> {
    println!("player: {}", env!("CARGO_PKG_VERSION"));

    // Settings: written and read back where nobody else's are.
    let kept = folder.join("settings.json");
    let settings = Settings::default();
    settings
        .save(&kept)
        .map_err(|why| format!("settings: {why}"))?;
    let settings = Settings::load(&kept);
    println!("settings: kept in {}", folder.display());

    ffmpeg()?;
    plays(folder)?;

    let reader = crate::work::program(wmp_engine::remote::PROGRAM);
    wmp_engine::remote::check(&reader)
        .map_err(|why| format!("disc reader: {} : {why}", reader.display()))?;
    println!("disc reader: starts and answers");
    match wmp_engine::drives::list() {
        Ok(drives) => println!("drive helper: starts, drives found: {}", drives.len()),
        // The app stores' packages have none.
        Err(DriveError::Missing) => println!("drive helper: none in this package"),
        Err(why) => return Err(format!("drive helper: {why}")),
    }

    let mut player = Player::with(Parts {
        waker: Waker::new(|| {}),
        audio: NullSink::new(),
        sound: None,
        engine: crate::work::engine(),
        settings,
        settings_path: Some(kept),
        themes: Themes::new(folder.join("themes")),
        updater: None,
    });
    println!("sound: silent, no device opened");

    let mut text = Text::default();
    let line = text.layout(
        "WittyMediaPlayer",
        &TextStyle::new(16.0, Rgba([255, 255, 255, 255])),
        f32::from(SIZE.0),
    );
    if line.is_empty() || line.width() <= 0.0 {
        return Err("letters: none could be set".into());
    }
    println!("letters: set, {:.0} points wide", line.width());

    let scene = player.scene_at((SIZE.0.into(), SIZE.1.into()), &mut text);
    let said = scene.nodes.iter().filter(|n| n.access.is_some()).count();
    if said == 0 {
        return Err("start page: nothing on it".into());
    }
    println!(
        "start page: {} parts, {said} of them read out",
        scene.nodes.len()
    );

    let picture = witty_paint::render(
        &scene,
        1.0,
        Marks::default(),
        &mut text,
        &player.pictures,
        None,
        &Views::default(),
    );
    println!("drawn by the processor: {}", colours(&picture)?);
    match card() {
        Ok((name, device, queue)) => {
            let picture = by_card(&scene, &mut text, &mut player.pictures, &device, &queue)
                .map_err(|why| format!("drawn by {name}: {why}"))?;
            println!("drawn by {name}: {}", colours(&picture)?);
        }
        // The window draws with the processor then, too.
        Err(why) => println!("graphics card: none used ({why})"),
    }

    if !player.may_close(&mut Ask::default()) {
        return Err("closing: the player didn't want to".into());
    }
    drop(player);
    println!("closed");
    Ok(())
}

/// FFmpeg is there, may be shipped, and has the filters.
fn ffmpeg() -> Result<(), String> {
    wmp_media::init();
    if let Some(why) = crate::selftest::configuration_problem(&build_info::configuration()) {
        return Err(why.into());
    }
    let missing: Vec<String> = FILTERS
        .iter()
        .filter(|(name, _)| filter::find(name).is_none())
        .map(|(name, what)| format!("{name} ({what})"))
        .collect();
    if !missing.is_empty() {
        return Err(format!("FFmpeg has no {}", missing.join(", ")));
    }
    let names: Vec<&str> = FILTERS.iter().map(|(name, _)| *name).collect();
    println!("FFmpeg: starts, filters {}", names.join(" "));
    Ok(())
}

/// A second of silence is opened, decoded and played into nothing, and the clock goes on with it.
fn plays(folder: &Path) -> Result<(), String> {
    let path = folder.join("silence.wav");
    std::fs::write(&path, silence()).map_err(|why| format!("playing: {why}"))?;
    let player = wmp_media::Player::new(NullSink::new());
    player.open(MediaSource::File(path));
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        if let Status::Failed(why) = player.status() {
            return Err(format!("playing: {why}"));
        }
        if player.stats().audio_frames > 0 && player.position() > 0.0 {
            break;
        }
        if Instant::now() > end {
            return Err("playing: a second of silence never began".into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    player.stop();
    println!("playing: a second of silence, into nothing");
    Ok(())
}

/// One second without a sound as a WAV file: mono, 16 bits, 8 kHz.
fn silence() -> Vec<u8> {
    const RATE: u32 = 8000;
    let size = RATE * 2;
    let mut out = b"RIFF".to_vec();
    out.extend((36 + size).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend([1, 0, 1, 0]);
    out.extend(RATE.to_le_bytes());
    out.extend(size.to_le_bytes());
    out.extend([2, 0, 16, 0]);
    out.extend(b"data");
    out.extend(size.to_le_bytes());
    out.resize(out.len() + size as usize, 0);
    out
}

/// How many colours a picture has: a page that wasn't drawn has one.
fn colours(picture: &Pixmap) -> Result<String, String> {
    let mut all: Vec<[u8; 4]> = picture
        .data()
        .iter()
        .map(|p| [p.r, p.g, p.b, p.a])
        .collect();
    all.sort_unstable();
    all.dedup();
    if all.len() < 8 {
        return Err(format!(
            "start page: the picture is empty ({} colours)",
            all.len()
        ));
    }
    Ok(format!(
        "{} by {}, {} colours",
        picture.width(),
        picture.height(),
        all.len()
    ))
}

/// The graphics card as the window asks for it, only with no window: `Err` says why the processor draws instead.
fn card() -> Result<(String, wgpu::Device, wgpu::Queue), String> {
    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::LowPower,
        ..Default::default()
    }))
    .map_err(|why| why.to_string())?;
    let info = adapter.get_info();
    if info.device_type == wgpu::DeviceType::Cpu {
        return Err(format!("{} isn't a real one", info.name));
    }
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_limits:
            wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits()),
        memory_hints: wgpu::MemoryHints::MemoryUsage,
        ..Default::default()
    }))
    .map_err(|why| why.to_string())?;
    Ok((format!("{} ({:?})", info.name, info.backend), device, queue))
}

/// Draws the page on the card and reads it back.
fn by_card(
    scene: &Scene,
    text: &mut Text,
    pictures: &mut Pictures,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
) -> Result<Pixmap, String> {
    let (width, height) = (u32::from(SIZE.0), u32::from(SIZE.1));
    let size = wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let mut gpu = Gpu::new(device, queue, format, width, height);
    // A few pictures go up with each frame.
    let mut frames = 0;
    loop {
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let more = gpu.render(
            scene,
            1.0,
            Marks::default(),
            text,
            pictures,
            device,
            queue,
            &mut encoder,
            &view,
            None,
            &Views::default(),
            1.0,
        )?;
        queue.submit([encoder.finish()]);
        if !more {
            break;
        }
        frames += 1;
        if frames > 50 {
            return Err("the pictures never all arrive".into());
        }
    }
    let copy = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(width * height * 4),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    encoder.copy_texture_to_buffer(
        target.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &copy,
            // 1280 across is a multiple of the 256 bytes a row has to be.
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: None,
            },
        },
        size,
    );
    queue.submit([encoder.finish()]);
    let (told, mapped) = mpsc::channel();
    copy.slice(..)
        .map_async(wgpu::MapMode::Read, move |done| drop(told.send(done)));
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|why| why.to_string())?;
    mapped
        .recv()
        .map_err(|why| why.to_string())?
        .map_err(|why| why.to_string())?;
    let bytes = copy
        .slice(..)
        .get_mapped_range()
        .map_err(|why| why.to_string())?
        .to_vec();
    Pictures::from_rgba(width, height, &bytes)
        .and_then(std::sync::Arc::into_inner)
        .ok_or_else(|| "it couldn't be read back".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_that_was_not_drawn_is_told_from_one_that_was() {
        let plain = Pictures::from_rgba(4, 4, &[9; 64]).unwrap();
        assert!(colours(&plain).is_err());
        let mixed: Vec<u8> = (0..64).map(|i| if i % 4 == 3 { 255 } else { i }).collect();
        let mixed = Pictures::from_rgba(4, 4, &mixed).unwrap();
        assert_eq!(colours(&mixed).unwrap(), "4 by 4, 16 colours");
    }

    #[test]
    fn the_silence_is_a_second_long() {
        assert_eq!(silence().len(), 44 + 16000);
    }
}
