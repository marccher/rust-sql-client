use rust_i18n::t;
use crate::edit::{EditCell, Edits, GridEdit, col_editable, current_text};
use crate::db::{CellValue, QueryResult};
use crate::tab::QueryTab;
use egui_code_editor::ColorTheme;

/// Colori dell'editor SQL come in DBeaver (tema chiaro Eclipse).
pub const DBEAVER_THEME: ColorTheme = ColorTheme {
    name: "DBeaver",
    dark: false,
    bg: "ffffff",
    cursor: "000000",
    selection: "c5dcf5",
    comments: "3f7f5f",
    functions: "000000",
    keywords: "7f0055",
    literals: "000000",
    numerics: "164cc2",
    punctuation: "000000",
    strs: "2a00ff",
    types: "7f0055",
    special: "000000",
};

pub const DBEAVER_DARK: ColorTheme = ColorTheme {
    name: "DBeaver Dark",
    dark: true,
    bg: "2b2b2b",
    cursor: "ffffff",
    selection: "214283",
    comments: "808080",
    functions: "ffc66d",
    keywords: "cc7832",
    literals: "a9b7c6",
    numerics: "6897bb",
    punctuation: "a9b7c6",
    strs: "6a8759",
    types: "cc7832",
    special: "a9b7c6",
};

pub struct Palette {
    pub grid: egui::Color32,
    pub header_bg: egui::Color32,
    pub header_text: egui::Color32,
    pub number: egui::Color32,
    pub null: egui::Color32,
    pub ok: egui::Color32,
    pub error: egui::Color32,
    /// Righe alterne e riga sotto il mouse, per seguire la riga con lo sguardo.
    pub stripe: egui::Color32,
    /// Sfondo delle righe non alternate (bianco in DBeaver).
    pub base: egui::Color32,
    pub hover: egui::Color32,
}

pub fn palette(ui: &egui::Ui) -> Palette {
    let rgb = egui::Color32::from_rgb;
    if ui.visuals().dark_mode {
        Palette {
            grid: rgb(0x45, 0x48, 0x4a),
            header_bg: rgb(0x3c, 0x3f, 0x41),
            header_text: rgb(0xbb, 0xbb, 0xbb),
            number: rgb(0x68, 0x97, 0xbb),
            null: rgb(0x80, 0x80, 0x80),
            ok: rgb(0x6a, 0xb8, 0x6a),
            error: rgb(0xff, 0x6b, 0x68),
            stripe: rgb(0x31, 0x33, 0x35),
            base: rgb(0x2b, 0x2b, 0x2b),
            hover: rgb(0x3a, 0x40, 0x4a),
        }
    } else {
        Palette {
            grid: rgb(0xd8, 0xd8, 0xd8),
            header_bg: rgb(0xff, 0xff, 0xff),
            header_text: rgb(0x20, 0x20, 0x20),
            number: rgb(0x16, 0x4c, 0xc2),
            null: rgb(0x80, 0x80, 0x80),
            ok: rgb(0, 128, 0),
            error: rgb(200, 0, 0),
            stripe: rgb(0xea, 0xf3, 0xfd),
            base: rgb(0xff, 0xff, 0xff),
            hover: rgb(0xd5, 0xe6, 0xf9),
        }
    }
}

/// Icona in grigio scuro seguita dal testo nel colore normale.
pub fn icon_text(ui: &egui::Ui, icon: &str, text: &str) -> egui::text::LayoutJob {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let mut job = egui::text::LayoutJob::default();
    let grey = if ui.visuals().dark_mode { egui::Color32::from_gray(0x90) } else { egui::Color32::from_gray(0x60) };
    job.append(icon, 0.0, egui::TextFormat::simple(font.clone(), grey));
    job.append(&format!(" {text}"), 0.0, egui::TextFormat::simple(font, ui.visuals().text_color()));
    job
}

