use crate::connections::Store;
use crate::schema::{Loaded, Schema};
use crate::snippets::{Snippet, Snippets, Target};
use crate::tree::{Dragged, Folder};
use egui::containers::collapsing_header::CollapsingState;
use rust_i18n::t;
use std::collections::HashMap;

pub enum NavAction {
    Select(u64),
    Connect(u64),
    Refresh(u64),
    /// Nuova connessione nella cartella indicata (vuoto = radice).
    NewConnection(Vec<usize>),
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
    /// (albero, cosa si sposta, cartella di destinazione)
    Move(Kind, Dragged, Vec<usize>),
    Undo(Kind),
    ConnFolderDialog(FolderDlg),
    ConnFolderNew(Vec<usize>, String),
    ConnFolderRename(Vec<usize>, String),
    ConnFolderDelete(Vec<usize>),
    /// Azione già confermata dall'utente: si esegue senza richiedere altro.
    Confirmed(Box<NavAction>),
}

/// I due alberi trascinabili: un elemento non passa dall'uno all'altro.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Query,
    Conn,
}

/// Selezione multipla di foglie: (cartella, indice).
type Selection = Vec<(Vec<usize>, usize)>;

struct Moving {
    kind: Kind,
    what: Dragged,
}

/// Finestra per creare/rinominare una cartella di connessioni.
pub enum FolderDlg {
    New(Vec<usize>),
    Rename(Vec<usize>),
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
    /// Mostra solo le tabelle con più di 1 record.
    pub only_filled: bool,
    /// Foglie selezionate (Cmd/Ctrl+click) per spostarle insieme.
    pub sel_query: Selection,
    pub sel_conn: Selection,
    pub folder_dialog: Option<(FolderDlg, String)>,
    /// Azione distruttiva in attesa di conferma, con il messaggio da mostrare.
    pub confirm: Option<(NavAction, String)>,
}

/// (tipo Oracle, chiave i18n dell'etichetta, icona)
pub const CATEGORIES: &[(&str, &str, &str)] = &[
    ("TABLE", "navigator.cat.table", "■"),
    ("VIEW", "navigator.cat.view", "👓"),
    ("MATERIALIZED VIEW", "navigator.cat.matview", "📊"),
    ("SEQUENCE", "navigator.cat.sequence", "№"),
    ("FUNCTION", "navigator.cat.function", "ƒ"),
    ("PROCEDURE", "navigator.cat.procedure", "⚙"),
    ("PACKAGE", "navigator.cat.package", "▣"),
    ("TRIGGER", "navigator.cat.trigger", "⚡"),
    ("TYPE", "navigator.cat.type", "T"),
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
    folder_dialog(ui.ctx(), nav, actions);
    confirm_dialog(ui.ctx(), nav, actions);
}

fn confirm_dialog(ctx: &egui::Context, nav: &mut NavState, actions: &mut Vec<NavAction>) {
    let Some((_, msg)) = &nav.confirm else {
        return;
    };
    let (mut ok, mut cancel) = (false, false);
    egui::Modal::new(egui::Id::new("nav_confirm_dialog")).show(ctx, |ui| {
        ui.set_max_width(380.0);
        ui.label(msg.as_str());
        ui.horizontal(|ui| {
            ok = ui.button(t!("navigator.delete")).clicked();
            cancel = ui.button(t!("navigator.cancel")).clicked();
        });
    });
    if ok && let Some((action, _)) = nav.confirm.take() {
        actions.push(NavAction::Confirmed(Box::new(action)));
    }
    if cancel {
        nav.confirm = None;
    }
}

