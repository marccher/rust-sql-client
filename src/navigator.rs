use crate::connections::Store;
use crate::schema::{Loaded, Schema};
use crate::snippets::{Folder, Snippets, Target};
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
    /// Inserisce il testo nell'editor attivo (o in uno nuovo).
    InsertSql(String),
    SnippetDialog(Target),
    SnippetDelete(Vec<usize>, Option<usize>),
    /// (cartella di origine, indice della query, cartella di destinazione)
    SnippetMove(Vec<usize>, usize, Vec<usize>),
}

#[derive(Default)]
pub struct NavState {
    /// Filtro della sezione Connessioni.
    pub filter: String,
    pub query_filter: String,
    pub query_closed: bool,
    pub conn_closed: bool,
    /// Quota di altezza della sezione Connessioni (sopra) quando sono aperte entrambe.
    pub split: Option<f32>,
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

const HEADER_H: f32 = 26.0;
const HANDLE_H: f32 = 6.0;
const MIN_SECTION: f32 = 80.0;

/// Navigatore diviso in due sezioni indipendenti (Connessioni sopra, Query sotto),
/// ciascuna apribile/chiudibile dal titolo, con l'altezza regolabile da una maniglia.
pub fn show(
    ui: &mut egui::Ui,
    store: &Store,
    snippets: &Snippets,
    sessions: &HashMap<u64, Schema>,
    errors: &HashMap<u64, String>,
    nav: &mut NavState,
    actions: &mut Vec<NavAction>,
) {
    let full = ui.available_rect_before_wrap();
    let (qc, cc) = (nav.query_closed, nav.conn_closed);
    let top_h = match (cc, qc) {
        (false, false) => {
            let h = full.height() * nav.split.unwrap_or(0.6);
            h.clamp(MIN_SECTION, (full.height() - MIN_SECTION - HANDLE_H).max(MIN_SECTION))
        }
        (false, true) => full.height() - HEADER_H,
        (true, _) => HEADER_H,
    };
    let top = egui::Rect::from_min_size(full.min, egui::vec2(full.width(), top_h));
    ui.scope_builder(egui::UiBuilder::new().id_salt("nav_conns").max_rect(top), |ui| {
        connections_section(ui, store, sessions, errors, nav, actions);
    });

    let handle = egui::Rect::from_min_size(egui::pos2(full.min.x, top.max.y), egui::vec2(full.width(), HANDLE_H));
    if !qc && !cc {
        let resp = ui
            .interact(handle, ui.id().with("nav_split"), egui::Sense::drag())
            .on_hover_cursor(egui::CursorIcon::ResizeVertical);
        if resp.dragged() && full.height() > 0.0 {
            nav.split = Some(((top_h + resp.drag_delta().y) / full.height()).clamp(0.1, 0.9));
        }
        ui.painter()
            .hline(full.x_range(), handle.center().y, ui.visuals().widgets.noninteractive.bg_stroke);
    }
    let bottom_min = if !qc && !cc { handle.max.y } else { top.max.y };
    let bottom = egui::Rect::from_min_max(egui::pos2(full.min.x, bottom_min), full.max);
    ui.scope_builder(egui::UiBuilder::new().id_salt("nav_query").max_rect(bottom), |ui| {
        query_section(ui, snippets, nav, actions);
    });
}

/// Titolo cliccabile che apre/chiude la sezione.
/// "+" disegnato a mano: il glifo del font non risulta centrato in verticale nel bottone.
fn plus_button(ui: &mut egui::Ui) -> egui::Response {
    let size = egui::Vec2::splat(ui.spacing().interact_size.y);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let visuals = ui.style().interact(&resp);
    ui.painter().rect(rect, visuals.corner_radius, visuals.weak_bg_fill, visuals.bg_stroke, egui::StrokeKind::Inside);
    let stroke = egui::Stroke::new(1.5, visuals.fg_stroke.color);
    let c = rect.center();
    let r = size.x * 0.25;
    ui.painter().hline(c.x - r..=c.x + r, c.y, stroke);
    ui.painter().vline(c.x, c.y - r..=c.y + r, stroke);
    resp
}

fn section_title(ui: &mut egui::Ui, title: &str, closed: &mut bool) {
    let arrow = if *closed { "⏵" } else { "⏷" };
    let size = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let color = if resp.hovered() { ui.visuals().strong_text_color() } else { ui.visuals().text_color() };
    ui.painter().text(
        rect.left_center(),
        egui::Align2::LEFT_CENTER,
        format!("{arrow} {title}"),
        egui::TextStyle::Button.resolve(ui.style()),
        color,
    );
    if resp.clicked() {
        *closed = !*closed;
    }
}

fn query_section(ui: &mut egui::Ui, snippets: &Snippets, nav: &mut NavState, actions: &mut Vec<NavAction>) {
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if plus_button(ui).on_hover_text("Nuova query").clicked() {
                actions.push(NavAction::SnippetDialog(Target::NewQuery(vec![])));
            }
            if ui.small_button("📁").on_hover_text("Nuova cartella").clicked() {
                actions.push(NavAction::SnippetDialog(Target::NewFolder(vec![])));
            }
            section_title(ui, "Query", &mut nav.query_closed);
        });
    });
    if nav.query_closed {
        return;
    }
    ui.add(
        egui::TextEdit::singleline(&mut nav.query_filter)
            .hint_text("Filtro query…")
            .desired_width(f32::INFINITY),
    );
    ui.separator();
    let filter = nav.query_filter.trim().to_uppercase();
    egui::ScrollArea::both()
        .id_salt("nav_query_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            // Durante il trascinamento di una query serve un bersaglio per la radice.
            if egui::DragAndDrop::has_payload_of_type::<Moving>(ui.ctx()) {
                let r = ui.add(egui::Button::new("⤒ Sposta in cima (radice)").frame(false));
                if r.dnd_hover_payload::<Moving>().is_some() {
                    ui.painter().rect_stroke(
                        r.rect,
                        2.0,
                        egui::Stroke::new(1.5, ui.visuals().selection.bg_fill),
                        egui::StrokeKind::Inside,
                    );
                }
                if let Some(m) = r.dnd_release_payload::<Moving>() {
                    actions.push(NavAction::SnippetMove(m.0.clone(), m.1, vec![]));
                }
            }
            folder_content(ui, &snippets.root, &mut Vec::new(), &filter, actions);
        });
}

