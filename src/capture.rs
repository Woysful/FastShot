//! Screen capture through KWin's `org.kde.KWin.ScreenShot2` D-Bus interface.
//! KWin answers with metadata and then streams raw pixels into our pipe, so no
//! intermediate PNG encoding happens.

use std::collections::HashMap;
use std::io::{PipeReader, Read};
use std::os::fd::OwnedFd;

use anyhow::{Context, Result, anyhow, bail};
use image::RgbaImage;
use zbus::blocking::Connection;
use zbus::zvariant::{Fd, OwnedValue, Value};

const SERVICE: &str = "org.kde.KWin.ScreenShot2";
const PATH: &str = "/org/kde/KWin/ScreenShot2";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Target {
    /// The monitor that is currently active.
    Screen,
    /// All monitors combined.
    Workspace,
    ActiveWindow,
    /// The user clicks on a window.
    PickWindow,
}

#[derive(Clone, Copy, Default)]
pub struct Options {
    pub cursor: bool,
    pub decorations: bool,
    pub shadow: bool,
}

pub struct Shot {
    pub image: RgbaImage,
    pub window_id: Option<String>,
}

#[derive(Default, Clone)]
pub struct WindowInfo {
    pub title: String,
    pub app: String,
}

pub struct KWin(Connection);

impl KWin {
    pub fn connect() -> Result<Self> {
        Ok(Self(Connection::session().context("no D-Bus session bus")?))
    }

    /// Asks KWin for a frame. The pixels still have to be read from the pipe.
    fn request(&self, target: Target, opts: Options) -> Result<(HashMap<String, OwnedValue>, PipeReader)> {
        let (reader, writer) = std::io::pipe()?;
        let writer: OwnedFd = writer.into();

        let mut vardict: HashMap<&str, Value> = HashMap::new();
        vardict.insert("include-cursor", opts.cursor.into());
        vardict.insert("native-resolution", true.into());
        if matches!(target, Target::ActiveWindow | Target::PickWindow) {
            vardict.insert("include-decoration", opts.decorations.into());
            vardict.insert("include-shadow", opts.shadow.into());
        }

        let fd = Fd::from(&writer);
        let call =
            |method: &str, body: &dyn Fn() -> zbus::Result<zbus::Message>| body().map_err(|e| explain(method, e));
        let dest = Some(SERVICE);
        let iface = Some(SERVICE);
        let reply = match target {
            Target::Screen => call("CaptureActiveScreen", &|| {
                self.0
                    .call_method(dest, PATH, iface, "CaptureActiveScreen", &(&vardict, &fd))
            }),
            Target::Workspace => call("CaptureWorkspace", &|| {
                self.0
                    .call_method(dest, PATH, iface, "CaptureWorkspace", &(&vardict, &fd))
            }),
            Target::ActiveWindow => call("CaptureActiveWindow", &|| {
                self.0
                    .call_method(dest, PATH, iface, "CaptureActiveWindow", &(&vardict, &fd))
            }),
            Target::PickWindow => call("CaptureInteractive", &|| {
                self.0
                    .call_method(dest, PATH, iface, "CaptureInteractive", &(0u32, &vardict, &fd))
            }),
        }?;
        // Close our copy of the write end so a failing compositor produces EOF.
        drop(writer);

        Ok((reply.body().deserialize()?, reader))
    }

    pub fn capture(&self, target: Target, opts: Options) -> Result<Shot> {
        let (meta, mut reader) = self.request(target, opts)?;
        let num = |key: &str| -> Result<u32> {
            meta.get(key)
                .and_then(|v| u32::try_from(v).ok())
                .ok_or_else(|| anyhow!("KWin reply is missing `{key}`"))
        };
        let (width, height, stride, format) = (num("width")?, num("height")?, num("stride")?, num("format")?);
        let mut raw = vec![0u8; stride as usize * height as usize];
        reader.read_exact(&mut raw).context("KWin closed the pipe early")?;

        Ok(Shot {
            image: convert(&raw, width, height, stride as usize, format)?,
            window_id: window_id(&meta),
        })
    }

    /// Title and application id of a window. Best effort.
    pub fn window_info(&self, id: &str) -> WindowInfo {
        let reply = self.0.call_method(
            Some("org.kde.KWin"),
            "/KWin",
            Some("org.kde.KWin"),
            "getWindowInfo",
            &(id,),
        );
        let Ok(map) = reply.and_then(|r| r.body().deserialize::<HashMap<String, OwnedValue>>()) else {
            return WindowInfo::default();
        };
        let text = |key: &str| {
            map.get(key)
                .and_then(|v| <&str>::try_from(v).ok())
                .unwrap_or_default()
                .to_owned()
        };
        WindowInfo {
            title: text("caption"),
            app: text("resourceClass"),
        }
    }

