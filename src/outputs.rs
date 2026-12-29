//! Monitor layout, needed to put one editor window on each monitor.

use anyhow::Result;
use eframe::egui::{Rect, pos2, vec2};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_output::WlOutput, wl_registry::WlRegistry};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};
use wayland_protocols::xdg::xdg_output::zv1::client::zxdg_output_manager_v1::ZxdgOutputManagerV1;
use wayland_protocols::xdg::xdg_output::zv1::client::zxdg_output_v1::{self, ZxdgOutputV1};

/// Position and size of a monitor in the compositor's logical coordinates.
#[derive(Clone, Copy, Default, Debug)]
pub struct Output {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// A monitor and the part of the all-monitors screenshot that it shows.
#[derive(Clone, Copy, Debug)]
pub struct Screen {
    /// Index for `ViewportBuilder::with_monitor`.
    pub monitor: usize,
    /// In image pixels.
    pub rect: Rect,
}

struct State(Vec<Output>);

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: <WlRegistry as Proxy>::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlOutput, ()> for State {
    fn event(_: &mut Self, _: &WlOutput, _: <WlOutput as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
    }
}

impl Dispatch<ZxdgOutputManagerV1, ()> for State {
    fn event(
        _: &mut Self,
        _: &ZxdgOutputManagerV1,
        _: <ZxdgOutputManagerV1 as Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZxdgOutputV1, usize> for State {
    fn event(
        state: &mut Self,
        _: &ZxdgOutputV1,
        event: zxdg_output_v1::Event,
        &index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let output = &mut state.0[index];
        match event {
            zxdg_output_v1::Event::LogicalPosition { x, y } => (output.x, output.y) = (x, y),
            zxdg_output_v1::Event::LogicalSize { width, height } => (output.width, output.height) = (width, height),
            _ => {}
        }
    }
}

/// Monitors in the order in which the windowing library numbers them: the
/// order of the compositor's `wl_output` globals.
pub fn list() -> Result<Vec<Output>> {
    let connection = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<State>(&connection)?;
    let handle = queue.handle();
    let manager: ZxdgOutputManagerV1 = globals.bind(&handle, 1..=3, ())?;
    let names: Vec<(u32, u32)> = globals.contents().with_list(|list| {
        list.iter()
            .filter(|g| g.interface == "wl_output")
            .map(|g| (g.name, g.version.min(4)))
            .collect()
    });
    let mut state = State(vec![Output::default(); names.len()]);
    for (index, (name, version)) in names.into_iter().enumerate() {
        let output: WlOutput = globals.registry().bind(name, version, &handle, ());
        manager.get_xdg_output(&output, &handle, index);
    }
    queue.roundtrip(&mut state)?;
    Ok(state.0)
}

/// Maps every monitor into an image of the whole desktop.
pub fn screens(outputs: &[Output], image_width: u32, image_height: u32) -> Vec<Screen> {
    let bounds = outputs
        .iter()
        .map(|o| Rect::from_min_size(pos2(o.x as f32, o.y as f32), vec2(o.width as f32, o.height as f32)))
        .collect::<Vec<_>>();
    let union = bounds.iter().fold(Rect::NOTHING, |all, r| all.union(*r));
    if outputs.len() < 2 || bounds.iter().any(|r| !r.is_positive()) {
        return Vec::new();
    }
    // The screenshot is rendered at one scale for the whole desktop.
    let (sx, sy) = (image_width as f32 / union.width(), image_height as f32 / union.height());
    if (sx - sy).abs() > 0.01 * sx {
        return Vec::new();
    }
    bounds
        .iter()
        .enumerate()
        .map(|(monitor, r)| {
            let min = ((r.min - union.min) * sx).round().to_pos2();
            let size = (r.size() * sx).round();
            Screen {
                monitor,
                rect: Rect::from_min_size(min, size),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output(x: i32, y: i32, width: i32, height: i32) -> Output {
        Output { x, y, width, height }
    }

    #[test]
    fn maps_monitors_into_a_scaled_desktop_image() {
        let outputs = [output(1920, 0, 2560, 1440), output(0, 360, 1920, 1080)];
        let screens = screens(&outputs, 8960, 2880);
        assert_eq!(
            screens[0].rect,
            Rect::from_min_size(pos2(3840.0, 0.0), vec2(5120.0, 2880.0))
        );
        assert_eq!(
            screens[1].rect,
            Rect::from_min_size(pos2(0.0, 720.0), vec2(3840.0, 2160.0))
        );
        assert_eq!(screens[1].monitor, 1);
    }

    #[test]
    fn refuses_layouts_that_do_not_match_the_image() {
        assert!(screens(&[output(0, 0, 100, 100)], 100, 100).is_empty());
        assert!(screens(&[output(0, 0, 100, 100), output(100, 0, 100, 100)], 300, 100).is_empty());
    }
}
