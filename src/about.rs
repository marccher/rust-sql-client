use rust_i18n::t;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const REPO: &str = env!("CARGO_PKG_REPOSITORY");

#[derive(Default)]
pub struct About {
    open: bool,
    icon: Option<egui::TextureHandle>,
}

impl About {
    pub fn open(&mut self) {
        self.open = true;
    }

    pub fn show(&mut self, ctx: &egui::Context) {
        if !self.open {
            return;
        }
        let icon = self.icon.get_or_insert_with(|| {
            let icon = eframe::icon_data::from_png_bytes(include_bytes!("../icon-512.png")).unwrap_or_default();
            let image = egui::ColorImage::from_rgba_unmultiplied(
                [icon.width as usize, icon.height as usize],
                &icon.rgba,
            );
            ctx.load_texture("about_icon", image, egui::TextureOptions::LINEAR)
        });
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::new("about_dialog")).show(ctx, |ui| {
            ui.set_max_width(340.0);
            // Sovrapposta all'angolo: non occupa spazio nel layout
            let corner = egui::Rect::from_min_size(
                egui::pos2(ui.max_rect().right() - 22.0, ui.max_rect().top() - 4.0),
                egui::vec2(22.0, 22.0),
            );
            close = ui
                .put(corner, egui::Button::new(egui::RichText::new("×").size(20.0)).frame(false))
                .on_hover_text(t!("about.close"))
                .clicked();
            ui.vertical_centered(|ui| {
                ui.add(egui::Image::new(&*icon).fit_to_exact_size(egui::vec2(96.0, 96.0)));
                ui.heading("Rust SQL Client");
                ui.label(t!("about.version", v = VERSION));
                ui.hyperlink(REPO);
            });
        });
        if close || modal.should_close() {
            self.open = false;
        }
    }
}
