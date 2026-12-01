//! `Screenshot.grab` (F2, `key.screenshot`): the next frame as drawn, GUI
//! and all, saved as `screenshots/<yyyy-MM-dd_HH.mm.ss>.png` in the game
//! folder (the instance's), written off the render thread as vanilla does
//! on its IO pool. Then `Saved screenshot as <name>` in the chat, the name
//! a link that opens the file. With an HDR output (the `hdr` feature) the
//! files Melon Settings' HDR group asks for: by default one, the frame as
//! the display got it as an HDR10 PNG; the SDR PNG (`.hdr.png` beside it)
//! and an EXR (linear, for editing) on request. Nothing of it holds the
//! render thread: the GPU's copy is read once its frame is done, and every
//! conversion runs on the writing thread.

use std::path::{Path, PathBuf};

use crossbeam_channel::{Receiver, Sender};
use melon_settings::options::ScreenshotFiles;
use miraculix::cast::Cast;

/// `Screenshot.SCREENSHOT_DIR`.
pub(super) const DIR: &str = "screenshots";

/// What a save came to: the file, or why it could not be written.
pub(super) type Saved = Result<PathBuf, String>;

/// One screenshot's pictures.
pub(super) struct Shot {
    /// The SDR image, as vanilla's.
    pub image: melon_render::FrameCapture,
    /// The frame as an HDR output showed it.
    #[cfg(feature = "hdr")]
    pub hdr: Option<melon_render::HdrCapture>,
    /// What to write of an HDR output's frame.
    #[cfg(feature = "hdr")]
    pub files: ScreenshotFiles,
}

impl Shot {
    /// The renderer's captured frame, if it has one, to be written as `files` say.
    pub(super) fn take(
        renderer: &mut melon_render::Renderer,
        files: ScreenshotFiles,
    ) -> Option<Self> {
        #[cfg(not(feature = "hdr"))]
        let _ = files;
        Some(Self {
            image: renderer.take_capture()?,
            #[cfg(feature = "hdr")]
            hdr: renderer.take_capture_hdr(),
            #[cfg(feature = "hdr")]
            files,
        })
    }
}

pub(super) struct Screenshots {
    requested: bool,
    /// A frame was asked of the renderer and is on its way back.
    waiting: bool,
    done: Sender<Saved>,
    finished: Receiver<Saved>,
}

impl Default for Screenshots {
    fn default() -> Self {
        let (done, finished) = crossbeam_channel::unbounded();
        Self {
            requested: false,
            waiting: false,
            done,
            finished,
        }
    }
}

impl Screenshots {
    pub(super) fn request(&mut self) {
        self.requested = true;
    }

    /// Whether to capture the frame about to be drawn; `free` is false while
    /// the renderer's capture is taken by something else (the world icon),
    /// and the screenshot waits for it.
    pub(super) fn begin_frame(&mut self, free: bool) -> bool {
        if self.waiting || !self.requested || !free {
            return false;
        }
        self.requested = false;
        self.waiting = true;
        true
    }

    /// A frame was drawn: saves the shot once the renderer has it back
    /// (`take`), or gives up when nothing is on its way (`pending`, asked
    /// before taking).
    pub(super) fn end_frame(
        &mut self,
        game_dir: &Path,
        pending: bool,
        take: impl FnOnce() -> Option<Shot>,
    ) {
        if !self.waiting {
            return;
        }
        let Some(shot) = take() else {
            if !pending {
                self.waiting = false;
                let _ = self.done.send(Err("no frame".to_owned()));
            }
            return;
        };
        self.waiting = false;
        let dir = game_dir.join(DIR);
        let done = self.done.clone();
        let spawned = std::thread::Builder::new()
            .name("screenshot".to_owned())
            .spawn(move || {
                let _ = done.send(save(&dir, shot));
            });
        if let Err(e) = spawned {
            let _ = self.done.send(Err(e.to_string()));
        }
    }

    /// The saves finished since the last call.
    pub(super) fn finished(&self) -> Vec<Saved> {
        self.finished.try_iter().collect()
    }
}