fn connections_section(
    ui: &mut egui::Ui,
    store: &Store,
    sessions: &HashMap<u64, Schema>,
    errors: &HashMap<u64, String>,
    nav: &mut NavState,
    actions: &mut Vec<NavAction>,
) {
    let ctx = ui.ctx().clone();
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if plus_button(ui).on_hover_text("Nuova connessione").clicked() {
                actions.push(NavAction::NewConnection);
            }
            if let Some(id) = nav.selected_conn
                && ui.small_button("SQL").on_hover_text("Nuovo editor SQL").clicked()
            {
                actions.push(NavAction::NewEditor(id, None));
            }
            section_title(ui, "Connessioni", &mut nav.conn_closed);
        });
    });
    if nav.conn_closed {
        return;
    }
    ui.add(
        egui::TextEdit::singleline(&mut nav.filter)
            .hint_text("Filtro oggetti…")
            .desired_width(f32::INFINITY),
    );
    ui.separator();
    let filter = nav.filter.trim().to_uppercase();

    egui::ScrollArea::both().id_salt("nav_conn_scroll").auto_shrink([false, false]).show(ui, |ui| {
        // Niente a-capo: i nomi lunghi si leggono con lo scroll orizzontale.
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        if store.connections.is_empty() {
            ui.weak("Nessuna connessione. Usa + per crearne una.");
        }
        for conn in &store.connections {
            let id = conn.id;
            let schema = sessions.get(&id);
            let dot = if schema.is_some() { "⏺" } else { "○" };
            let color = conn.egui_color().unwrap_or_else(|| ui.visuals().text_color());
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

fn matches(q: &crate::snippets::Snippet, filter: &str) -> bool {
    [&q.title, &q.description, &q.sql]
        .iter()
        .any(|t| t.to_uppercase().contains(filter))
}

/// Una cartella contiene qualcosa che corrisponde al filtro (o il suo nome corrisponde).
fn folder_matches(f: &Folder, filter: &str) -> bool {
    f.name.to_uppercase().contains(filter)
        || f.queries.iter().any(|q| matches(q, filter))
        || f.folders.iter().any(|s| folder_matches(s, filter))
}

/// Query trascinata: (cartella di origine, indice).
type Moving = (Vec<usize>, usize);

/// Albero del repertorio: `path` sono gli indici di sottocartella dalla radice.
fn folder_ui(ui: &mut egui::Ui, folder: &Folder, path: &mut Vec<usize>, filter: &str, actions: &mut Vec<NavAction>) {
    // Se il nome della cartella corrisponde si mostra tutto il suo contenuto.
    let filter = if folder.name.to_uppercase().contains(filter) { "" } else { filter };
    let mut header = egui::CollapsingHeader::new(format!("📁 {}", folder.name)).id_salt(("snippet_folder", path.clone()));
    if !filter.is_empty() {
        header = header.open(Some(true));
    }
    let resp = header.show(ui, |ui| folder_content(ui, folder, path, filter, actions));
    let head = resp.header_response;
    if head.dnd_hover_payload::<Moving>().is_some() {
        ui.painter().rect_stroke(
            head.rect,
            2.0,
            egui::Stroke::new(1.5, ui.visuals().selection.bg_fill),
            egui::StrokeKind::Inside,
        );
    }
    if let Some(m) = head.dnd_release_payload::<Moving>() {
        actions.push(NavAction::SnippetMove(m.0.clone(), m.1, path.clone()));
    }
    head.context_menu(|ui| {
        if ui.button("Nuova query…").clicked() {
            actions.push(NavAction::SnippetDialog(Target::NewQuery(path.clone())));
            ui.close();
        }
        if ui.button("Nuova cartella…").clicked() {
            actions.push(NavAction::SnippetDialog(Target::NewFolder(path.clone())));
            ui.close();
        }
        ui.separator();
        if ui.button("Rinomina…").clicked() {
            actions.push(NavAction::SnippetDialog(Target::RenameFolder(path.clone())));
            ui.close();
        }
        if ui.button("Elimina cartella").clicked() {
            actions.push(NavAction::SnippetDelete(path.clone(), None));
            ui.close();
        }
    });
}

/// Sottocartelle e query di una cartella (la radice non ha un nodo proprio).
fn folder_content(ui: &mut egui::Ui, folder: &Folder, path: &mut Vec<usize>, filter: &str, actions: &mut Vec<NavAction>) {
    {
        for (i, sub) in folder.folders.iter().enumerate() {
            if filter.is_empty() || folder_matches(sub, filter) {
                path.push(i);
                folder_ui(ui, sub, path, filter, actions);
                path.pop();
            }
        }
        for (i, q) in folder.queries.iter().enumerate() {
            if !filter.is_empty() && !matches(q, filter) {
                continue;
            }
            let r = ui
                .add(egui::Button::selectable(false, format!("• {}", q.title)).sense(egui::Sense::click_and_drag()))
                .on_hover_ui(|ui| {
                    if !q.description.is_empty() {
                        ui.label(egui::RichText::new(&q.description).strong());
                    }
                    let preview: String = q.sql.lines().take(12).collect::<Vec<_>>().join("\n");
                    egui::Frame::new()
                        .fill(ui.visuals().extreme_bg_color)
                        .corner_radius(4.0)
                        .inner_margin(8.0)
                        .show(ui, |ui| {
                            ui.label(egui::RichText::new(preview).monospace().size(11.0).color(ui.visuals().strong_text_color()));
                        });
                    ui.weak("Doppio click: inserisci nell'editor");
                });
            if r.drag_started() {
                r.dnd_set_drag_payload::<Moving>((path.clone(), i));
            }
            if r.double_clicked() {
                actions.push(NavAction::InsertSql(q.sql.clone()));
            }
            r.context_menu(|ui| {
                if ui.button("Inserisci nell'editor").clicked() {
                    actions.push(NavAction::InsertSql(q.sql.clone()));
                    ui.close();
                }
                if ui.button("Modifica…").clicked() {
                    actions.push(NavAction::SnippetDialog(Target::EditQuery(path.clone(), i)));
                    ui.close();
                }
                if ui.button("Elimina").clicked() {
                    actions.push(NavAction::SnippetDelete(path.clone(), Some(i)));
                    ui.close();
                }
            });
        }
    }
}
