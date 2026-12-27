use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use zbus::blocking::connection::Builder;
use zbus::zvariant::Value;

/// A stuck notification service must not keep the process hanging.
const TIMEOUT: Duration = Duration::from_secs(2);

/// Desktop notification; failures are only logged.
pub fn show(summary: &str, body: &str, image: Option<&Path>) {
    let mut hints: HashMap<&str, Value> = HashMap::new();
    if let Some(path) = image {
        hints.insert("image-path", path.display().to_string().into());
    }
    let connection = Builder::session().and_then(|builder| builder.method_timeout(TIMEOUT).build());
    let result = connection.and_then(|bus| {
        bus.call_method(
            Some("org.freedesktop.Notifications"),
            "/org/freedesktop/Notifications",
            Some("org.freedesktop.Notifications"),
            "Notify",
            &(
                "FastShot",
                0u32,
                "camera-photo",
                summary,
                body,
                Vec::<&str>::new(),
                hints,
                4000i32,
            ),
        )
    });
    if let Err(e) = result {
        eprintln!("fastshot: {summary}: {body} ({e})");
    }
}
