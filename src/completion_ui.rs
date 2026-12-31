use rust_i18n::t;
use crate::completion::{self, Item, Kind};
use crate::schema::Schema;
use crate::tab::QueryTab;
use egui::text::CCursor;
use egui::text_selection::CCursorRange;
use egui::text_edit::{TextEditOutput, TextEditState};
use std::collections::BTreeSet;

const ROW_H: f32 = 20.0;
const VISIBLE_ROWS: usize = 10;

pub struct Popup {
    pub tab_id: u64,
    pub word_start: usize,
    pub selected: usize,
}

#[derive(Default)]
pub struct Keys {
    open: bool,
    nav: i32,
    accept: bool,
    close: bool,
}

/// Va chiamata PRIMA dell'editor: i tasti devono essere consumati prima che
/// li veda il TextEdit (Invio altrimenti inserirebbe un a-capo).
pub fn read_keys(ui: &egui::Ui, popup_open: bool) -> Keys {
    use egui::{Key, Modifiers};
    let mut k = Keys::default();
    ui.input_mut(|i| {
        k.open = i.consume_key(Modifiers::CTRL, Key::Space);
        if popup_open {
            if i.consume_key(Modifiers::NONE, Key::ArrowDown) {
                k.nav = 1;
            }
            if i.consume_key(Modifiers::NONE, Key::ArrowUp) {
                k.nav = -1;
            }
            if i.consume_key(Modifiers::NONE, Key::Enter)
                || i.consume_key(Modifiers::NONE, Key::Tab)
            {
                k.accept = true;
            }
            if i.consume_key(Modifiers::NONE, Key::Escape) {
                k.close = true;
            }
        }
    });
    k
}

fn byte_of(s: &str, char_idx: usize) -> usize {
    s.char_indices().nth(char_idx).map_or(s.len(), |(b, _)| b)
}

/// Va chiamata DOPO l'editor, con il suo output.
pub fn update(
    ui: &mut egui::Ui,
    popup: &mut Option<Popup>,
    keys: Keys,
    tab: &mut QueryTab,
    output: &TextEditOutput,
    schema: &Schema,
    keywords: &BTreeSet<&'static str>,
) {
    let Some(range) = output.cursor_range else {
        return;
    };
    let cursor: usize = range.primary.index.into();
    let ctx = ui.ctx().clone();

    // "." appena digitato: apre da solo, come DBeaver.
    let dot_typed = output.response.changed()
        && cursor > 0
        && tab.sql.chars().nth(cursor - 1) == Some('.');

    if popup.as_ref().is_some_and(|p| p.tab_id != tab.id) {
        *popup = None;
    }

    if keys.open || dot_typed {
        if keys.open {
            schema.retry_failed();
        }
        let a = completion::analyze(&tab.sql, cursor);
        *popup = Some(Popup {
            tab_id: tab.id,
            word_start: a.word_start,
            selected: 0,
        });
    }
    if keys.close {
        *popup = None;
    }
    let Some(p) = popup.as_mut() else {
        return;
    };

    let analysis = completion::analyze(&tab.sql, cursor);
    // Spazio, virgola, parentesi... spostano l'inizio della parola: chiude.
    if analysis.word_start != p.word_start {
        *popup = None;
        return;
    }

    let (items, loading) = completion::candidates(&analysis, schema, &ctx, keywords);
    if items.is_empty() && !loading {
        *popup = None;
        return;
    }
    if !items.is_empty() {
        let n = items.len() as i32;
        p.selected = ((p.selected as i32 + keys.nav).rem_euclid(n)) as usize;
    }

    let mut chosen = (keys.accept && !items.is_empty()).then_some(p.selected);
    let cursor_rect = output
        .galley
        .pos_from_cursor(range.primary)
        .translate(output.galley_pos.to_vec2());
    if let Some(i) = draw(&ctx, cursor_rect, &items, p.selected, keys.nav != 0, loading) {
        chosen = Some(i);
    }

    if let Some(i) = chosen {
        let start = analysis.word_start;
        let (b0, b1) = (byte_of(&tab.sql, start), byte_of(&tab.sql, cursor));
        tab.sql.replace_range(b0..b1, &items[i].insert);
        let new_pos = start + items[i].insert.chars().count();
        let id = output.response.id;
        if let Some(mut st) = TextEditState::load(&ctx, id) {
            st.cursor
                .set_char_range(Some(CCursorRange::one(CCursor::new(new_pos))));
            st.store(&ctx, id);
        }
        ctx.memory_mut(|m| m.request_focus(id));
        tab.cursor = new_pos;
        *popup = None;
        ctx.request_repaint();
    }
}

fn draw(
    ctx: &egui::Context,
    cursor_rect: egui::Rect,
    items: &[Item],
    selected: usize,
    scroll: bool,
    loading: bool,
) -> Option<usize> {
    let mut clicked = None;
    let visible = items.len().clamp(1, VISIBLE_ROWS);
    let list_h = ROW_H * visible as f32;
    // Sotto il cursore se c'è spazio per le righe, altrimenti sopra.
    let needed = list_h + 24.0;
    let below = ctx.content_rect().bottom() - cursor_rect.bottom();
    let flip = below < needed && cursor_rect.top() > below;
    let (anchor, pivot) = if flip {
        (cursor_rect.left_top() - egui::vec2(0.0, 2.0), egui::Align2::LEFT_BOTTOM)
    } else {
        (cursor_rect.left_bottom() + egui::vec2(0.0, 2.0), egui::Align2::LEFT_TOP)
    };
    egui::Area::new(egui::Id::new("completion_popup"))
        .order(egui::Order::Foreground)
        .pivot(pivot)
        .fixed_pos(anchor)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_width(380.0);
                egui::ScrollArea::vertical()
                    .min_scrolled_height(list_h)
                    .max_height(list_h)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for (i, it) in items.iter().enumerate() {
                            let (rect, resp) = ui.allocate_exact_size(
                                egui::vec2(ui.available_width(), ROW_H),
                                egui::Sense::click(),
                            );
                            let sel = i == selected;
                            if sel {
                                ui.painter().rect_filled(rect, 2.0, ui.visuals().selection.bg_fill);
                                if scroll {
                                    resp.scroll_to_me(None);
                                }
                            } else if resp.hovered() {
                                ui.painter()
                                    .rect_filled(rect, 2.0, ui.visuals().widgets.hovered.weak_bg_fill);
                            }
                            let (icon, color) = match it.kind {
                                Kind::Table => ("■", egui::Color32::from_rgb(0x4a, 0x90, 0xd9)),
                                Kind::Column => ("☰", egui::Color32::from_rgb(0x6a, 0xa8, 0x4f)),
                                Kind::Keyword => ("♦", egui::Color32::from_rgb(0xa0, 0x50, 0x90)),
                            };
                            let font = egui::FontId::proportional(13.0);
                            let text_color = ui.visuals().text_color();
                            let p = ui.painter();
                            p.text(rect.left_center() + egui::vec2(6.0, 0.0), egui::Align2::LEFT_CENTER, icon, font.clone(), color);
                            p.text(rect.left_center() + egui::vec2(24.0, 0.0), egui::Align2::LEFT_CENTER, &it.label, font.clone(), text_color);
                            p.text(rect.right_center() - egui::vec2(6.0, 0.0), egui::Align2::RIGHT_CENTER, &it.detail, font, ui.visuals().weak_text_color());
                            if resp.clicked() {
                                clicked = Some(i);
                            }
                        }
                        if loading {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.weak(t!("completion_ui.loading"));
                            });
                        }
                    });
            });
        });
    clicked
}
