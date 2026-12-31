//! Ricerca nel testo riutilizzabile (editor SQL, valore di una cella, DDL):
//! barra con prossimo/precedente, evidenziazione e salto all'occorrenza.

use crate::editor_tools::{find, find_all};
use crate::view::palette;
use egui::text::CCursor;
use egui::text_edit::{TextEditOutput, TextEditState};
use egui::text_selection::CCursorRange;
use rust_i18n::t;

/// Posizione del cursore e selezione (indici in caratteri) del testo cercato.
#[derive(Default, Clone, Copy)]
pub struct Caret {
    pub cursor: usize,
    pub selection: Option<(usize, usize)>,
}

#[derive(Default)]
pub struct FindState {
    pub open: bool,
    pub text: String,
    pub match_case: bool,
    pub replace: String,
    /// Sostituzione richiesta dalla barra: `true` = tutte le occorrenze.
    pending: Option<bool>,
    focus: bool,
    /// Selezione da applicare al testo al prossimo frame (indici in caratteri).
    jump: Option<(usize, usize)>,
    /// Scroll orizzontale (px) da applicare al prossimo frame.
    reveal_dx: f32,
}

/// Scorciatoie: (apri la barra, passo successivo/precedente: `Some(true)` = indietro).
pub fn keys(ui: &egui::Ui) -> (bool, Option<bool>) {
    use egui::{Key, Modifiers};
    ui.input_mut(|i| {
        let open = i.consume_key(Modifiers::COMMAND, Key::F);
        let next = i.consume_key(Modifiers::COMMAND, Key::G) || i.consume_key(Modifiers::NONE, Key::F3);
        let prev = i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::G)
            || i.consume_key(Modifiers::SHIFT, Key::F3);
        (open, if prev { Some(true) } else if next { Some(false) } else { None })
    })
}

impl FindState {
    /// Apre la barra; se c'è una selezione su una sola riga la usa come testo cercato.
    pub fn open(&mut self, text: &str, selection: Option<(usize, usize)>) {
        self.open = true;
        self.focus = true;
        if let Some((a, b)) = selection {
            let sel: String = text.chars().skip(a).take(b - a).collect();
            if !sel.contains('\n') {
                self.text = sel;
            }
        }
    }

    /// Da chiamare prima di disegnare il testo: applica lo scroll orizzontale
    /// richiesto dall'ultimo salto.
    pub fn reveal(&mut self, ui: &egui::Ui) {
        let dx = std::mem::take(&mut self.reveal_dx);
        if dx != 0.0 {
            ui.scroll_with_delta(egui::vec2(-dx, 0.0));
        }
    }