/// `screenshot.success` with the file's name underlined, a click on it
/// opening the file (`ClickEvent.OpenFile`).
pub(super) fn saved_message(
    lang: &melon_assets::i18n::Lang,
    file: &Path,
) -> melon_gui::text::StyledText {
    use melon_gui::text::{StyledText, TextStyle};
    use melon_protocol::component::ClickEvent;
    let name = file
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let pattern = lang
        .raw_dynamic("screenshot.success")
        .unwrap_or("Saved screenshot as %s");
    let (before, after) = pattern.split_once("%s").unwrap_or((pattern, ""));
    let link = TextStyle {
        formats: melon_assets::text::Formats::default()
            .with(melon_assets::text::Format::Underlined),
        click: Some(std::sync::Arc::new(ClickEvent::OpenFile {
            path: file.to_string_lossy().into_owned(),
        })),
        ..TextStyle::default()
    };
    let mut text = StyledText::default();
    text.push(&before.replace("%%", "%"), &TextStyle::default());
    text.push(&name, &link);
    text.push(&after.replace("%%", "%"), &TextStyle::default());
    text
}

/// `Screenshot.grab`'s write into `dir`, made if missing: the files under
/// one free name, the first of them for the chat; the sizes to the log.
fn save(dir: &Path, shot: Shot) -> Saved {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let base = free_base(dir, &file_stem(chrono::Local::now()));
    let name = |extension: &str| dir.join(format!("{base}.{extension}"));
    let Shot {
        image,
        #[cfg(feature = "hdr")]
        hdr,
        #[cfg(feature = "hdr")]
        files,
    } = shot;
    #[cfg(feature = "hdr")]
    let written = match &hdr {
        Some(hdr) => save_hdr(&name, image, hdr, files)?,
        None => vec![save_sdr(&name("png"), image)?],
    };
    #[cfg(not(feature = "hdr"))]
    let written = vec![save_sdr(&name("png"), image)?];
    let sizes: Vec<String> = written
        .iter()
        .map(|path| {
            let bytes = std::fs::metadata(path).map_or(0, |m| m.len());
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            format!("{name} {:.1} MB", bytes.nearest_as::<f64>() / 1_000_000.0)
        })
        .collect();
    melon_base::info!("screenshot: {}", sizes.join(", "));
    written
        .into_iter()
        .next()
        .ok_or_else(|| "nothing written".to_owned())
}

/// Vanilla's opaque 8-bit PNG.
fn save_sdr(file: &Path, image: melon_render::FrameCapture) -> Result<PathBuf, String> {
    let image = image
        .into_rgba()
        .ok_or_else(|| "the frame is cut short".to_owned())?;
    image.save(file).map_err(|e| e.to_string())?;
    Ok(file.to_path_buf())
}

/// An HDR output's frame as `files` ask, the main one first: the HDR10 PNG
/// (`.png`, or `.hdr.png` beside an SDR one), the SDR PNG (also when
/// nothing else is asked for), the EXR. A file that fails is skipped; an
/// error only when none was written.
#[cfg(feature = "hdr")]
fn save_hdr(
    name: &dyn Fn(&str) -> PathBuf,
    image: melon_render::FrameCapture,
    hdr: &melon_render::HdrCapture,
    files: ScreenshotFiles,
) -> Result<Vec<PathBuf>, String> {
    let sdr = files.sdr_png || !(files.hdr_png || files.exr);
    let mut written = Vec::new();
    let mut last_error = None;
    let mut keep = |path: PathBuf, result: Result<(), String>| match result {
        Ok(()) => written.push(path),
        Err(e) => {
            melon_base::warn!("screenshot: {} not written: {e}", path.display());
            last_error = Some(e);
        }
    };
    if files.hdr_png {
        let path = name(if sdr { "hdr.png" } else { "png" });
        let result = save_hdr_png(&path, hdr);
        keep(path, result);
    }
    if sdr {
        let path = name("png");
        let result = save_sdr(&path, image).map(drop);
        keep(path, result);
    }
    if files.exr {
        let path = name("exr");
        let result = save_exr(&path, hdr);
        keep(path, result);
    }
    match (written.is_empty(), last_error) {
        (true, Some(e)) => Err(e),
        _ => Ok(written),
    }
}

/// A half float of `scrgb` (little endian), from its `index`th.
#[cfg(feature = "hdr")]
fn half_at(scrgb: &[u8], index: usize) -> f32 {
    exr::prelude::f16::from_bits(u16::from_le_bytes([scrgb[index * 2], scrgb[index * 2 + 1]]))
        .to_f32()
}

