// Su Windows niente finestra console
#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

rust_i18n::i18n!("locales", fallback = "en");

mod app;
mod conn_dialog;
mod connections;
mod completion;
mod completion_ui;
mod schema;
mod schema_edit;
mod db;
mod edit;
mod editor_tools;
mod export;
mod find_bar;
mod navigator;
mod object_sql;
mod snippets;
mod sql_split;
mod tab;
mod tree;
mod view;
mod workspace;




fn main() -> eframe::Result<()> {
    // .env opzionale: alla prima esecuzione le variabili ORA_* vengono importate
    // come connessione salvata; poi si gestisce tutto dalla finestra Connessioni.
    dotenvy::dotenv().ok();

    let mut viewport = egui::ViewportBuilder::default().with_inner_size([1150.0, 720.0]);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../icon.png")) {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    // let options = eframe::NativeOptions {
    //     viewport: egui::ViewportBuilder::default().with_inner_size([1150.0, 720.0]),
    //     ..Default::default()
    // };

    eframe::run_native(
        "Rust SQL Client",
        options,
        Box::new(|cc| Ok(Box::new(app::SqlClientApp::new(cc)))),
    )
}