pub fn dbeaver_visuals(dark: bool) -> egui::Visuals {
    let grey = egui::Color32::from_gray;
    let rgb = egui::Color32::from_rgb;
    if dark {
        let mut v = egui::Visuals::dark();
        v.panel_fill = rgb(0x3c, 0x3f, 0x41);
        v.window_fill = rgb(0x3c, 0x3f, 0x41);
        v.extreme_bg_color = rgb(0x2b, 0x2b, 0x2b);
        v.faint_bg_color = rgb(0x2b, 0x2b, 0x2b);
        v.selection.bg_fill = rgb(0x21, 0x42, 0x83);
        v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, rgb(0x55, 0x58, 0x5a));
        // Bottoni ben distinti dal pannello: riempimento più chiaro, bordo
        // evidente e accento blu al passaggio del mouse / alla pressione.
        let accent = rgb(0x4a, 0x88, 0xc7);
        v.widgets.inactive.weak_bg_fill = rgb(0x5c, 0x61, 0x65);
        v.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, rgb(0x88, 0x8c, 0x90));
        v.widgets.hovered.weak_bg_fill = rgb(0x66, 0x6d, 0x75);
        v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, accent);
        v.widgets.active.weak_bg_fill = rgb(0x2f, 0x5f, 0x9e);
        v.widgets.active.bg_stroke = egui::Stroke::new(1.0, accent);
        v
    } else {
        let mut v = egui::Visuals::light();
        v.panel_fill = grey(0xf2);
        v.window_fill = grey(0xf2);
        v.extreme_bg_color = egui::Color32::WHITE;
        v.faint_bg_color = egui::Color32::WHITE;
        v.selection.bg_fill = rgb(0xc5, 0xdc, 0xf5);
        v.selection.stroke = egui::Stroke::new(1.0, egui::Color32::BLACK);
        v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, grey(0xd8));
        // Bottoni ben distinti dal pannello grigio: fondo bianco, bordo più
        // scuro e accento blu al passaggio del mouse / alla pressione.
        let accent = rgb(0x3c, 0x7f, 0xd1);
        v.widgets.inactive.weak_bg_fill = grey(0xfc);
        v.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, grey(0x98));
        v.widgets.hovered.weak_bg_fill = rgb(0xd6, 0xe6, 0xf7);
        v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, accent);
        v.widgets.active.weak_bg_fill = rgb(0xb4, 0xd2, 0xf2);
        v.widgets.active.bg_stroke = egui::Stroke::new(1.0, accent);
        // egui usa un grigio (60) per il testo: meglio quasi nero
        let ink = egui::Stroke::new(1.0, grey(0x10));
        v.widgets.noninteractive.fg_stroke = ink;
        v.widgets.inactive.fg_stroke = ink;
        v.widgets.hovered.fg_stroke = egui::Stroke::new(1.5, egui::Color32::BLACK);
        v.widgets.active.fg_stroke = egui::Stroke::new(2.0, egui::Color32::BLACK);
        v
    }
}

/// Cella con sfondo opzionale. Come in DBeaver non ci sono linee di griglia:
/// a separare le righe bastano i colori alternati.
pub fn grid_cell(ui: &egui::Ui, bg: Option<egui::Color32>) {
    if let Some(bg) = bg {
        ui.painter()
            .rect_filled(ui.max_rect().expand2(egui::vec2(0.0, 1.0)), 0.0, bg);
    }
}

/// Cella d'intestazione: sfondo, separatore verticale leggero e linea grigia sotto.
fn header_cell(ui: &egui::Ui, pal: &Palette) {
    let rect = ui.max_rect();
    let p = ui.painter();
    p.rect_filled(rect, 0.0, pal.header_bg);
    p.line_segment(
        [rect.right_top() + egui::vec2(0.0, 4.0), rect.right_bottom() - egui::vec2(0.0, 4.0)],
        egui::Stroke::new(1.0, pal.grid),
    );
    p.line_segment(
        [rect.left_bottom(), rect.right_bottom()],
        egui::Stroke::new(1.0, pal.grid),
    );
}

/// Icona del tipo accanto al nome colonna: 123 numeri, A-Z testo, data/ora.
fn type_tag(result: &QueryResult, col: usize) -> &'static str {
    let t = result.col_types.get(col).map(|t| t.to_uppercase());
    match t.as_deref() {
        Some(t) if t.starts_with("NUMBER") || t.starts_with("FLOAT") || t.starts_with("BINARY_") => "123",
        Some(t) if t.starts_with("DATE") || t.starts_with("TIMESTAMP") => "🕒",
        Some("READONLY" | "NEWONLY") | None => match result.rows.iter().find_map(|r| r.get(col)) {
            Some(CellValue::Number(_)) => "123",
            _ => "A-Z",
        },
        Some(_) => "A-Z",
    }
}

