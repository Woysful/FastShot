use std::fs;
use std::path::PathBuf;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    #[default]
    Png,
    #[serde(alias = "jpeg")]
    Jpg,
    Webp,
    Avif,
    Bmp,
    Tiff,
    Qoi,
}

impl Format {
    pub const ALL: [Format; 7] = [
        Self::Png,
        Self::Jpg,
        Self::Webp,
        Self::Avif,
        Self::Bmp,
        Self::Tiff,
        Self::Qoi,
    ];

    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpg => "jpg",
            Self::Webp => "webp",
            Self::Avif => "avif",
            Self::Bmp => "bmp",
            Self::Tiff => "tiff",
            Self::Qoi => "qoi",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Config {
    pub save_dir: String,
    pub filename_template: String,
    pub format: Format,
    /// 1..=100. Used by jpg, webp (100 = lossless) and avif.
    pub quality: u8,
    pub include_cursor: bool,
    /// Region capture shows every monitor, one editor window on each.
    pub region_all_screens: bool,
    pub window_decorations: bool,
    pub window_shadow: bool,
    pub notify: bool,
    /// Show the file in the file manager after saving.
    pub open_folder: bool,
    /// `#rrggbb`
    pub accent_color: String,
    pub magnifier: bool,
    /// Magnification relative to what is on screen.
    pub magnifier_zoom: f32,
    /// Diameter in logical pixels.
    pub magnifier_size: f32,
}

impl Default for Config {
    fn default() -> Self {
        let pictures = dirs::picture_dir().unwrap_or_else(|| PathBuf::from("~/Pictures"));
        Self {
            save_dir: pictures.join("Screenshots").display().to_string(),
            filename_template: "<yyyy>-<MM>/<title>--<yyyy>-<MM>-<dd>-(<HH>h-<mm>m)".into(),
            format: Format::Png,
            quality: 90,
            include_cursor: false,
            region_all_screens: false,
            window_decorations: true,
            window_shadow: false,
            notify: true,
            open_folder: false,
            accent_color: crate::theme::DEFAULT_ACCENT.into(),
            magnifier: false,
            magnifier_zoom: 4.0,
            magnifier_size: 180.0,
        }
    }
}

impl Config {
    pub fn path() -> Result<PathBuf> {
        Ok(dirs::config_dir()
            .context("no config directory")?
            .join("fastshot/config.toml"))
    }

    /// Loads the config, creating it with defaults on first run.
    pub fn load() -> Result<Self> {
        let path = Self::path()?;
        match fs::read_to_string(&path) {
            Ok(text) => toml::from_str(&text).with_context(|| format!("invalid {}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let config = Self::default();
                config.save()?;
                Ok(config)
            }
            Err(e) => Err(e).with_context(|| format!("cannot read {}", path.display())),
        }
    }

    /// Keeps a copy of the current file before it gets replaced.
    pub fn backup() -> Result<()> {
        let path = Self::path()?;
        let copy = path.with_extension("toml.bak");
        fs::copy(&path, &copy).with_context(|| format!("cannot back up to {}", copy.display()))?;
        Ok(())
    }

    pub fn save(&self) -> Result<()> {
        let path = Self::path()?;
        fs::create_dir_all(path.parent().context("bad config path")?)?;
        fs::write(&path, toml::to_string_pretty(self)?)?;
        Ok(())
    }

    pub fn save_dir(&self) -> PathBuf {
        match (self.save_dir.strip_prefix("~/"), dirs::home_dir()) {
            (Some(rest), Some(home)) => home.join(rest),
            _ => PathBuf::from(&self.save_dir),
        }
    }
}