fn folder_dialog(ctx: &egui::Context, nav: &mut NavState, actions: &mut Vec<NavAction>) {
    let Some((target, name)) = &mut nav.folder_dialog else {
        return;
    };
    let (mut save, mut cancel) = (false, false);
    egui::Modal::new(egui::Id::new("conn_folder_dialog")).show(ctx, |ui| {
        ui.heading(match target {
            FolderDlg::New(_) => t!("navigator.new_folder"),
            FolderDlg::Rename(_) => t!("navigator.rename_folder"),
        });
        let r = ui.add(egui::TextEdit::singleline(name));
        let valid = !name.trim().is_empty();
        ui.horizontal(|ui| {
            save = ui.add_enabled(valid, egui::Button::new(t!("navigator.save"))).clicked()
                || (valid && r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
            cancel = ui.button(t!("navigator.cancel")).clicked();
        });
    });
    if save {
        let name = name.trim().to_string();
        actions.push(match target {
            FolderDlg::New(p) => NavAction::ConnFolderNew(std::mem::take(p), name),
            FolderDlg::Rename(p) => NavAction::ConnFolderRename(std::mem::take(p), name),
        });
    }
    if save || cancel {
        nav.folder_dialog = None;
    }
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
            if plus_button(ui).on_hover_text(t!("navigator.new_query")).clicked() {
                actions.push(NavAction::SnippetDialog(Target::NewQuery(vec![])));
            }
            if ui.small_button("📁").on_hover_text(t!("navigator.new_folder")).clicked() {
                actions.push(NavAction::SnippetDialog(Target::NewFolder(vec![])));
            }
            undo_button(ui, Kind::Query, !snippets.undo.is_empty(), actions);
            section_title(ui, &t!("navigator.queries"), &mut nav.query_closed);
        });
    });
    if nav.query_closed {
        return;
    }
    ui.add(
        egui::TextEdit::singleline(&mut nav.query_filter)
            .hint_text(t!("navigator.query_filter_hint"))
            .desired_width(f32::INFINITY),
    );
    ui.separator();
    let filter = nav.query_filter.trim().to_uppercase();
    egui::ScrollArea::both()
        .id_salt("nav_query_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            root_target(ui, Kind::Query, actions);
            let mut item_ui = |ui: &mut egui::Ui, actions: &mut Vec<NavAction>, path: &[usize], i: usize, q: &Snippet| {
                snippet_ui(ui, actions, path, i, q)
            };
            let mut menu = |ui: &mut egui::Ui, actions: &mut Vec<NavAction>, path: &[usize]| snippet_folder_menu(ui, actions, path);
            let mut ops = Ops {
                kind: Kind::Query,
                folder_ok: folder_matches,
                item_ok: matches,
                selection: &mut nav.sel_query,
                item_ui: &mut item_ui,
                menu: &mut menu,
            };
            tree_content(ui, &snippets.root, &mut Vec::new(), &filter, &mut ops, actions);
        });
}

fn undo_button(ui: &mut egui::Ui, kind: Kind, can_undo: bool, actions: &mut Vec<NavAction>) {
    if can_undo && ui.small_button(t!("navigator.undo")).on_hover_text(t!("navigator.undo_hint")).clicked() {
        actions.push(NavAction::Undo(kind));
    }
}

/// Durante un trascinamento serve un bersaglio per la radice.
fn root_target(ui: &mut egui::Ui, kind: Kind, actions: &mut Vec<NavAction>) {
    if !egui::DragAndDrop::payload::<Moving>(ui.ctx()).is_some_and(|m| m.kind == kind) {
        return;
    }
    let r = ui.add(egui::Button::new(t!("navigator.move_to_root")).frame(false));
    if r.dnd_hover_payload::<Moving>().is_some() {
        highlight(ui, r.rect);
    }
    if let Some(m) = r.dnd_release_payload::<Moving>() {
        actions.push(NavAction::Move(kind, m.what.clone(), vec![]));
    }
}

fn highlight_selected(ui: &egui::Ui, rect: egui::Rect) {
    ui.painter().rect_filled(rect, 2.0, ui.visuals().selection.bg_fill.gamma_multiply(0.5));
}