/// An HDR frame as `OpenEXR`: half-float RGB, linear BT.709 (its
/// chromaticities in the header, negative outside them), 1.0 at the paper
/// white, which the header's `whiteLuminance` gives in cd/m². PIZ, the
/// lossless wavelet coding made for such images.
#[cfg(feature = "hdr")]
fn save_exr(file: &Path, hdr: &melon_render::HdrCapture) -> Result<(), String> {
    use exr::prelude::{
        Encoding, Image, Layer, LayerAttributes, SpecificChannels, Vec2, WritableImage as _, f16,
    };
    let (width, height) = (hdr.width as usize, hdr.height as usize);
    if hdr.scrgb.len() < width * height * 8 {
        return Err("the frame is cut short".to_owned());
    }
    // scRGB's 80 cd/m² to the paper white's 1.0.
    let scale = (80.0 / hdr.paper_white.max(1.0)).nearest_as::<f32>();
    let scrgb = &hdr.scrgb;
    let channel = |pixel: usize, c: usize| f16::from_f32(half_at(scrgb, pixel * 4 + c) * scale);
    let layer = Layer::new(
        (width, height),
        LayerAttributes {
            white_luminance: Some(hdr.paper_white.nearest_as::<f32>()),
            ..LayerAttributes::default()
        },
        Encoding::SMALL_FAST_LOSSLESS,
        SpecificChannels::rgb(|Vec2(x, y): Vec2<usize>| {
            let pixel = y * width + x;
            (channel(pixel, 0), channel(pixel, 1), channel(pixel, 2))
        }),
    );
    let mut image = Image::from_layer(layer);
    image.attributes.chromaticities = Some(exr::meta::attribute::Chromaticities {
        red: Vec2(0.64, 0.33),
        green: Vec2(0.30, 0.60),
        blue: Vec2(0.15, 0.06),
        white: Vec2(0.3127, 0.3290),
    });
    image.write().to_file(file).map_err(|e| e.to_string())
}

/// An HDR frame as an HDR10 PNG (PNG 3): 16-bit RGB, BT.2020 with the PQ
/// curve, what an HDR10 output sends the display. `cICP` says so, `mDCV`
/// names the display the frame was made for, `cLLI` its brightest pixel
/// and its average (of max(R, G, B)).
#[cfg(feature = "hdr")]
fn save_hdr_png(file: &Path, hdr: &melon_render::HdrCapture) -> Result<(), String> {
    use keinbonus::cicp::ColourPrimaries;
    use keinbonus::primaries::Adaptation;
    use keinbonus::transfer::Curve;
    let (width, height) = (hdr.width as usize, hdr.height as usize);
    if hdr.scrgb.len() < width * height * 8 {
        return Err("the frame is cut short".to_owned());
    }
    let (bt709, bt2020) = ColourPrimaries::Bt709
        .primaries()
        .and_then(|a| ColourPrimaries::Bt2020.primaries().map(|b| (a, b)))
        .map_err(|e| format!("{e:?}"))?;
    let to_2020 = bt709.conversion(&bt2020, Adaptation::Bradford);
    let mut data = Vec::with_capacity(width * height * 6);
    let (mut brightest, mut sum) = (0.0f64, 0.0f64);
    for pixel in 0..width * height {
        let scrgb = [0, 1, 2].map(|c| f64::from(half_at(&hdr.scrgb, pixel * 4 + c)) * 80.0);
        let nits = keinbonus::math::apply(&to_2020, scrgb).map(|v| v.max(0.0));
        let largest = nits[0].max(nits[1]).max(nits[2]);
        brightest = brightest.max(largest);
        sum += largest;
        for v in nits {
            let code = (Curve::Pq.encode((v / 10_000.0).min(1.0)) * 65_535.0)
                .round()
                .saturating_as::<u16>();
            data.extend_from_slice(&code.to_be_bytes());
        }
    }
    let average = sum / (width * height).max(1).nearest_as::<f64>();
    let tenths_of_milli = |nits: f64| {
        ((nits * 10_000.0)
            .round()
            .clamp(0.0, f64::from(u32::MAX))
            .saturating_as::<u32>())
        .to_be_bytes()
    };
    let m = &hdr.mastering;
    let mut mdcv = Vec::with_capacity(24);
    for xy in [
        m.primaries.red,
        m.primaries.green,
        m.primaries.blue,
        m.primaries.white,
    ] {
        for v in [xy.x, xy.y] {
            mdcv.extend_from_slice(
                &((v * 50_000.0)
                    .round()
                    .clamp(0.0, 65_535.0)
                    .saturating_as::<u16>())
                .to_be_bytes(),
            );
        }
    }
    mdcv.extend_from_slice(&tenths_of_milli(m.max_luminance));
    mdcv.extend_from_slice(&tenths_of_milli(m.min_luminance));
    let mut clli = tenths_of_milli(brightest).to_vec();
    clli.extend_from_slice(&tenths_of_milli(average));
    let out = std::io::BufWriter::new(std::fs::File::create(file).map_err(|e| e.to_string())?);
    let mut encoder = png::Encoder::new(out, hdr.width, hdr.height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Sixteen);
    let png_error = |e: png::EncodingError| e.to_string();
    let mut writer = encoder.write_header().map_err(png_error)?;
    // BT.2020, PQ, RGB, full range.
    writer
        .write_chunk(png::chunk::cICP, &[9, 16, 0, 1])
        .map_err(png_error)?;
    writer
        .write_chunk(png::chunk::mDCV, &mdcv)
        .map_err(png_error)?;
    writer
        .write_chunk(png::chunk::cLLI, &clli)
        .map_err(png_error)?;
    writer.write_image_data(&data).map_err(png_error)?;
    writer.finish().map_err(png_error)
}

