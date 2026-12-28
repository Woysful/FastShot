//! Encoding and saving images.

use std::fs::{self, File, OpenOptions};
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow};
use image::codecs::avif::AvifEncoder;
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{DynamicImage, ImageEncoder, ImageFormat, RgbaImage};

use crate::config::{Config, Format};
use crate::template::Vars;

pub fn encode(img: &RgbaImage, format: Format, quality: u8) -> Result<Vec<u8>> {
    let quality = quality.clamp(1, 100);
    let (w, h) = img.dimensions();
    let mut out = Cursor::new(Vec::new());
    let mut plain = |f: ImageFormat| img.write_to(&mut out, f);
    match format {
        Format::Png => img.write_with_encoder(PngEncoder::new_with_quality(
            &mut out,
            CompressionType::Default,
            FilterType::Adaptive,
        ))?,
        Format::Jpg => {
            // JPEG has no alpha: flatten onto white.
            let mut rgb = image::RgbImage::new(w, h);
            for (dst, src) in rgb.pixels_mut().zip(img.pixels()) {
                let a = src[3] as u32;
                for c in 0..3 {
                    dst[c] = ((src[c] as u32 * a + 255 * (255 - a)) / 255) as u8;
                }
            }
            DynamicImage::ImageRgb8(rgb).write_with_encoder(JpegEncoder::new_with_quality(&mut out, quality))?
        }
        Format::Webp => {
            let encoder = webp::Encoder::from_rgba(img.as_raw(), w, h);
            let memory = encoder
                .encode_simple(quality == 100, quality as f32)
                .map_err(|e| anyhow!("WebP: {e:?}"))?;
            out.write_all(&memory)?;
        }
        Format::Avif => AvifEncoder::new_with_speed_quality(&mut out, 8, quality).write_image(
            img.as_raw(),
            w,
            h,
            image::ExtendedColorType::Rgba8,
        )?,
        Format::Bmp => plain(ImageFormat::Bmp)?,
        Format::Tiff => plain(ImageFormat::Tiff)?,
        Format::Qoi => plain(ImageFormat::Qoi)?,
    }
    Ok(out.into_inner())
}

/// Fast PNG for the clipboard, where speed matters more than size.
pub fn clipboard_png(img: &RgbaImage) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    img.write_with_encoder(PngEncoder::new_with_quality(
        &mut out,
        CompressionType::Fast,
        FilterType::Adaptive,
    ))?;
    Ok(out)
}

fn counter_path() -> Result<PathBuf> {
    let base = dirs::state_dir().context("no state directory")?;
    Ok(base.join("fastshot/counter"))
}

/// Number that the next saved screenshot will get.
pub fn next_counter() -> u64 {
    counter_path()
        .ok()
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(0)
        + 1
}

fn store_counter(value: u64) -> Result<()> {
    let path = counter_path()?;
    fs::create_dir_all(path.parent().context("bad state path")?)?;
    fs::write(path, value.to_string())?;
    Ok(())
}

/// Creates `dir/rel.ext`, adding `-1`, `-2`… instead of overwriting.
fn create_unique(dir: &Path, rel: &Path, ext: &str) -> Result<(File, PathBuf)> {
    let target = dir.join(rel);
    let parent = target.parent().context("bad file name")?;
    fs::create_dir_all(parent).with_context(|| format!("cannot create {}", parent.display()))?;
    let mut name = target
        .file_name()
        .context("bad file name")?
        .to_string_lossy()
        .into_owned();
    // A template that already ends with the extension must not get it twice.
    if let Some(stem) = name.strip_suffix(&format!(".{ext}")) {
        name = stem.to_owned();
    }
    for i in 0..10_000 {
        let file_name = if i == 0 {
            format!("{name}.{ext}")
        } else {
            format!("{name}-{i}.{ext}")
        };
        let path = parent.join(file_name);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((file, path)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e).with_context(|| format!("cannot write {}", path.display())),
        }
    }
    Err(anyhow!("too many files named {name}"))
}

pub fn save(img: &RgbaImage, config: &Config, vars: &Vars) -> Result<PathBuf> {
    let bytes = encode(img, config.format, config.quality)?;
    let rel = vars.render(&config.filename_template);
    let (mut file, path) = create_unique(&config.save_dir(), &rel, config.format.extension())?;
    if let Err(e) = file.write_all(&bytes) {
        let _ = fs::remove_file(&path);
        return Err(e).context("write failed");
    }
    if let Err(e) = store_counter(vars.counter) {
        eprintln!("fastshot: could not store the counter: {e:#}");
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_format_encodes() {
        let img = RgbaImage::from_pixel(17, 9, image::Rgba([10, 200, 30, 255]));
        for format in Format::ALL {
            assert!(!encode(&img, format, 80).unwrap().is_empty(), "{format:?}");
        }
        assert!(!encode(&img, Format::Webp, 100).unwrap().is_empty());
    }

    #[test]
    fn never_overwrites() {
        let dir = std::env::temp_dir().join(format!("fastshot-test-{}", std::process::id()));
        let (_, a) = create_unique(&dir, Path::new("s/x.png"), "png").unwrap();
        let (_, b) = create_unique(&dir, Path::new("s/x"), "png").unwrap();
        assert!(a.ends_with("s/x.png"));
        assert!(b.ends_with("s/x-1.png"));
        fs::remove_dir_all(dir).unwrap();
    }
}
