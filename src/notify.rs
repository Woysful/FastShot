use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use anyhow::Result;
use zbus::blocking::connection::Builder;
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::Value;

use crate::reveal;

/// A stuck notification service must not keep the process hanging.
const TIMEOUT: Duration = Duration::from_secs(2);
/// Upper bound for waiting on a notification whose closing we never hear of.
const MAX_WAIT: Duration = Duration::from_secs(600);

const SERVICE: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

fn connect() -> zbus::Result<Connection> {
    Builder::session().and_then(|builder| builder.method_timeout(TIMEOUT).build())
}

fn send(
    bus: &Connection,
    summary: &str,
    body: &str,
    image: Option<&Path>,
    actions: &[&str],
    expire_ms: i32,
) -> zbus::Result<u32> {
    let mut hints: HashMap<&str, Value> = HashMap::new();
    if let Some(path) = image {
        hints.insert("image-path", path.display().to_string().into());
    }
    bus.call_method(
        Some(SERVICE),
        PATH,
        Some(SERVICE),
        "Notify",
        &(
            "FastShot",
            0u32,
            "camera-photo",
            summary,
            body,
            actions,
            hints,
            expire_ms,
        ),
    )?
    .body()
    .deserialize()
}

/// Desktop notification; failures are only logged.
pub fn show(summary: &str, body: &str, image: Option<&Path>) {
    let result = connect().and_then(|bus| send(&bus, summary, body, image, &[], 4000));
    if let Err(e) = result {
        eprintln!("fastshot: {summary}: {body} ({e})");
    }
}

/// Announces a saved screenshot with an "Open folder" button and waits until the
/// notification is used or gone. Runs in its own process.
pub fn saved(path: &Path) -> Result<()> {
    std::thread::spawn(|| {
        std::thread::sleep(MAX_WAIT);
        std::process::exit(0);
    });

    let bus = connect()?;
    // Listen before sending, so that a quick click cannot be missed.
    let signals = Proxy::new(&bus, SERVICE, PATH, SERVICE)?.receive_all_signals()?;
    let text = path.display().to_string();
    let id = send(&bus, "Saved", &text, Some(path), &["open", "Open folder"], 8000)?;

    let mut token = None;
    for signal in signals {
        let header = signal.header();
        let Some(member) = header.member() else { continue };
        match member.as_str() {
            // Sent just before the action, so that we may raise a window.
            "ActivationToken" => {
                if let Ok((other, value)) = signal.body().deserialize::<(u32, String)>()
                    && other == id
                {
                    token = Some(value);
                }
            }
            "ActionInvoked" => {
                if let Ok((other, action)) = signal.body().deserialize::<(u32, String)>()
                    && other == id
                    && action == "open"
                {
                    return reveal::show_in_folder(path, token.as_deref());
                }
            }
            "NotificationClosed" => {
                if let Ok((other, _)) = signal.body().deserialize::<(u32, u32)>()
                    && other == id
                {
                    break;
                }
            }
            _ => {}
        }
    }
    Ok(())
}
