use crate::connections::Store;
use crate::schema::{Loaded, Schema};
use std::collections::HashMap;

pub enum NavAction {
    Select(u64),
    Connect(u64),
    Refresh(u64),
    NewConnection,
    EditConnection(u64),
    NewEditor(u64, Option<String>),
    OpenObject {
        conn: u64,
        object_type: &'static str,
        name: String,
    },
}

#[derive(Default)]
pub struct NavState {
    pub filter: String,
    pub selected_conn: Option<u64>,
}

/// (tipo Oracle, etichetta, icona)
pub const CATEGORIES: &[(&str, &str, &str)] = &[
    ("TABLE", "Tabelle", "■"),
    ("VIEW", "Viste", "👓"),
    ("MATERIALIZED VIEW", "Viste materializzate", "📊"),
    ("SEQUENCE", "Sequenze", "№"),
    ("FUNCTION", "Funzioni", "ƒ"),
    ("PROCEDURE", "Procedure", "⚙"),
    ("PACKAGE", "Package", "▣"),
    ("TRIGGER", "Trigger", "⚡"),
    ("TYPE", "Tipi", "T"),
];

pub fn show(
    ui: &mut egui::Ui,
    store: &Store,
    sessions: &HashMap<u64, Schema>,
    errors: &HashMap<u64, String>,
    nav: &mut NavState,
    actions: &mut Vec<NavAction>,
) {
    let ctx = ui.ctx().clone();
    ui.horizontal(|ui| {
        ui.strong("Navigatore");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.small_button("＋").on_hover_text("Nuova connessione").clicked() {
                actions.push(NavAction::NewConnection);
            }
            if let Some(id) = nav.selected_conn
                && ui.small_button("SQL").on_hover_text("Nuovo editor SQL").clicked()
            {
                actions.push(NavAction::NewEditor(id, None));
            }
        });
    });
    ui.add(
        egui::TextEdit::singleline(&mut nav.filter)
            .hint_text("Filtro oggetti…")
            .desired_width(f32::INFINITY),
    );
    ui.separator();
    let filter = nav.filter.trim().to_uppercase();

    egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
        // Niente a-capo: i nomi lunghi si leggono con lo scroll orizzontale.
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        if store.connections.is_empty() {
            ui.weak("Nessuna connessione. Usa ＋ per crearne una.");
        }
        for conn in &store.connections {
            let id = conn.id;
            let schema = sessions.get(&id);
            let dot = if schema.is_some() { "⏺" } else { "○" };
            let color = if schema.is_some() {
                egui::Color32::from_rgb(0x4c, 0xaf, 0x50)
            } else {
                ui.visuals().text_color()
            };
            let title = egui::RichText::new(format!("{dot} {}", conn.name)).color(color);

            let resp = egui::CollapsingHeader::new(title)
                .id_salt(("nav_conn", id))
                .show(ui, |ui| {
                    if let Some(err) = errors.get(&id) {
                        ui.colored_label(crate::view::palette(ui).error, err.as_str());
                        if ui.button("Riprova").clicked() {
                            actions.push(NavAction::Connect(id));
                        }
                        return;
                    }
                    let Some(schema) = schema else {
                        actions.push(NavAction::Connect(id));
                        ui.spinner();
                        return;
                    };
                    let owner = conn.username.to_uppercase();
                    egui::CollapsingHeader::new(format!("🗄 {owner}"))
                        .id_salt(("nav_schema", id))
                        .default_open(true)
                        .show(ui, |ui| {
                            for (ty, label, icon) in CATEGORIES {
                                category(ui, &ctx, id, schema, ty, label, icon, &filter, actions);
                            }
                        });
                });

            let header = resp.header_response;
            if header.clicked() || header.secondary_clicked() {
                nav.selected_conn = Some(id);
                actions.push(NavAction::Select(id));
            }
            header.context_menu(|ui| {
                if ui.button("Nuovo editor SQL").clicked() {
                    actions.push(NavAction::NewEditor(id, None));
                    ui.close();
                }
                if ui.button("Aggiorna").clicked() {
                    actions.push(NavAction::Refresh(id));
                    ui.close();
                }
                ui.separator();
                if ui.button("Modifica connessione…").clicked() {
                    actions.push(NavAction::EditConnection(id));
                    ui.close();
                }
            });
            if nav.selected_conn == Some(id) {
                ui.painter().rect_stroke(
                    header.rect,
                    2.0,
                    egui::Stroke::new(1.0, ui.visuals().selection.bg_fill),
                    egui::StrokeKind::Inside,
                );
            }
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn category(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    conn: u64,
    schema: &Schema,
    ty: &'static str,
    label: &str,
    icon: &str,
    filter: &str,
    actions: &mut Vec<NavAction>,
) {
    let count = match schema.objects(ctx, ty) {
        Loaded::Ready(names) => {
            Some(names.iter().filter(|n| filter.is_empty() || n.contains(filter)).count())
        }
        _ => None,
    };
    let mut title = egui::text::LayoutJob::default();
    let font = egui::TextStyle::Body.resolve(ui.style());
    title.append(label, 0.0, egui::TextFormat::simple(font.clone(), ui.visuals().text_color()));
    if let Some(n) = count {
        title.append(
            &format!("  {n}"),
            0.0,
            egui::TextFormat::simple(font, ui.visuals().weak_text_color()),
        );
    }
    egui::CollapsingHeader::new(title)
        .id_salt(("nav_cat", conn, ty))
        .show(ui, |ui| match schema.objects(ctx, ty) {
            Loaded::Loading => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.weak("Caricamento…");
                });
            }
            Loaded::Failed(e) => {
                ui.colored_label(crate::view::palette(ui).error, e);
            }
            Loaded::Ready(names) => {
                if names.is_empty() {
                    ui.weak("(vuoto)");
                }
                for name in names.iter().filter(|n| filter.is_empty() || n.contains(filter)) {
                    let resp = ui.selectable_label(false, crate::view::icon_text(ui, icon, name));
                    if resp.double_clicked() {
                        actions.push(NavAction::OpenObject {
                            conn,
                            object_type: ty,
                            name: name.clone(),
                        });
                    }
                    resp.context_menu(|ui| {
                        if ui.button("Apri").clicked() {
                            actions.push(NavAction::OpenObject {
                                conn,
                                object_type: ty,
                                name: name.clone(),
                            });
                            ui.close();
                        }
                        if matches!(ty, "TABLE" | "VIEW" | "MATERIALIZED VIEW")
                            && ui.button("SELECT * in un editor").clicked()
                        {
                            let q = name.replace('"', "\"\"");
                            actions.push(NavAction::NewEditor(
                                conn,
                                Some(format!("SELECT * FROM \"{q}\"")),
                            ));
                            ui.close();
                        }
                        if ui.button("Copia nome").clicked() {
                            ui.ctx().copy_text(name.clone());
                            ui.close();
                        }
                    });
                }
            }
        });
}