fn highlight(ui: &egui::Ui, rect: egui::Rect) {
    ui.painter()
        .rect_stroke(rect, 2.0, egui::Stroke::new(1.5, ui.visuals().selection.bg_fill), egui::StrokeKind::Inside);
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
            if plus_button(ui).on_hover_text(t!("navigator.new_connection")).clicked() {
                actions.push(NavAction::NewConnection(vec![]));
            }
            if ui.small_button("📁").on_hover_text(t!("navigator.new_folder")).clicked() {
                actions.push(NavAction::ConnFolderDialog(FolderDlg::New(vec![])));
            }
            undo_button(ui, Kind::Conn, !store.undo.is_empty(), actions);
            if let Some(id) = nav.selected_conn
                && ui.small_button("SQL").on_hover_text(t!("navigator.new_sql_editor")).clicked()
            {
                actions.push(NavAction::NewEditor(id, None));
            }
            section_title(ui, &t!("navigator.connections"), &mut nav.conn_closed);
        });
    });
    if nav.conn_closed {
        return;
    }
    ui.horizontal(|ui| {
        let w = ui.available_width() - ui.spacing().interact_size.y - ui.spacing().item_spacing.x;
        ui.add(egui::TextEdit::singleline(&mut nav.filter).hint_text(t!("navigator.object_filter_hint")).desired_width(w));
        ui.toggle_value(&mut nav.only_filled, "#")
            .on_hover_text(t!("navigator.only_filled_hint"));
    });
    ui.separator();
    let filter = nav.filter.trim().to_uppercase();
    let only_filled = nav.only_filled;
    let selected = &mut nav.selected_conn;
    let sel_conn = &mut nav.sel_conn;

    egui::ScrollArea::both().id_salt("nav_conn_scroll").auto_shrink([false, false]).show(ui, |ui| {
        // Niente a-capo: i nomi lunghi si leggono con lo scroll orizzontale.
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        if store.connections.is_empty() {
            ui.weak(t!("navigator.no_connections"));
        }
        root_target(ui, Kind::Conn, actions);
        let mut item_ui = |ui: &mut egui::Ui, actions: &mut Vec<NavAction>, _path: &[usize], _i: usize, id: &u64| {
            let id = *id;
            let Some(conn) = store.get(id) else {
                return ui.label("");
            };
            let schema = sessions.get(&id);
            let dot = if schema.is_some() { "⏺" } else { "○" };
            let color = conn.egui_color().unwrap_or_else(|| ui.visuals().text_color());
            let title = egui::RichText::new(format!("{dot} {}", conn.name)).color(color);

            let header = dnd_header(
                ui,
                egui::Id::new(("nav_conn", id)),
                None,
                |ui| ui.add(egui::Button::selectable(false, title).sense(egui::Sense::click_and_drag())),
                |ui| {
                    if let Some(err) = errors.get(&id) {
                        ui.colored_label(crate::view::palette(ui).error, err.as_str());
                        if ui.button(t!("navigator.retry")).clicked() {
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
                                category(ui, &ctx, id, schema, ty, &t!(*label), icon, &filter, only_filled, actions);
                            }
                        });
                },
            );

            if header.clicked() || header.secondary_clicked() {
                *selected = Some(id);
                actions.push(NavAction::Select(id));
            }
            header.context_menu(|ui| {
                if ui.button(t!("navigator.new_sql_editor")).clicked() {
                    actions.push(NavAction::NewEditor(id, None));
                    ui.close();
                }
                if ui.button(t!("navigator.refresh")).clicked() {
                    actions.push(NavAction::Refresh(id));
                    ui.close();
                }
                ui.separator();
                if ui.button(t!("navigator.edit_connection")).clicked() {
                    actions.push(NavAction::EditConnection(id));
                    ui.close();
                }
            });
            if *selected == Some(id) {
                highlight(ui, header.rect);
            }
            header
        };
        let mut menu = |ui: &mut egui::Ui, actions: &mut Vec<NavAction>, path: &[usize]| {
            if ui.button(t!("navigator.new_connection_dots")).clicked() {
                actions.push(NavAction::NewConnection(path.to_vec()));
                ui.close();
            }
            if ui.button(t!("navigator.new_folder_dots")).clicked() {
                actions.push(NavAction::ConnFolderDialog(FolderDlg::New(path.to_vec())));
                ui.close();
            }
            if ui.button(t!("navigator.rename")).clicked() {
                actions.push(NavAction::ConnFolderDialog(FolderDlg::Rename(path.to_vec())));
                ui.close();
            }
            if ui.button(t!("navigator.delete_folder")).clicked() {
                actions.push(NavAction::ConnFolderDelete(path.to_vec()));
                ui.close();
            }
        };
        let mut ops = Ops {
            kind: Kind::Conn,
            folder_ok: |_, _| true,
            item_ok: |_, _| true,
            selection: sel_conn,
            item_ui: &mut item_ui,
            menu: &mut menu,
        };
        tree_content(ui, &store.root, &mut Vec::new(), "", &mut ops, actions);
    });
}

