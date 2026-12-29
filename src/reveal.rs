//! Shows a saved screenshot in the file manager.

use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result};
use zbus::blocking::connection::Builder;

/// Starting the file manager may take a moment, but must never hang for good.
const TIMEOUT: Duration = Duration::from_secs(5);

/// Opens the folder with `path` selected. `token` lets the new window take focus.
pub fn show_in_folder(path: &Path, token: Option<&str>) -> Result<()> {
    let shown = Builder::session()
        .and_then(|builder| builder.method_timeout(TIMEOUT).build())
        .and_then(|bus| {
            bus.call_method(
                Some("org.freedesktop.FileManager1"),
                "/org/freedesktop/FileManager1",
                Some("org.freedesktop.FileManager1"),
                "ShowItems",
                &(vec![file_uri(path)], token.unwrap_or_default()),
            )
        });
    if shown.is_ok() {
        return Ok(());
    }

    // No file manager on D-Bus: open the folder without selecting the file.
    let mut open = Command::new("xdg-open");
    open.arg(path.parent().context("the file has no parent directory")?)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    if let Some(token) = token {
        open.env("XDG_ACTIVATION_TOKEN", token);
    }
    open.spawn().context("could not open the folder")?;
    Ok(())
}

fn file_uri(path: &Path) -> String {
    let mut uri = String::from("file://");
    for &byte in path.as_os_str().as_bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~/".contains(&byte) {
            uri.push(byte as char);
        } else {
            uri.push_str(&format!("%{byte:02X}"));
        }
    }
    uri
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uris_escape_everything_special() {
        let uri = file_uri(Path::new("/home/a/My Shots/é#1?%.png"));
        assert_eq!(uri, "file:///home/a/My%20Shots/%C3%A9%231%3F%25.png");
    }
}