/// Griglia con scroll virtuale: vengono disegnate solo le righe visibili.
/// Restituisce true se l'ultima riga è visibile (serve a caricare altre righe).
pub fn render_results_table(
    ui: &mut egui::Ui,
    result: &QueryResult,
    selected: Option<usize>,
    open_cell: &mut Option<(usize, usize)>,
    mut edit: Option<GridEdit>,
    mut sort: Option<&mut Option<(usize, bool)>>,
) -> (bool, Option<usize>, bool) {
    use egui_extras::{Column, TableBuilder};

    let mut near_end = false;
    let mut clicked = None;
    let mut double_clicked = false;
    let pal = palette(ui);
    use_table_font(ui);
    // Il piano di esecuzione è testo impaginato con spazi: serve font a larghezza fissa.
    if is_plan(result) {
        for style in [egui::TextStyle::Body, egui::TextStyle::Small] {
            if let Some(f) = ui.style_mut().text_styles.get_mut(&style) {
                f.family = egui::FontFamily::Monospace;
            }
        }
    }
    let n_rows = result.rows.len();
    let total = n_rows + edit.as_ref().map_or(0, |g| g.edits.inserted.len());
    // Larghezza della colonna "#" in base alle cifre dell'ultimo numero.
    let num_w = 16.0 + 8.0 * total.max(1).to_string().len() as f32;
    let widths = column_widths(result);
    let hover_id = ui.id().with("grid_hover_row");
    let prev_hover: Option<usize> = ui.data(|d| d.get_temp(hover_id));
    let mut new_hover: Option<usize> = None;
    let scroll_id = ui.id().with("grid_scroll_cell");
    let mut scroll_cell: bool = ui.data(|d| d.get_temp(scroll_id)).unwrap_or(false);
    let hscroll_id = ui.id().with("grid_hscroll");
    let pending_h: Option<f32> = ui.data(|d| d.get_temp(hscroll_id));
    let mut sel_rect: Option<egui::Rect> = None;
    let mut viewport = egui::Rect::NOTHING;
    let mut scroll_to: Option<usize> = None;
    if let Some(ge) = edit.as_mut() {
        scroll_to = handle_grid_keys(ui, result, ge, total, open_cell);
        if scroll_to.is_some() {
            clicked = scroll_to;
            scroll_cell = true;
        }
    }

    let mut area = egui::ScrollArea::horizontal().auto_shrink([false, false]);
    if let Some(x) = pending_h {
        area = area.horizontal_scroll_offset(x);
    }
    let out = area.show(ui, |ui| {
            viewport = ui.clip_rect();
            // Celle a contatto: gli spazi tra righe e colonne spezzerebbero le fasce.
            ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
            let mut builder = TableBuilder::new(ui)
                .sense(egui::Sense::click());
            if let Some(r) = scroll_to {
                builder = builder.scroll_to_row(r, None);
            }
            let mut builder = builder
                .resizable(true)
                .min_scrolled_height(0.0)
                .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
                .column(Column::exact(num_w));

            for w in &widths {
                builder = builder.column(Column::initial(*w).at_least(50.0).clip(true));
            }

            builder
                .header(26.0, |mut header| {
                    header.col(|ui| {
                        header_cell(ui, &pal);
                    });
                    for (c, col) in result.columns.iter().enumerate() {
                        header.col(|ui| {
                            header_cell(ui, &pal);
                            // Icona di ordinamento a destra; il nome si tronca prima di lei.
                            if let Some(sort) = sort.as_deref_mut() {
                                let rect = ui.max_rect();
                                let icon_rect = egui::Rect::from_min_max(
                                    egui::pos2(rect.right() - 22.0, rect.top()),
                                    rect.right_bottom(),
                                );
                                // Triangoli disegnati: i glifi ▲▼ non sono nel font.
                                let (up, down) = match *sort {
                                    Some((sc, true)) if sc == c => (true, false),
                                    Some((sc, false)) if sc == c => (false, true),
                                    _ => (false, false),
                                };
                                let on = pal.header_text;
                                let off = pal.header_text.gamma_multiply(0.35);
                                let resp = ui
                                    .interact(icon_rect, ui.id().with(("sort", c)), egui::Sense::click())
                                    .on_hover_text(t!("view.sort_hint"))
                                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                                let ctr = icon_rect.center();
                                let tri = |dy: f32, dir: f32, color: egui::Color32| {
                                    let tip = ctr + egui::vec2(0.0, dy + 3.0 * dir);
                                    let base = ctr.y + dy - 2.0 * dir;
                                    ui.painter().add(egui::Shape::convex_polygon(
                                        vec![
                                            tip,
                                            egui::pos2(ctr.x - 4.0, base),
                                            egui::pos2(ctr.x + 4.0, base),
                                        ],
                                        color,
                                        egui::Stroke::NONE,
                                    ));
                                };
                                tri(-3.0, -1.0, if up { on } else { off });
                                tri(3.0, 1.0, if down { on } else { off });
                                if resp.clicked() {
                                    *sort = match *sort {
                                        Some((sc, true)) if sc == c => Some((c, false)),
                                        Some((sc, false)) if sc == c => None,
                                        _ => Some((c, true)),
                                    };
                                }
                                ui.set_max_width(rect.width() - 22.0);
                            }
                            ui.add_space(6.0);
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(type_tag(result, c))
                                        .small()
                                        .color(egui::Color32::from_rgb(0x3b, 0x86, 0xc6)),
                                )
                                .selectable(false),
                            );
                            ui.add_space(4.0);
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(col.as_str()).color(pal.header_text),
                                )
                                .truncate(),
                            );
                        });
                    }
                })
                .body(|body| {
                    body.rows(20.0, total, |mut row| {
                        let idx = row.index();
                        row.set_selected(selected == Some(idx));
                        // La riga selezionata lascia vedere il colore di selezione.
                        let row_bg = if selected == Some(idx) {
                            None
                        } else if prev_hover == Some(idx) {
                            Some(pal.hover)
                        } else if idx % 2 == 0 {
                            Some(pal.stripe)
                        } else {
                            Some(pal.base)
                        };
                        if idx + 1 >= total {
                            near_end = true;
                        }
                        let (_, num_resp) = row.col(|ui| {
                            grid_cell(ui, Some(pal.header_bg));
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.add_space(6.0);
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new((idx + 1).to_string())
                                                .color(pal.header_text),
                                        )
                                        .selectable(false),
                                    );
                                },
                            );
                        });
                        // Doppio click sul numero di riga: vista record.
                        if num_resp.double_clicked() {
                            double_clicked = true;
                        }
                        for col in 0..result.columns.len() {
                            let Some(ge) = edit.as_mut() else {
                                let cell = &result.rows[idx][col];
                                let (_, resp) = row.col(|ui| {
                                    grid_cell(ui, row_bg);
                                    render_cell(ui, cell, &pal, true);
                                });
                                cell_interactions(&resp, cell, idx, col, open_cell, true);
                                continue;
                            };
                            let edits = &mut *ge.edits;
                            let editing = &mut *ge.editing;
                            let is_sel = *ge.sel == Some((idx, col));
                            let inserted = idx >= n_rows;
                            let over: Option<&String> = if inserted {
                                edits.inserted[idx - n_rows].get(col)
                            } else {
                                edits.updated.get(&(idx, col))
                            };
                            let deleted = edits.deleted.contains(&idx);
                            let bg = if deleted {
                                Some(egui::Color32::from_rgba_unmultiplied(220, 60, 60, 60))
                            } else if inserted {
                                Some(egui::Color32::from_rgba_unmultiplied(60, 180, 90, 60))
                            } else if over.is_some() {
                                Some(egui::Color32::from_rgba_unmultiplied(230, 190, 40, 70))
                            } else {
                                row_bg
                            };
                            let tmp;
                            let cell: &CellValue = match over {
                                Some(s) if s.is_empty() && !inserted => &CellValue::Null,
                                Some(s) => {
                                    tmp = CellValue::Text(s.clone());
                                    &tmp
                                }
                                None => &result.rows[idx][col],
                            };
                            let col_ok = col_editable(result, col, inserted);
                            let is_editing = editing
                                .as_ref()
                                .is_some_and(|e| e.row == idx && e.col == col);
                            let mut done: Option<bool> = None;
                            let (_, resp) = row.col(|ui| {
                                // In edizione sfondo neutro, così la selezione del testo resta visibile.
                                let bg = if is_editing {
                                    Some(ui.visuals().extreme_bg_color)
                                } else {
                                    bg
                                };
                                grid_cell(ui, bg);
                                if is_sel {
                                    // La cella selezionata con la tastiera va portata
                                    // in vista (anche in orizzontale).
                                    if scroll_cell {
                                        sel_rect = Some(ui.max_rect());
                                        scroll_cell = false;
                                    }
                                    ui.painter().rect_stroke(
                                        ui.max_rect(),
                                        0.0,
                                        egui::Stroke::new(2.0, ui.visuals().selection.stroke.color),
                                        egui::StrokeKind::Inside,
                                    );
                                }
                                if is_editing {
                                    let e = editing.as_mut().unwrap();
                                    ui.add_space(6.0);
                                    let r = ui.add(
                                        egui::TextEdit::singleline(&mut e.text)
                                            .frame(egui::Frame::NONE)
                                            .desired_width(f32::INFINITY),
                                    );
                                    if !e.focused {
                                        r.request_focus();
                                        e.focused = true;
                                    }
                                    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                        done = Some(false);
                                    } else if r.lost_focus() {
                                        done = Some(true);
                                    }
                                } else {
                                    render_cell(ui, cell, &pal, true);
                                }
                            });
                            if let Some(commit) = done {
                                let e = editing.take().unwrap();
                                if commit {
                                    apply_edit(result, edits, e);
                                }
                            } else if !is_editing && resp.double_clicked() && is_long_value(result, col, cell) {
                                *open_cell = Some((idx, col));
                            } else if !is_editing && col_ok && !deleted && resp.double_clicked() {
                                *editing = Some(EditCell {
                                    row: idx,
                                    col,
                                    text: cell_text(cell),
                                    focused: false,
                                });
                            }
                            if resp.clicked() || resp.double_clicked() {
                                *ge.sel = Some((idx, col));
                            }
                            cell_interactions(&resp, cell, idx, col, open_cell, false);
                        }
                        let resp = row.response();
                        if resp.hovered() {
                            new_hover = Some(idx);
                        }
                        if resp.clicked() {
                            clicked = Some(idx);
                        }
                    });
                });
        });

    // Gli ScrollArea interni (quello verticale della tabella) assorbono i
    // `scroll_to_rect`: lo scroll orizzontale verso la cella selezionata si
    // calcola a mano e si applica al frame successivo.
    let mut next_h: Option<f32> = None;
    if let Some(r) = sel_rect {
        let delta = if r.min.x < viewport.min.x {
            r.min.x - viewport.min.x
        } else if r.max.x > viewport.max.x {
            (r.max.x - viewport.max.x).min(r.min.x - viewport.min.x)
        } else {
            0.0
        };
        if delta != 0.0 {
            next_h = Some((out.state.offset.x + delta).max(0.0));
            ui.ctx().request_repaint();
        }
    }
    ui.data_mut(|d| {
        d.insert_temp(hover_id, new_hover);
        d.insert_temp(scroll_id, scroll_cell);
        match next_h {
            Some(x) => {
                d.insert_temp(hscroll_id, x);
            }
            None => d.remove::<f32>(hscroll_id),
        }
    });
    (near_end, clicked, double_clicked)
}

