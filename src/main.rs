mod app;
mod db;
mod tab;

fn main() -> eframe::Result<()> {
    // .env opzionale: le variabili ORA_* possono arrivare anche dall'ambiente.
    dotenvy::dotenv().ok();

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1150.0, 720.0]),
        ..Default::default()
    };

    eframe::run_native(
        "Rust SQL Client",
        options,
        Box::new(|cc| Ok(Box::new(app::SqlClientApp::new(cc)))),
    )
}