/// `Util.getFilenameFormattedDateTime`: `yyyy-MM-dd_HH.mm.ss`.
fn file_stem(now: chrono::DateTime<chrono::Local>) -> String {
    now.format("%Y-%m-%d_%H.%M.%S").to_string()
}

/// `Screenshot.getFile`: `<stem>`, else `<stem>_2`, `_3` and on, the first
/// with none of a screenshot's files (`.png`, `.hdr.png`, `.exr`) taken.
fn free_base(dir: &Path, stem: &str) -> String {
    (1..)
        .map(|count| {
            if count == 1 {
                stem.to_owned()
            } else {
                format!("{stem}_{count}")
            }
        })
        .find(|base| {
            ["png", "hdr.png", "exr"]
                .iter()
                .all(|extension| !dir.join(format!("{base}.{extension}")).exists())
        })
        .expect("some name is free")
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn names_follow_the_date_and_count_up_when_taken() {
        let at = chrono::Local
            .with_ymd_and_hms(2026, 11, 14, 9, 5, 7)
            .single()
            .unwrap();
        assert_eq!(file_stem(at), "2026-11-14_09.05.07");
        let dir = std::env::temp_dir().join(format!("melon-shots-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(free_base(&dir, "x"), "x");
        std::fs::write(dir.join("x.exr"), b"").unwrap();
        assert_eq!(free_base(&dir, "x"), "x_2", "any of the shot's files");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_saved_shot_is_opaque_and_in_the_folder() {
        let dir = std::env::temp_dir().join(format!("melon-shot-{}", std::process::id()));
        let image = image::RgbaImage::from_pixel(2, 2, image::Rgba([10, 20, 30, 0]));
        let shot = Shot {
            image: image.into(),
            #[cfg(feature = "hdr")]
            hdr: None,
            #[cfg(feature = "hdr")]
            files: ScreenshotFiles::default(),
        };
        let file = save(&dir.join(DIR), shot).unwrap();
        assert!(file.starts_with(dir.join(DIR)));
        let back = image::open(&file).unwrap().to_rgba8();
        assert_eq!(back.get_pixel(1, 1).0, [10, 20, 30, 255]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// scRGB 2 and 0.5 (160 and 40 cd/m²), the paper white at 80.
    #[cfg(feature = "hdr")]
    fn hdr_frame() -> melon_render::HdrCapture {
        let mut scrgb = Vec::new();
        for value in [0x4000u16, 0x3800] {
            for c in [value, value, value, 0x3C00] {
                scrgb.extend_from_slice(&c.to_le_bytes());
            }
        }
        melon_render::HdrCapture {
            width: 2,
            height: 1,
            scrgb,
            paper_white: 80.0,
            mastering: keinbonus::hdr::formats::MasteringDisplay {
                primaries: keinbonus::cicp::ColourPrimaries::Bt2020
                    .chromaticities()
                    .unwrap(),
                max_luminance: 1000.0,
                min_luminance: 0.01,
            },
        }
    }

    #[cfg(feature = "hdr")]
    #[test]
    fn an_hdr_shot_is_one_hdr10_png_by_default() {
        let dir = std::env::temp_dir().join(format!("melon-hdrpng-{}", std::process::id()));
        let shot = Shot {
            image: image::RgbaImage::from_pixel(2, 1, image::Rgba([255; 4])).into(),
            hdr: Some(hdr_frame()),
            files: ScreenshotFiles::default(),
        };
        let file = save(&dir, shot).unwrap();
        assert_eq!(file.extension().unwrap(), "png");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "one file");
        let decoder =
            png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&file).unwrap()));
        let reader = decoder.read_info().unwrap();
        assert_eq!(reader.info().bit_depth, png::BitDepth::Sixteen);
        assert!(
            reader.info().coding_independent_code_points.is_some(),
            "HDR10"
        );
        // Nothing asked for: vanilla's PNG all the same.
        let none = ScreenshotFiles {
            hdr_png: false,
            sdr_png: false,
            exr: false,
        };
        let shot = Shot {
            image: image::RgbaImage::from_pixel(2, 1, image::Rgba([255; 4])).into(),
            hdr: Some(hdr_frame()),
            files: none,
        };
        let file = save(&dir, shot).unwrap();
        let reader =
            png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&file).unwrap()))
                .read_info()
                .unwrap();
        assert_eq!(reader.info().bit_depth, png::BitDepth::Eight);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(feature = "hdr")]
    #[test]
    fn an_hdr_shot_goes_beside_as_exr_and_hdr10_png() {
        let dir = std::env::temp_dir().join(format!("melon-exr-{}", std::process::id()));
        let shot = Shot {
            image: image::RgbaImage::from_pixel(2, 1, image::Rgba([255; 4])).into(),
            hdr: Some(hdr_frame()),
            files: ScreenshotFiles {
                hdr_png: true,
                sdr_png: true,
                exr: true,
            },
        };
        // The HDR PNG first, beside the SDR one as `.hdr.png`.
        let hdr_png = save(&dir, shot).unwrap();
        assert!(
            hdr_png.to_string_lossy().ends_with(".hdr.png"),
            "{}",
            hdr_png.display()
        );
        let png = dir.join(
            hdr_png
                .file_name()
                .unwrap()
                .to_string_lossy()
                .replace(".hdr.png", ".png"),
        );
        assert!(png.exists(), "the SDR PNG beside it");
        // HDR10: PQ codes of 160 cd/m², and the chunks that say so.
        let decoder = png::Decoder::new(std::io::BufReader::new(
            std::fs::File::open(png.with_extension("hdr.png")).unwrap(),
        ));
        let mut reader = decoder.read_info().unwrap();
        let info = reader.info();
        assert!(info.coding_independent_code_points.is_some(), "cICP");
        assert_eq!(
            info.content_light_level
                .map(|c| (c.max_content_light_level, c.max_frame_average_light_level)),
            Some((1_600_000, 1_000_000))
        );
        assert_eq!(
            info.mastering_display_color_volume.map(|m| m.max_luminance),
            Some(10_000_000)
        );
        let mut data = vec![0; reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut data).unwrap();
        let first = f64::from(u16::from_be_bytes([data[0], data[1]]));
        let want = (keinbonus::transfer::Curve::Pq.encode(0.016) * 65_535.0).round();
        assert!((first - want).abs() <= 1.0, "{first} {want}");
        let exr = png.with_extension("exr");
        let image = exr::prelude::read_first_rgba_layer_from_file(
            &exr,
            |size, _| vec![[0.0f32; 4]; size.area()],
            |pixels: &mut Vec<[f32; 4]>, position, (r, g, b, a): (f32, f32, f32, f32)| {
                pixels[position.y() * 2 + position.x()] = [r, g, b, a];
            },
        )
        .unwrap();
        let layer = &image.layer_data;
        assert_eq!(layer.channel_data.pixels[0], [2.0, 2.0, 2.0, 1.0]);
        assert_eq!(layer.channel_data.pixels[1][0], 0.5);
        assert_eq!(layer.attributes.white_luminance, Some(80.0));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_shot_waits_for_a_free_capture() {
        let mut shots = Screenshots::default();
        assert!(!shots.begin_frame(true));
        shots.request();
        assert!(!shots.begin_frame(false));
        assert!(shots.begin_frame(true));
        // Still on its way: the shot waits; then nothing came.
        shots.end_frame(Path::new("/nonexistent"), true, || None);
        assert_eq!(
            shots.finished(),
            [] as [std::result::Result<std::path::PathBuf, std::string::String>; 0]
        );
        assert!(!shots.begin_frame(true), "one shot at a time");
        shots.end_frame(Path::new("/nonexistent"), false, || None);
        assert!(matches!(shots.finished().as_slice(), [Err(_)]));
    }
}