fn is_plan(result: &QueryResult) -> bool {
    result.columns.len() == 1 && result.columns[0].eq_ignore_ascii_case("PLAN_TABLE_OUTPUT")
}

/// Larghezza di ogni colonna in base a intestazione e primi valori, così
/// colonne strette (id, flag) e larghe (descrizioni) restano leggibili.
fn column_widths(result: &QueryResult) -> Vec<f32> {
    let plan = is_plan(result);
    (0..result.columns.len())
        .map(|c| {
            let mut n = result.columns[c].chars().count() + 6;
            for row in result.rows.iter().take(60) {
                let len = match row.get(c) {
                    Some(CellValue::Text(s) | CellValue::Number(s)) => s.chars().count(),
                    Some(CellValue::Null) => 6,
                    None => 0,
                };
                n = n.max(len.min(if plan { 200 } else { 60 }));
            }
            let w = n as f32 * if plan { 8.0 } else { 7.5 } + 18.0;
            w.clamp(70.0, if plan { 1600.0 } else { 380.0 })
        })
        .collect()
}

/// Font più pesante di quella di default, applicata a tutta la tabella.
fn use_table_font(ui: &mut egui::Ui) {
    for style in [egui::TextStyle::Body, egui::TextStyle::Small] {
        if let Some(f) = ui.style_mut().text_styles.get_mut(&style) {
            f.family = egui::FontFamily::Name("table".into());
        }
    }
}

