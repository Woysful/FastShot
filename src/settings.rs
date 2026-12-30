//! `fastshot config`: the settings window.

use std::path::PathBuf;
use std::sync::mpsc;

use eframe::egui::{
    self, Align, Color32, CornerRadius, Frame, Layout, Margin, Response, RichText, Sense, Stroke, Ui, vec2,
};

use crate::config::{Config, Format};
use crate::editor::Loupe;
use crate::template::Vars;
use crate::theme::{self, BORDER, INK, MUTED, PANEL};

/// Template tokens offered as buttons, with their tooltips.
const TOKENS: [(&str, &str); 14] = [
    ("<yyyy>", "Year"),
    ("<MM>", "Month"),
    ("<dd>", "Day"),
    ("<HH>", "Hour"),
    ("<mm>", "Minute"),
    ("<ss>", "Second"),
    ("<title>", "Window title"),
    ("<app>", "Application"),
    ("<mode>", "Capture mode"),
    ("<w>", "Width"),
    ("<h>", "Height"),
    ("<####>", "Counter; the number of # sets the width"),
    ("<unix>", "Unix timestamp"),
    ("/", "Sub-directory"),
];

const SHORTCUTS: [(&str, &str); 6] = [
    ("Capture a region", "/usr/bin/fastshot"),
    ("Capture the current screen", "/usr/bin/fastshot screen"),
    ("Capture all screens", "/usr/bin/fastshot all"),
    ("Capture the active window", "/usr/bin/fastshot window"),
    ("Pick a window", "/usr/bin/fastshot pick"),
    ("Open settings", "/usr/bin/fastshot config"),
];

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Saving,
    Capture,
    Editor,
    Shortcuts,
}

struct Settings {
    config: Config,
    saved: Config,
    page: Page,
    error: Option<String>,
    /// Why the config file could not be read; defaults are shown instead.
    broken: Option<String>,
    /// Set while the folder dialog is open.
    folder: Option<mpsc::Receiver<Option<PathBuf>>>,
}

fn card(ui: &mut Ui, title: &str, content: impl FnOnce(&mut Ui)) {
    Frame::new()
        .fill(PANEL)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(title).size(15.0).strong());
            ui.add_space(6.0);
            content(ui);
        });
    ui.add_space(6.0);
}

fn hint(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(12.5).color(MUTED));
}

fn switch(ui: &mut Ui, on: &mut bool) -> Response {
    let (rect, mut response) = ui.allocate_exact_size(vec2(40.0, 22.0), Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    let t = ui.ctx().animate_bool(response.id, *on);
    let track = if *on { theme::accent() } else { BORDER };
    ui.painter().rect_filled(rect, 11.0, track);
    let x = egui::lerp(rect.left() + 11.0..=rect.right() - 11.0, t);
    let knob = if *on { theme::on_accent() } else { Color32::WHITE };
    ui.painter().circle_filled(egui::pos2(x, rect.center().y), 8.0, knob);
    response
}

fn toggle_row(ui: &mut Ui, on: &mut bool, title: &str, description: &str) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(title);
            hint(ui, description);
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| switch(ui, on));
    });
    ui.add_space(4.0);
}

fn primary_button(ui: &mut Ui, enabled: bool, text: &str) -> bool {
    let button = egui::Button::new(RichText::new(text).color(theme::on_accent()).strong())
        .fill(theme::accent())
        .min_size(vec2(96.0, 32.0));
    ui.add_enabled(enabled, button).clicked()
}

fn nav_item(ui: &mut Ui, selected: bool, text: &str) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
    let fill = if selected {
        theme::accent().gamma_multiply(0.18)
    } else if response.hovered() {
        BORDER.gamma_multiply(0.5)
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, 9.0, fill);
    ui.painter().text(
        rect.left_center() + vec2(14.0, 0.0),
        egui::Align2::LEFT_CENTER,
        text,
        egui::FontId::proportional(14.5),
        if selected { theme::accent_text() } else { INK },
    );
    response.clicked()
}

