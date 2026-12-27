//! `fastshot config`: a small settings window.

use eframe::egui::{self, Color32, Ui};

use crate::config::{Config, Format};
use crate::template::{self, Vars};

struct Settings {
    config: Config,
    status: String,
}

impl eframe::App for Settings {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ui, |ui| {
            let c = &mut self.config;
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.label("Папка для скриншотов");
            ui.add(egui::TextEdit::singleline(&mut c.save_dir).desired_width(f32::INFINITY));
            ui.label("Шаблон имени файла");
            ui.add(egui::TextEdit::singleline(&mut c.filename_template).desired_width(f32::INFINITY));
            let preview = Vars {
                time: chrono::Local::now(),
                title: "Заголовок окна".into(),
                app: "app".into(),
                mode: "area",
                width: 1280,
                height: 720,
                counter: crate::output::next_counter(),
            }
            .render(&c.filename_template);
            ui.colored_label(
                Color32::from_rgb(255, 178, 36),
                format!("{}.{}", preview.display(), c.format.extension()),
            );
            ui.weak(template::HELP);
            ui.separator();
            ui.horizontal(|ui| {
                ui.label("Формат");
                egui::ComboBox::from_id_salt("format")
                    .selected_text(c.format.extension())
                    .show_ui(ui, |ui| {
                        for f in Format::ALL {
                            ui.selectable_value(&mut c.format, f, f.extension());
                        }
                    });
            });
            let lossy = matches!(c.format, Format::Jpg | Format::Webp | Format::Avif);
            ui.add_enabled(lossy, egui::Slider::new(&mut c.quality, 1..=100).text("Качество"));
            if c.format == Format::Webp {
                ui.weak("100 — без потерь");
            } else if !lossy {
                ui.weak("Формат без потерь: качество не применяется");
            }
            ui.checkbox(&mut c.include_cursor, "Захватывать курсор");
            ui.checkbox(&mut c.window_decorations, "Рамка окна в режиме «окно»");
            ui.checkbox(&mut c.window_shadow, "Тень окна в режиме «окно»");
            ui.checkbox(&mut c.notify, "Уведомления");
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Сохранить настройки").clicked() {
                    self.status = match self.config.save() {
                        Ok(()) => "Сохранено".into(),
                        Err(e) => format!("Не сохранено: {e:#}"),
                    };
                }
                ui.label(&self.status);
            });
        });
    }
}

pub fn run(config: Config) -> anyhow::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_app_id(crate::APP_ID)
            .with_title("FastShot — настройки")
            .with_inner_size([560.0, 560.0]),
        ..Default::default()
    };
    eframe::run_native(
        "FastShot",
        options,
        Box::new(|_| {
            Ok(Box::new(Settings {
                config,
                status: String::new(),
            }))
        }),
    )
    .map_err(|e| anyhow::anyhow!("{e}"))
}