pub fn render_cell(ui: &mut egui::Ui, cell: &CellValue, pal: &Palette, right_align_numbers: bool) {
    ui.add_space(6.0);
    match cell {
        CellValue::Null => {
            ui.add(egui::Label::new(egui::RichText::new("[NULL]").italics().color(pal.null)).selectable(false));
        }
        CellValue::Number(n) => {
            let text = egui::RichText::new(n.as_str()).color(pal.number);
            let label = egui::Label::new(text).selectable(false);
            if right_align_numbers {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(6.0);
                    ui.add(label);
                });
            } else {
                ui.add(label);
            }
        }
        CellValue::Text(t) => {
            // Su una riga sola: gli a-capo dei CLOB si leggono nel viewer.
            let one_line = t.replace(['\r', '\n'], " ");
            ui.add(egui::Label::new(egui::RichText::new(one_line)).truncate().selectable(false));
        }
    }
}

/// Vista "record" di DBeaver: una riga per colonna (nome | valore).
pub fn render_record(
    ui: &mut egui::Ui,
    result: &QueryResult,
    row_idx: usize,
    open_cell: &mut Option<(usize, usize)>,
) {
    use egui_extras::{Column, TableBuilder};

    let pal = palette(ui);
    use_table_font(ui);
    let row = &result.rows[row_idx];
    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
    // Larghezza del tag più largo: i nomi dei campi partono tutti dallo stesso punto
    let small = egui::TextStyle::Small.resolve(ui.style());
    let tag_w = (0..result.columns.len())
        .map(|i| ui.painter().layout_no_wrap(type_tag(result, i).to_string(), small.clone(), pal.header_text).size().x)
        .fold(0.0, f32::max);
    TableBuilder::new(ui)
        .sense(egui::Sense::click())
        .resizable(true)
        .min_scrolled_height(0.0)
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
        .column(Column::initial(220.0).at_least(80.0).clip(true))
        .column(Column::remainder().at_least(120.0).clip(true))
        .header(22.0, |mut header| {
            for title in [t!("view.column"), t!("view.value")] {
                header.col(|ui| {
                    header_cell(ui, &pal);
                    ui.label(egui::RichText::new(&*title).color(pal.header_text));
                });
            }
        })
        .body(|body| {
            body.rows(20.0, result.columns.len(), |mut r| {
                let i = r.index();
                let stripe = Some(if i % 2 == 0 { pal.stripe } else { pal.base });
                r.col(|ui| {
                    grid_cell(ui, Some(pal.header_bg));
                    ui.add_space(6.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(tag_w, 20.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.set_min_width(tag_w);
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(type_tag(result, i))
                                        .small()
                                        .color(egui::Color32::from_rgb(0x3b, 0x86, 0xc6)),
                                )
                                .selectable(false),
                            );
                        },
                    );
                    ui.add_space(6.0);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(result.columns[i].as_str()).color(pal.header_text),
                        )
                        .truncate(),
                    );
                });
                let (_, resp) = r.col(|ui| {
                    grid_cell(ui, stripe);
                    if let Some(cell) = row.get(i) {
                        render_cell(ui, cell, &pal, false);
                    }
                });
                if let Some(cell) = row.get(i) {
                    cell_interactions(&resp, cell, row_idx, i, open_cell, true);
                }
            });
        });
}