    /// Disegna la barra (se aperta) e prepara il salto per `step`
    /// (`Some(true)` = precedente). Con `can_replace` mostra anche la riga
    /// "Sostituisci". Restituisce le occorrenze.
    pub fn bar(
        &mut self,
        ui: &mut egui::Ui,
        text: &str,
        caret: &Caret,
        mut step: Option<bool>,
        can_replace: bool,
    ) -> Vec<(usize, usize)> {
        if !self.open {
            return Vec::new();
        }
        let matches = find_all(text, &self.text, self.match_case);
        ui.horizontal(|ui| {
            ui.label(t!("app.find_label"));
            let r = ui.add(egui::TextEdit::singleline(&mut self.text).desired_width(220.0));
            if std::mem::take(&mut self.focus) {
                r.request_focus();
            }
            if r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.open = false;
            }
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                step = Some(ui.input(|i| i.modifiers.shift));
            }
            if ui.button("⏶").on_hover_text(t!("app.find_prev")).clicked() {
                step = Some(true);
            }
            if ui.button("⏷").on_hover_text(t!("app.find_next")).clicked() {
                step = Some(false);
            }
            ui.checkbox(&mut self.match_case, "Aa").on_hover_text(t!("app.match_case"));
            if matches.is_empty() {
                if !self.text.is_empty() {
                    ui.colored_label(palette(ui).error, t!("app.no_results"));
                }
            } else {
                let current = matches.iter().position(|&m| Some(m) == caret.selection);
                ui.label(match current {
                    Some(i) => t!("app.match_of", i = i + 1, total = matches.len()).to_string(),
                    None => t!("app.n_results", n = matches.len()).to_string(),
                });
            }
            if ui.button("✖").clicked() {
                self.open = false;
            }
        });
        if can_replace {
            ui.horizontal(|ui| {
                ui.label(t!("app.replace_label"));
                let r = ui.add(egui::TextEdit::singleline(&mut self.replace).desired_width(220.0));
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    self.pending = Some(false);
                }
                if ui.button(t!("app.replace")).clicked() {
                    self.pending = Some(false);
                }
                if ui.button(t!("app.replace_all")).clicked() {
                    self.pending = Some(true);
                }
            });
        }
        if let Some(back) = step {
            let from = match (caret.selection, back) {
                (Some((a, _)), true) => a,
                (Some((_, b)), false) => b,
                (None, _) => caret.cursor,
            };
            self.jump = find(text, &self.text, from, back, self.match_case);
        }
        matches
    }

    pub fn replace_pending(&self) -> bool {
        self.pending.is_some()
    }

    /// Esegue la sostituzione richiesta dalla barra: l'occorrenza selezionata
    /// (poi si passa alla successiva) oppure tutte. Restituisce `true` se il testo è cambiato.
    pub fn apply_replace(&mut self, text: &mut String, caret: &mut Caret) -> bool {
        let Some(all) = self.pending.take() else {
            return false;
        };
        let hits = find_all(text, &self.text, self.match_case);
        let targets: Vec<(usize, usize)> = if all {
            hits
        } else {
            hits.into_iter().filter(|&h| Some(h) == caret.selection).collect()
        };
        if targets.is_empty() {
            // Nessuna occorrenza selezionata: si passa alla prima utile.
            self.jump = find(text, &self.text, caret.selection.map_or(caret.cursor, |s| s.1), false, self.match_case);
            return false;
        }
        let byte_of = |s: &str, i: usize| s.char_indices().nth(i).map_or(s.len(), |(b, _)| b);
        for &(a, b) in targets.iter().rev() {
            let (b0, b1) = (byte_of(text, a), byte_of(text, b));
            text.replace_range(b0..b1, &self.replace);
        }
        let first = targets[0].0;
        caret.selection = None;
        caret.cursor = first + self.replace.chars().count();
        if !all {
            self.jump = find(text, &self.text, caret.cursor, false, self.match_case);
        }
        true
    }

    /// Da chiamare dopo aver disegnato il `TextEdit`: evidenzia le occorrenze,
    /// esegue il salto richiesto e aggiorna cursore e selezione. Con un salto
    /// restituisce il rettangolo (schermo) dell'occorrenza, da rendere visibile
    /// con `scroll_to_rect` se il testo sta in una `ScrollArea` esterna.
    pub fn after(
        &mut self,
        ui: &egui::Ui,
        output: &TextEditOutput,
        matches: &[(usize, usize)],
        caret: &mut Caret,
    ) -> Option<egui::Rect> {
        highlight(ui, output, matches, caret.selection);
        if let Some((a, b)) = self.jump.take() {
            let id = output.response.id;
            if let Some(mut st) = TextEditState::load(ui.ctx(), id) {
                st.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(a), CCursor::new(b))));
                st.store(ui.ctx(), id);
            }
            ui.ctx().memory_mut(|m| m.request_focus(id));
            caret.cursor = b;
            caret.selection = Some((a, b));
            // La ScrollArea interna di `egui_code_editor` non accetta target da
            // fuori ma consuma `scroll_delta`: si scrolla al frame dopo (`reveal`).
            let pa = output.galley.pos_from_cursor(CCursor::new(a));
            let pb = output.galley.pos_from_cursor(CCursor::new(b));
            self.reveal_dx = output.galley_pos.x + pb.left() - ui.max_rect().center().x;
            ui.ctx().request_repaint();
            return Some(
                egui::Rect::from_min_max(egui::pos2(pa.left(), pa.top()), egui::pos2(pb.right(), pb.bottom()))
                    .translate(output.galley_pos.to_vec2()),
            );
        }
        if let Some(range) = output.cursor_range {
            let a: usize = range.primary.index.into();
            let b: usize = range.secondary.index.into();
            caret.cursor = a;
            caret.selection = (a != b).then(|| (a.min(b), a.max(b)));
        }
        None
    }
}

/// Evidenzia le occorrenze; quella selezionata ha un colore diverso.
fn highlight(
    ui: &egui::Ui,
    output: &TextEditOutput,
    matches: &[(usize, usize)],
    selection: Option<(usize, usize)>,
) {
    let clip = output.response.rect.intersect(ui.max_rect()).intersect(ui.clip_rect());
    let painter = ui.painter().with_clip_rect(clip);
    let other = egui::Color32::from_rgba_unmultiplied(255, 220, 0, 80);
    let current = egui::Color32::from_rgba_unmultiplied(255, 120, 0, 170);
    for &(from, to) in matches {
        let a = output.galley.pos_from_cursor(CCursor::new(from));
        let b = output.galley.pos_from_cursor(CCursor::new(to));
        if (a.bottom() - b.bottom()).abs() > 1.0 {
            continue;
        }
        let rect = egui::Rect::from_min_max(egui::pos2(a.left(), a.top()), egui::pos2(b.left(), a.bottom()))
            .translate(output.galley_pos.to_vec2());
        if rect.intersects(clip) {
            let color = if selection == Some((from, to)) { current } else { other };
            painter.rect_filled(rect, 2.0, color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(needle: &str, repl: &str, all: bool) -> FindState {
        FindState { text: needle.into(), replace: repl.into(), pending: Some(all), ..Default::default() }
    }

    #[test]
    fn replace_all_handles_length_changes_and_unicode() {
        let mut text = "àb a àb".to_string();
        let mut caret = Caret::default();
        assert!(state("àb", "xyz", true).apply_replace(&mut text, &mut caret));
        assert_eq!(text, "xyz a xyz");
    }

    #[test]
    fn replace_one_only_if_selected_then_jumps_to_next() {
        let mut text = "aa aa".to_string();
        let mut caret = Caret { cursor: 0, selection: Some((3, 5)) };
        let mut st = state("aa", "b", false);
        assert!(st.apply_replace(&mut text, &mut caret));
        assert_eq!(text, "aa b");
        assert_eq!(st.jump, Some((0, 2)));
        let mut caret = Caret::default();
        let mut st = state("aa", "b", false);
        assert!(!st.apply_replace(&mut text, &mut caret));
        assert_eq!(text, "aa b");
    }
}