/// Crop-mark logo next to the application name.
fn logo(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::hover());
    let r = rect.shrink(3.0);
    let stroke = Stroke::new(2.5, theme::accent());
    for (corner, dx, dy) in [
        (r.left_top(), 6.0, 6.0),
        (r.right_top(), -6.0, 6.0),
        (r.right_bottom(), -6.0, -6.0),
        (r.left_bottom(), 6.0, -6.0),
    ] {
        let points = vec![corner + vec2(dx, 0.0), corner, corner + vec2(0.0, dy)];
        ui.painter().add(egui::Shape::line(points, stroke));
    }
}

/// Shows paths inside the home directory as `~/…`.
fn tilde(path: &std::path::Path) -> String {
    match dirs::home_dir().and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

impl Settings {
    fn browse(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let future = rfd::AsyncFileDialog::new()
            .set_title("Choose the screenshot folder")
            .set_directory(self.config.save_dir())
            .set_parent(frame)
            .pick_folder();
        let (sender, receiver) = mpsc::channel();
        let ctx = ctx.clone();
        // The dialog runs elsewhere, so this window keeps repainting.
        std::thread::spawn(move || {
            let folder = pollster::block_on(future).map(|f| f.path().to_path_buf());
            let _ = sender.send(folder);
            ctx.request_repaint();
        });
        self.folder = Some(receiver);
    }

    fn save(&mut self) {
        // Never replace a file we could not read without keeping a copy.
        let backup = if self.broken.is_some() {
            Config::backup()
        } else {
            Ok(())
        };
        match backup.and_then(|()| self.config.save()) {
            Ok(()) => {
                self.broken = None;
                self.saved = self.config.clone();
                self.error = None;
            }
            Err(e) => self.error = Some(format!("Could not save: {e:#}")),
        }
    }

    fn saving_page(&mut self, ui: &mut Ui, frame: &eframe::Frame) {
        card(ui, "Save location", |ui| {
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add_enabled(self.folder.is_none(), egui::Button::new("Browse…"))
                        .clicked()
                    {
                        self.browse(ui.ctx(), frame);
                    }
                    let edit = egui::TextEdit::singleline(&mut self.config.save_dir).margin(vec2(10.0, 7.0));
                    ui.add(edit.desired_width(ui.available_width()));
                });
            });
            ui.add_space(6.0);
            toggle_row(
                ui,
                &mut self.config.open_folder,
                "Open folder after saving",
                "Shows the new file in the file manager.",
            );
        });

        let c = &mut self.config;
        card(ui, "File name", |ui| {
            let edit = egui::TextEdit::singleline(&mut c.filename_template).margin(vec2(10.0, 7.0));
            ui.add(edit.desired_width(f32::INFINITY));
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(5.0, 5.0);
                ui.spacing_mut().button_padding = vec2(7.0, 2.0);
                ui.spacing_mut().interact_size.y = 22.0;
                for (token, meaning) in TOKENS {
                    let chip = egui::Button::new(RichText::new(token).monospace().size(12.0));
                    if ui.add(chip).on_hover_text(meaning).clicked() {
                        c.filename_template.push_str(token);
                    }
                }
            });
            let preview = Vars {
                time: chrono::Local::now(),
                title: "Window title".into(),
                app: "app".into(),
                mode: "area",
                width: 1280,
                height: 720,
                counter: crate::output::next_counter(),
            }
            .render(&c.filename_template);
            ui.add_space(2.0);
            hint(ui, "Preview");
            let name = format!("{}.{}", preview.display(), c.format.extension());
            ui.label(RichText::new(name).monospace().color(theme::accent_text()));
        });

        card(ui, "Image format", |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for format in Format::ALL {
                    let selected = c.format == format;
                    let color = if selected { theme::on_accent() } else { INK };
                    let text = RichText::new(format.extension().to_uppercase()).color(color);
                    let mut button = egui::Button::new(text);
                    if selected {
                        button = button.fill(theme::accent());
                    }
                    if ui.add(button).clicked() {
                        c.format = format;
                    }
                }
            });
            ui.add_space(4.0);
            let lossy = matches!(c.format, Format::Jpg | Format::Webp | Format::Avif);
            ui.add_enabled_ui(lossy, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Quality");
                    ui.spacing_mut().slider_width = 260.0;
                    ui.add(egui::Slider::new(&mut c.quality, 1..=100));
                });
            });
            hint(
                ui,
                match c.format {
                    Format::Webp => "100 is lossless.",
                    Format::Jpg | Format::Avif => "Higher quality means larger files.",
                    _ => "This format is lossless, so quality does not apply.",
                },
            );
        });
    }

    fn capture_page(&mut self, ui: &mut Ui) {
        let c = &mut self.config;
        card(ui, "Screen", |ui| {
            toggle_row(
                ui,
                &mut c.region_all_screens,
                "Select across all monitors",
                "Region capture covers every monitor, wherever the pointer is.",
            );
            toggle_row(
                ui,
                &mut c.include_cursor,
                "Mouse cursor",
                "Include the pointer in screenshots.",
            );
        });
        card(ui, "Window mode", |ui| {
            toggle_row(
                ui,
                &mut c.window_decorations,
                "Decorations",
                "Keep the title bar and frame.",
            );
            toggle_row(
                ui,
                &mut c.window_shadow,
                "Shadow",
                "Keep the drop shadow around the window.",
            );
        });
        card(ui, "Feedback", |ui| {
            toggle_row(
                ui,
                &mut c.notify,
                "Notifications",
                "Tell me when a screenshot is copied or saved.",
            );
        });
    }

    fn editor_page(&mut self, ui: &mut Ui) {
        let c = &mut self.config;
        card(ui, "Accent colour", |ui| {
            let current = theme::parse(&c.accent_color);
            ui.horizontal(|ui| {
                for (name, hex) in theme::PRESETS {
                    let (rect, response) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::click());
                    ui.painter().circle_filled(rect.center(), 11.0, theme::parse(hex));
                    if current == theme::parse(hex) {
                        ui.painter().circle_stroke(rect.center(), 14.5, Stroke::new(2.0, INK));
                    }
                    if response.on_hover_text(name).clicked() {
                        c.accent_color = hex.into();
                    }
                }
            });
            ui.horizontal(|ui| {
                let mut custom = current;
                if ui.color_edit_button_srgba(&mut custom).changed() {
                    c.accent_color = theme::to_hex(custom);
                }
                hint(ui, "Custom colour");
            });
        });
        card(ui, "Magnifier", |ui| {
            toggle_row(
                ui,
                &mut c.magnifier,
                "Show magnifier",
                "Zoomed pixels and colour under the pointer.",
            );
            ui.add_enabled_ui(c.magnifier, |ui| {
                ui.spacing_mut().slider_width = 240.0;
                ui.add(
                    egui::Slider::new(&mut c.magnifier_zoom, Loupe::ZOOM)
                        .text("Zoom")
                        .max_decimals(1),
                );
                ui.add(
                    egui::Slider::new(&mut c.magnifier_size, Loupe::SIZE)
                        .text("Size")
                        .max_decimals(0),
                );
            });
            hint(
                ui,
                "In the editor: Z toggles it, Ctrl+wheel changes the zoom, Alt+wheel the size.",
            );
        });
    }

    fn shortcuts_page(&mut self, ui: &mut Ui) {
        card(ui, "Assign keys in KDE", |ui| {
            hint(
                ui,
                "System Settings > Keyboard > Shortcuts > FastShot. If FastShot is not listed, log out and back in, \
                 or use Add New → Command and paste a command from below. Free the Print key in Spectacle first.",
            );
            ui.add_space(6.0);
            if primary_button(ui, true, "Open KDE shortcut settings")
                && let Err(e) = std::process::Command::new("systemsettings").arg("kcm_keys").spawn()
            {
                self.error = Some(format!("Could not open System Settings: {e}"));
            }
        });
        card(ui, "Commands", |ui| {
            for (action, command) in SHORTCUTS {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(action);
                        ui.label(RichText::new(command).monospace().size(12.5).color(MUTED));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Copy").clicked() {
                            ui.ctx().copy_text(command.to_owned());
                        }
                    });
                });
                ui.add_space(4.0);
            }
        });
    }
}