pub fn cell_text(cell: &CellValue) -> String {
    match cell {
        CellValue::Null => String::new(),
        CellValue::Text(s) | CellValue::Number(s) => s.clone(),
    }
}

/// Doppio click o menu contestuale: apre il viewer o copia il valore intero.
pub fn cell_interactions(
    resp: &egui::Response,
    cell: &CellValue,
    row: usize,
    col: usize,
    open_cell: &mut Option<(usize, usize)>,
    open_on_double_click: bool,
) {
    if open_on_double_click && resp.double_clicked() {
        *open_cell = Some((row, col));
    }
    resp.context_menu(|ui| {
        if ui.button(t!("view.open_value")).clicked() {
            *open_cell = Some((row, col));
            ui.close();
        }
        if ui.button(t!("view.copy_value")).clicked() {
            ui.ctx().copy_text(cell_text(cell));
            ui.close();
        }
    });
}

pub fn show_value_viewer(ui: &mut egui::Ui, tab: &mut QueryTab) {
    let Some(mut v) = tab.viewer.take() else {
        return;
    };
    let mut open = true;
    let mut copy = false;
    let mut apply = false;
    egui::Window::new(v.title.as_str())
        .id(egui::Id::new(("value_viewer", tab.id)))
        .open(&mut open)
        .default_size([640.0, 420.0])
        .resizable(true)
        .show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                if v.editable {
                    let changed = v.text != v.orig;
                    if ui
                        .add_enabled(changed, egui::Button::new(t!("view.apply")))
                        .on_hover_text(t!("view.apply_hint"))
                        .clicked()
                    {
                        apply = true;
                    }
                    if ui.add_enabled(changed, egui::Button::new(t!("view.restore"))).clicked() {
                        v.text = v.orig.clone();
                    }
                }
                if ui.button(t!("view.copy")).clicked() {
                    copy = true;
                }
                if ui.button(t!("app.find")).on_hover_text(t!("app.find_tip")).clicked() {
                    v.find.open(&v.text, v.caret.selection);
                }
                if let Ok(json) = serde_json::from_str::<serde_json::Value>(&v.text)
                    && (json.is_object() || json.is_array())
                    && ui.button(t!("view.format_json")).clicked()
                    && let Ok(pretty) = serde_json::to_string_pretty(&json)
                {
                    v.text = pretty;
                }
                ui.weak(t!(
                    "view.stats",
                    chars = v.text.chars().count(),
                    lines = v.text.lines().count().max(1),
                    ro = if v.editable { "".to_string() } else { t!("view.read_only").to_string() }
                ));
            });
            ui.separator();
            let (open_find, step) = crate::find_bar::keys(ui);
            if open_find {
                v.find.open(&v.text, v.caret.selection);
            }
            let mut matches = v.find.bar(ui, &v.text, &v.caret, step, v.editable);
            if v.editable && v.find.apply_replace(&mut v.text, &mut v.caret) {
                matches = crate::editor_tools::find_all(&v.text, &v.find.text, v.find.match_case);
            }
            egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
                let edit = egui::TextEdit::multiline(&mut v.text)
                    .font(egui::TextStyle::Monospace)
                    .desired_width(f32::INFINITY)
                    .desired_rows(20)
                    .interactive(true);
                let output = if v.editable {
                    edit.show(ui)
                } else {
                    // &str come buffer: selezionabile e copiabile, ma non modificabile.
                    let mut text: &str = &v.text;
                    egui::TextEdit::multiline(&mut text)
                        .font(egui::TextStyle::Monospace)
                        .desired_width(f32::INFINITY)
                        .desired_rows(20)
                        .show(ui)
                };
                if let Some(rect) = v.find.after(ui, &output, &matches, &mut v.caret) {
                    ui.scroll_to_rect(rect, None);
                }
            });
        });
    if copy {
        ui.ctx().copy_text(v.text.clone());
    }
    if apply && let Some((row, col)) = v.target {
        let e = EditCell { row, col, text: v.text.clone(), focused: false };
        match v.scope {
            None => {
                if let Some(r) = &tab.result {
                    apply_edit(r, &mut tab.edits, e);
                }
            }
            Some(sec) => {
                if let (Some(Ok(r)), Some(state)) = (tab.aux.get(&sec), tab.schema.get_mut(&sec)) {
                    apply_edit(r, &mut state.edits, e);
                }
            }
        }
        v.orig = v.text.clone();
    }
    if open {
        tab.viewer = Some(v);
    }
}

