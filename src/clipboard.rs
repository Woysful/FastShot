//! On Wayland the clipboard is served by the process that owns it, so the data
//! disappears when that process exits. We therefore hand the image to a small
//! detached copy of ourselves which lives until something else is copied.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};
use wl_clipboard_rs::copy::{MimeType, Options, Source};

pub const SERVE_ARG: &str = "serve-clipboard";

/// Returns only after the compositor has accepted the new clipboard content.
pub fn copy_png(png: &[u8]) -> Result<()> {
    if std::env::var_os("WAYLAND_DISPLAY").is_none() {
        bail!("copying to the clipboard needs a Wayland session");
    }
    let mut child = Command::new(std::env::current_exe()?)
        .arg(SERVE_ARG)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .process_group(0)
        .spawn()
        .context("could not start the clipboard process")?;
    child.stdin.take().context("no stdin")?.write_all(png)?;
    let mut line = String::new();
    BufReader::new(child.stdout.take().context("no stdout")?).read_line(&mut line)?;
    if line.trim() != "ok" {
        bail!("the image did not reach the clipboard");
    }
    Ok(())
}

/// Body of the detached helper.
pub fn serve() -> Result<()> {
    let mut png = Vec::new();
    std::io::stdin().read_to_end(&mut png)?;
    let mut options = Options::new();
    options.foreground(true);
    let prepared = options.prepare_copy(Source::Bytes(png.into()), MimeType::Specific("image/png".into()))?;
    println!("ok");
    std::io::stdout().flush()?;
    prepared.serve()?;
    Ok(())
}