impl eframe::App for Settings {
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        // Preview a newly picked accent straight away.
        let accent = theme::parse(&self.config.accent_color);
        if accent != theme::accent() {
            theme::apply(ui.ctx(), accent);
        }
        if let Some(receiver) = &self.folder {
            match receiver.try_recv() {
                Ok(folder) => {
                    if let Some(folder) = folder {
                        self.config.save_dir = tilde(&folder);
                    }
                    self.folder = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => self.folder = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::S)) {
            self.save();
        }

        let bar = Frame::new().fill(PANEL).inner_margin(Margin::symmetric(20, 12));
        egui::Panel::bottom("actions").frame(bar).show(ui, |ui| {
            let dirty = self.config != self.saved;
            ui.horizontal(|ui| {
                match &self.error {
                    Some(error) => ui.colored_label(Color32::from_rgb(255, 99, 99), error),
                    None if self.broken.is_some() => ui.colored_label(theme::accent_text(), "Not saved yet"),
                    None if dirty => ui.colored_label(theme::accent_text(), "Unsaved changes"),
                    None => ui.colored_label(MUTED, "All changes saved"),
                };
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if primary_button(ui, dirty || self.broken.is_some(), "Save") {
                        self.save();
                    }
                    if ui.button("Restore defaults").clicked() {
                        self.config = Config::default();
                    }
                });
            });
        });

        let side = Frame::new().fill(PANEL).inner_margin(Margin::same(14));
        egui::Panel::left("navigation")
            .frame(side)
            .exact_size(176.0)
            .resizable(false)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    logo(ui);
                    ui.label(RichText::new("FastShot").size(18.0).strong());
                });
                ui.add_space(16.0);
                let pages = [
                    (Page::Saving, "Saving"),
                    (Page::Capture, "Capture"),
                    (Page::Editor, "Editor"),
                    (Page::Shortcuts, "Shortcuts"),
                ];
                for (page, name) in pages {
                    if nav_item(ui, self.page == page, name) {
                        self.page = page;
                    }
                }
                ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
                    hint(ui, concat!("Version ", env!("CARGO_PKG_VERSION")));
                });
            });

        let body = Frame::new().fill(theme::BACKGROUND).inner_margin(Margin::same(20));
        egui::CentralPanel::default().frame(body).show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                if let Some(problem) = &self.broken {
                    card(ui, "Your config file has an error", |ui| {
                        hint(
                            ui,
                            "Default values are shown. Saving replaces the file and keeps a copy as \
                                 config.toml.bak.",
                        );
                        ui.label(RichText::new(problem).monospace().size(12.0));
                    });
                }
                match self.page {
                    Page::Saving => self.saving_page(ui, frame),
                    Page::Capture => self.capture_page(ui),
                    Page::Editor => self.editor_page(ui),
                    Page::Shortcuts => self.shortcuts_page(ui),
                }
            });
        });
    }
}

pub fn run(config: Config, broken: Option<String>) -> anyhow::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_app_id(crate::APP_ID)
            .with_title("FastShot Settings")
            .with_inner_size([780.0, 640.0])
            .with_min_inner_size([700.0, 460.0]),
        ..Default::default()
    };
    let accent = theme::parse(&config.accent_color);
    let app = Settings {
        saved: config.clone(),
        config,
        page: Page::Saving,
        error: None,
        broken,
        folder: None,
    };
    eframe::run_native(
        "FastShot",
        options,
        Box::new(|cc| {
            theme::apply(&cc.egui_ctx, accent);
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| anyhow::anyhow!("{e}"))
}