/// Registra il nuovo valore di una cella: se torna uguale all'originale la
/// modifica sparisce.
fn apply_edit(result: &QueryResult, edits: &mut Edits, e: EditCell) {
    let n_rows = result.rows.len();
    if e.row >= n_rows {
        if let Some(cell) = edits
            .inserted
            .get_mut(e.row - n_rows)
            .and_then(|r| r.get_mut(e.col))
        {
            *cell = e.text;
        }
    } else if e.text == cell_text(&result.rows[e.row][e.col]) {
        edits.updated.remove(&(e.row, e.col));
    } else {
        edits.updated.insert((e.row, e.col), e.text);
    }
}

/// CLOB e testi lunghi o su più righe si leggono (e modificano) nella finestra
/// del valore, non nella cella.
fn is_long_value(result: &QueryResult, col: usize, cell: &CellValue) -> bool {
    let lob = result
        .col_types
        .get(col)
        .is_some_and(|t| t.to_uppercase().contains("LOB") || t.to_uppercase().starts_with("LONG"));
    lob || matches!(cell, CellValue::Text(s) if s.len() > 120 || s.contains('\n'))
}

fn start_edit(result: &QueryResult, ge: &mut GridEdit, row: usize, col: usize, text: Option<String>) {
    let inserted = row >= result.rows.len();
    if !col_editable(result, col, inserted) || ge.edits.deleted.contains(&row) {
        return;
    }
    *ge.editing = Some(EditCell {
        row,
        col,
        text: text.unwrap_or_else(|| current_text(result, ge.edits, row, col)),
        focused: false,
    });
}