/// Intestazione comprimibile con etichetta trascinabile (la `CollapsingHeader` standard
/// non permette il drag). Ritorna la risposta dell'etichetta.
fn dnd_header(
    ui: &mut egui::Ui,
    id: egui::Id,
    open: Option<bool>,
    label: impl FnOnce(&mut egui::Ui) -> egui::Response,
    body: impl FnOnce(&mut egui::Ui),
) -> egui::Response {
    let mut state = CollapsingState::load_with_default_open(ui.ctx(), id, false);
    if let Some(o) = open {
        state.set_open(o);
    }
    let (_, head, _) = state.show_header(ui, label).body(body);
    if head.inner.clicked() {
        let mut state = CollapsingState::load_with_default_open(ui.ctx(), id, false);
        state.toggle(ui);
        state.store(ui.ctx());
    }
    head.inner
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
    only_filled: bool,
    actions: &mut Vec<NavAction>,
) {
    let counts = match (only_filled && ty == "TABLE").then(|| schema.row_counts(ctx)) {
        Some(Loaded::Ready(c)) => Some(c),
        _ => None,
    };
    let keep = |n: &String| {
        (filter.is_empty() || n.contains(filter))
            && counts.as_ref().is_none_or(|c| c.get(n).is_some_and(|&v| v > 1))
    };
    let count = match schema.objects(ctx, ty) {
        Loaded::Ready(names) => Some(names.iter().filter(|n| keep(n)).count()),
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
                    ui.weak(t!("navigator.loading"));
                });
            }
            Loaded::Failed(e) => {
                ui.colored_label(crate::view::palette(ui).error, e);
            }
            Loaded::Ready(names) => {
                if names.is_empty() {
                    ui.weak(t!("navigator.empty"));
                }
                for name in names.iter().filter(|n| keep(n)) {
                    let resp = ui.selectable_label(false, crate::view::icon_text(ui, icon, name));
                    if resp.double_clicked() {
                        actions.push(NavAction::OpenObject {
                            conn,
                            object_type: ty,
                            name: name.clone(),
                        });
                    }
                    resp.context_menu(|ui| {
                        if ui.button(t!("navigator.open")).clicked() {
                            actions.push(NavAction::OpenObject {
                                conn,
                                object_type: ty,
                                name: name.clone(),
                            });
                            ui.close();
                        }
                        if matches!(ty, "TABLE" | "VIEW" | "MATERIALIZED VIEW")
                            && ui.button(t!("navigator.select_in_editor")).clicked()
                        {
                            let q = name.replace('"', "\"\"");
                            actions.push(NavAction::NewEditor(
                                conn,
                                Some(format!("SELECT * FROM \"{q}\"")),
                            ));
                            ui.close();
                        }
                        if ui.button(t!("navigator.copy_name")).clicked() {
                            ui.ctx().copy_text(name.clone());
                            ui.close();
                        }
                    });
                }
            }
        });
}

fn matches(q: &Snippet, filter: &str) -> bool {
    [&q.title, &q.description, &q.sql]
        .iter()
        .any(|t| t.to_uppercase().contains(filter))
}

/// Una cartella contiene qualcosa che corrisponde al filtro (o il suo nome corrisponde).
fn folder_matches(f: &Folder<Snippet>, filter: &str) -> bool {
    f.name.to_uppercase().contains(filter)
        || f.items.iter().any(|q| matches(q, filter))
        || f.folders.iter().any(|s| folder_matches(s, filter))
}

/// Come disegnare un albero: comune a connessioni e query.
struct Ops<'a, T> {
    kind: Kind,
    folder_ok: fn(&Folder<T>, &str) -> bool,
    item_ok: fn(&T, &str) -> bool,
    /// Disegna un elemento e ritorna la risposta trascinabile.
    selection: &'a mut Selection,
    item_ui: &'a mut dyn FnMut(&mut egui::Ui, &mut Vec<NavAction>, &[usize], usize, &T) -> egui::Response,
    menu: &'a mut dyn FnMut(&mut egui::Ui, &mut Vec<NavAction>, &[usize]),
}