    /// Info about the focused window; must be called before our own window opens.
    pub fn active_window_info(&self) -> WindowInfo {
        let Ok((meta, mut reader)) = self.request(Target::ActiveWindow, Options::default()) else {
            return WindowInfo::default();
        };
        // Only the id matters: drain the pixels without making the editor wait.
        std::thread::spawn(move || std::io::copy(&mut reader, &mut std::io::sink()));
        window_id(&meta).map_or_else(WindowInfo::default, |id| self.window_info(&id))
    }
}

fn window_id(meta: &HashMap<String, OwnedValue>) -> Option<String> {
    meta.get("windowId")
        .and_then(|v| <&str>::try_from(v).ok())
        .map(str::to_owned)
}

fn explain(method: &str, err: zbus::Error) -> anyhow::Error {
    let text = err.to_string();
    if text.contains("NoAuthorized") {
        anyhow!(
            "KWin refused the screen capture. Install the package (./build.sh -i) and run /usr/bin/fastshot: \
             the permission comes from its .desktop file."
        )
    } else if text.contains("ServiceUnknown") || text.contains("NameHasNoOwner") {
        anyhow!("FastShot needs KDE Plasma: KWin's screenshot service is not available in this session")
    } else if text.contains("Cancelled") {
        anyhow!("capture cancelled")
    } else if text.contains("InvalidWindow") {
        anyhow!("there is no window to capture")
    } else {
        anyhow!("KWin {method}: {text}")
    }
}

/// Converts a raw `QImage` buffer (little endian) into straight-alpha RGBA.
fn convert(raw: &[u8], width: u32, height: u32, stride: usize, format: u32) -> Result<RgbaImage> {
    // QImage::Format values.
    let bpp = match format {
        4..=6 | 16..=22 => 4,
        13 | 29 => 3,
        25..=27 => 8,
        other => bail!("unsupported QImage format {other}"),
    };
    if width == 0 || height == 0 || stride < width as usize * bpp || raw.len() < stride * height as usize {
        bail!("KWin returned an inconsistent image {width}x{height}, stride {stride}");
    }
    let mut out = Vec::with_capacity(width as usize * height as usize * 4);
    for row in raw.chunks_exact(stride).take(height as usize) {
        for px in row[..width as usize * bpp].chunks_exact(bpp) {
            let rgba = match format {
                4 => [px[2], px[1], px[0], 255],
                5 => [px[2], px[1], px[0], px[3]],
                6 => unpremultiply([px[2], px[1], px[0], px[3]]),
                13 => [px[0], px[1], px[2], 255],
                29 => [px[2], px[1], px[0], 255],
                16 => [px[0], px[1], px[2], 255],
                17 => [px[0], px[1], px[2], px[3]],
                18 => unpremultiply([px[0], px[1], px[2], px[3]]),
                19..=22 => {
                    // 10 bits per channel: BGR30 (19, 20) and RGB30 (21, 22).
                    let v = u32::from_le_bytes([px[0], px[1], px[2], px[3]]);
                    let c = |shift: u32| ((v >> shift) & 0x3ff) as u16;
                    let to8 = |x: u16| (x >> 2) as u8;
                    let (low, mid, high) = (to8(c(0)), to8(c(10)), to8(c(20)));
                    if format <= 20 {
                        [low, mid, high, 255]
                    } else {
                        [high, mid, low, 255]
                    }
                }
                // 16 bits per channel: keep the high bytes.
                25 => [px[1], px[3], px[5], 255],
                26 => [px[1], px[3], px[5], px[7]],
                _ => unpremultiply([px[1], px[3], px[5], px[7]]),
            };
            out.extend_from_slice(&rgba);
        }
    }
    RgbaImage::from_raw(width, height, out).context("image buffer size mismatch")
}

fn unpremultiply([r, g, b, a]: [u8; 4]) -> [u8; 4] {
    if a == 0 || a == 255 {
        return [r, g, b, a];
    }
    let f = |c: u8| ((c as u32 * 255 + a as u32 / 2) / a as u32).min(255) as u8;
    [f(r), f(g), f(b), a]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_bgrx_with_padding() {
        let raw = [3, 2, 1, 0, 9, 9, 9, 9];
        let img = convert(&raw, 1, 1, 8, 4).unwrap();
        assert_eq!(img.get_pixel(0, 0).0, [1, 2, 3, 255]);
    }

    #[test]
    fn rejects_short_stride() {
        assert!(convert(&[0; 4], 2, 1, 4, 4).is_err());
    }
}