/// Tastiera della griglia, come DBeaver: frecce per muoversi, Tab/Maiusc+Tab
/// per la cella successiva/precedente (confermando quella in modifica),
/// Invio/F2 o semplicemente scrivere per modificare, Canc per eliminare la riga.
/// Restituisce la riga a cui scorrere se la selezione si è spostata.
fn handle_grid_keys(
    ui: &mut egui::Ui,
    result: &QueryResult,
    ge: &mut GridEdit,
    total: usize,
    open_cell: &mut Option<(usize, usize)>,
) -> Option<usize> {
    use egui::{Key, Modifiers};
    let n_cols = result.columns.len();
    if total == 0 || n_cols == 0 {
        return None;
    }
    let was_editing = ge.editing.is_some();
    if !was_editing && ui.ctx().egui_wants_keyboard_input() {
        return None;
    }
    let key = |ui: &mut egui::Ui, m: Modifiers, k: Key| ui.input_mut(|i| i.consume_key(m, k));

    let fwd = key(ui, Modifiers::NONE, Key::Tab);
    let back = key(ui, Modifiers::SHIFT, Key::Tab);
    let (mut r, mut c) = ge.sel.unwrap_or((0, 0));
    r = r.min(total - 1);
    c = c.min(n_cols - 1);
    let mut moved = false;

    if fwd || back {
        if let Some(e) = ge.editing.take() {
            apply_edit(result, ge.edits, e);
        }
        let lin = r * n_cols + c;
        let lin = if fwd { lin + 1 } else { lin.saturating_sub(1) }.min(total * n_cols - 1);
        (r, c) = (lin / n_cols, lin % n_cols);
        moved = true;
        if was_editing {
            start_edit(result, ge, r, c, None);
        }
    } else if !was_editing {
        if key(ui, Modifiers::NONE, Key::ArrowDown) {
            r = (r + 1).min(total - 1);
            moved = true;
        }
        if key(ui, Modifiers::NONE, Key::ArrowUp) {
            r = r.saturating_sub(1);
            moved = true;
        }
        if key(ui, Modifiers::NONE, Key::ArrowRight) {
            c = (c + 1).min(n_cols - 1);
            moved = true;
        }
        if key(ui, Modifiers::NONE, Key::ArrowLeft) {
            c = c.saturating_sub(1);
            moved = true;
        }
        if ge.sel.is_some() {
            if key(ui, Modifiers::SHIFT, Key::Enter) {
                *open_cell = Some((r, c));
            } else if key(ui, Modifiers::NONE, Key::Enter) || key(ui, Modifiers::NONE, Key::F2) {
                start_edit(result, ge, r, c, None);
            } else if key(ui, Modifiers::NONE, Key::Delete) {
                let n_rows = result.rows.len();
                if r < n_rows {
                    if !ge.edits.deleted.remove(&r) {
                        ge.edits.deleted.insert(r);
                    }
                } else if r - n_rows < ge.edits.inserted.len() {
                    ge.edits.inserted.remove(r - n_rows);
                    r = r.saturating_sub(1);
                    moved = true;
                }
            } else {
                let typed = ui.input(|i| {
                    i.events.iter().find_map(|e| match e {
                        egui::Event::Text(t) if !t.chars().any(char::is_control) => Some(t.clone()),
                        _ => None,
                    })
                });
                if let Some(t) = typed {
                    start_edit(result, ge, r, c, Some(t));
                }
            }
        }
    }

    if moved || ge.sel.is_none() && (fwd || back) {
        *ge.sel = Some((r, c));
        Some(r)
    } else {
        None
    }
}