/// Sottocartelle ed elementi di una cartella (la radice non ha un nodo proprio).
/// `path` sono gli indici di sottocartella dalla radice.
fn tree_content<T>(
    ui: &mut egui::Ui,
    folder: &Folder<T>,
    path: &mut Vec<usize>,
    filter: &str,
    ops: &mut Ops<T>,
    actions: &mut Vec<NavAction>,
) {
    for (i, sub) in folder.folders.iter().enumerate() {
        if filter.is_empty() || (ops.folder_ok)(sub, filter) {
            path.push(i);
            tree_folder(ui, sub, path, filter, ops, actions);
            path.pop();
        }
    }
    for (i, item) in folder.items.iter().enumerate() {
        if !filter.is_empty() && !(ops.item_ok)(item, filter) {
            continue;
        }
        let r = (ops.item_ui)(ui, actions, path, i, item);
        let key = (path.clone(), i);
        if r.clicked() {
            if ui.input(|i| i.modifiers.command) {
                match ops.selection.iter().position(|k| *k == key) {
                    Some(p) => {
                        ops.selection.remove(p);
                    }
                    None => ops.selection.push(key.clone()),
                }
            } else {
                ops.selection.clear();
            }
        }
        if ops.selection.contains(&key) {
            highlight_selected(ui, r.rect);
        }
        if r.drag_started() {
            let items = if ops.selection.contains(&key) { ops.selection.clone() } else { vec![key] };
            r.dnd_set_drag_payload(Moving { kind: ops.kind, what: Dragged::Items(items) });
        }
        // Rilasciare su una foglia vale come rilasciare nella sua cartella.
        drop_on(ui, &r, ops.kind, path, actions);
    }
}

fn tree_folder<T>(
    ui: &mut egui::Ui,
    folder: &Folder<T>,
    path: &mut Vec<usize>,
    filter: &str,
    ops: &mut Ops<T>,
    actions: &mut Vec<NavAction>,
) {
    // Se il nome della cartella corrisponde si mostra tutto il suo contenuto.
    let filter = if folder.name.to_uppercase().contains(filter) { "" } else { filter };
    let id = egui::Id::new(("nav_folder", ops.kind, path.clone(), &folder.name));
    let head = dnd_header(
        ui,
        id,
        (!filter.is_empty()).then_some(true),
        |ui| ui.add(egui::Button::selectable(false, format!("📁 {}", folder.name)).sense(egui::Sense::click_and_drag())),
        |ui| tree_content(ui, folder, path, filter, ops, actions),
    );
    if head.drag_started() {
        head.dnd_set_drag_payload(Moving { kind: ops.kind, what: Dragged::Folder(path.clone()) });
    }
    drop_on(ui, &head, ops.kind, path, actions);
    head.context_menu(|ui| (ops.menu)(ui, actions, path));
}

/// Bersaglio di rilascio: sposta ciò che si trascina nella cartella `to`.
fn drop_on(ui: &egui::Ui, r: &egui::Response, kind: Kind, to: &[usize], actions: &mut Vec<NavAction>) {
    if r.dnd_hover_payload::<Moving>().is_some_and(|m| m.kind == kind) {
        highlight(ui, r.rect);
    }
    if let Some(m) = r.dnd_release_payload::<Moving>()
        && m.kind == kind
    {
        actions.push(NavAction::Move(kind, m.what.clone(), to.to_vec()));
    }
}

fn snippet_folder_menu(ui: &mut egui::Ui, actions: &mut Vec<NavAction>, path: &[usize]) {
    if ui.button(t!("navigator.new_query_dots")).clicked() {
        actions.push(NavAction::SnippetDialog(Target::NewQuery(path.to_vec())));
        ui.close();
    }
    if ui.button(t!("navigator.new_folder_dots")).clicked() {
        actions.push(NavAction::SnippetDialog(Target::NewFolder(path.to_vec())));
        ui.close();
    }
    ui.separator();
    if ui.button(t!("navigator.rename")).clicked() {
        actions.push(NavAction::SnippetDialog(Target::RenameFolder(path.to_vec())));
        ui.close();
    }
    if ui.button(t!("navigator.delete_folder")).clicked() {
        actions.push(NavAction::SnippetDelete(path.to_vec(), None));
        ui.close();
    }
}

fn snippet_ui(ui: &mut egui::Ui, actions: &mut Vec<NavAction>, path: &[usize], i: usize, q: &Snippet) -> egui::Response {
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
            ui.weak(t!("navigator.double_click_hint"));
        });
    if r.double_clicked() {
        actions.push(NavAction::InsertSql(q.sql.clone()));
    }
    r.context_menu(|ui| {
        if ui.button(t!("navigator.insert_in_editor")).clicked() {
            actions.push(NavAction::InsertSql(q.sql.clone()));
            ui.close();
        }
        if ui.button(t!("navigator.edit_dots")).clicked() {
            actions.push(NavAction::SnippetDialog(Target::EditQuery(path.to_vec(), i)));
            ui.close();
        }
        if ui.button(t!("navigator.delete")).clicked() {
            actions.push(NavAction::SnippetDelete(path.to_vec(), Some(i)));
            ui.close();
        }
    });
    r
}
