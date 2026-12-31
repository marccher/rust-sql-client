use crate::connections::{self, SavedConnection, Store};
use crate::db::oracle::OracleConnection;
use rust_i18n::t;
use std::sync::mpsc::{self, Receiver};

#[derive(Default, Clone)]
struct Draft {
    id: Option<u64>,
    name: String,
    host: String,
    port: String,
    service: String,
    user: String,
    color: Option<[u8; 3]>,
    /// Vuota = lascia invariata quella salvata.
    password: String,
    show_password: bool,
}

impl Draft {
    fn new() -> Self {
        Self {
            port: "1521".into(),
            ..Default::default()
        }
    }

    fn from(c: &SavedConnection) -> Self {
        Self {
            id: Some(c.id),
            name: c.name.clone(),
            host: c.host.clone(),
            port: c.port.to_string(),
            service: c.service_name.clone(),
            user: c.username.clone(),
            color: c.color,
            password: String::new(),
            show_password: false,
        }
    }

    fn to_saved(&self, id: u64) -> Result<SavedConnection, String> {
        let port: u16 = self.port.trim().parse().map_err(|_| t!("conn_dialog.invalid_port").to_string())?;
        for (v, what) in [
            (&self.name, t!("conn_dialog.name")),
            (&self.host, t!("conn_dialog.host")),
            (&self.service, t!("conn_dialog.service")),
            (&self.user, t!("conn_dialog.user")),
        ] {
            if v.trim().is_empty() {
                return Err(t!("conn_dialog.required", what = what).to_string());
            }
        }
        Ok(SavedConnection {
            id,
            name: self.name.trim().into(),
            host: self.host.trim().into(),
            port,
            service_name: self.service.trim().into(),
            username: self.user.trim().into(),
            color: self.color,
        })
    }
}

pub enum DialogEvent {
    Saved(u64),
    Deleted(u64),
}

#[derive(Default)]
pub struct ConnDialog {
    pub open: bool,
    draft: Draft,
    test_rx: Option<Receiver<Result<(), String>>>,
    /// (successo, testo)
    message: Option<(bool, String)>,
}

impl ConnDialog {
    pub fn open_new(&mut self) {
        self.open = true;
        self.draft = Draft::new();
        self.message = None;
    }

    pub fn open_edit(&mut self, c: &SavedConnection) {
        self.open = true;
        self.draft = Draft::from(c);
        self.message = None;
    }

    fn start_test(&mut self, ctx: &egui::Context) {
        let id = self.draft.id.unwrap_or(0);
        let saved = match self.draft.to_saved(id) {
            Ok(s) => s,
            Err(e) => {
                self.message = Some((false, e));
                return;
            }
        };
        let password = if self.draft.password.is_empty() && self.draft.id.is_some() {
            match connections::get_password(id) {
                Ok(p) => p,
                Err(e) => {
                    self.message = Some((false, e));
                    return;
                }
            }
        } else {
            self.draft.password.trim_end_matches(['\r', '\n']).to_string()
        };
        let cfg = saved.config_with(password);
        let (tx, rx) = mpsc::channel();
        self.test_rx = Some(rx);
        self.message = None;
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let res = OracleConnection::connect(&cfg).map(|_| ()).map_err(|e| e.to_string());
            let _ = tx.send(res);
            ctx.request_repaint();
        });
    }

    pub fn show(&mut self, ctx: &egui::Context, store: &mut Store) -> Vec<DialogEvent> {
        let mut events = Vec::new();
        if !self.open {
            return events;
        }
        if let Some(rx) = &self.test_rx
            && let Ok(res) = rx.try_recv()
        {
            self.test_rx = None;
            self.message = Some(match res {
                Ok(()) => (true, t!("conn_dialog.test_ok").to_string()),
                Err(e) => (false, e),
            });
        }

        let mut open = self.open;
        let mut save = false;
        let mut delete = false;
        let mut test = false;
        let mut cancel_test = false;
        let mut select: Option<Option<u64>> = None;
        let mut used_colors: Vec<[u8; 3]> = Vec::new();
        for c in store.connections.iter().filter(|c| Some(c.id) != self.draft.id) {
            if let Some(rgb) = c.color
                && !used_colors.contains(&rgb)
            {
                used_colors.push(rgb);
            }
        }
        egui::Modal::new(egui::Id::new("connections_dialog")).show(ctx, |ui| {
                ui.set_width(640.0);
                ui.horizontal(|ui| {
                    ui.heading(t!("conn_dialog.title"));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button(t!("conn_dialog.close")).clicked() {
                            open = false;
                        }
                    });
                });
                ui.separator();
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(170.0);
                        ui.strong(t!("conn_dialog.saved_list"));
                        egui::ScrollArea::vertical()
                            .id_salt("conn_list")
                            .max_height(240.0)
                            .show(ui, |ui| {
                                for c in &store.connections {
                                    if ui
                                        .selectable_label(self.draft.id == Some(c.id), &c.name)
                                        .clicked()
                                    {
                                        select = Some(Some(c.id));
                                    }
                                }
                            });
                        if ui.button(t!("conn_dialog.new")).clicked() {
                            select = Some(None);
                        }
                    });
                    ui.separator();
                    ui.vertical(|ui| {
                        egui::Grid::new("conn_form").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                            let d = &mut self.draft;
                            let field = |ui: &mut egui::Ui, label: &str, v: &mut String| {
                                ui.label(label);
                                ui.add(egui::TextEdit::singleline(v).desired_width(300.0));
                                ui.end_row();
                            };
                            field(ui, &t!("conn_dialog.name"), &mut d.name);
                            field(ui, &t!("conn_dialog.host"), &mut d.host);
                            field(ui, &t!("conn_dialog.port"), &mut d.port);
                            field(ui, &t!("conn_dialog.service"), &mut d.service);
                            field(ui, &t!("conn_dialog.user"), &mut d.user);
                            ui.label(t!("conn_dialog.password"));
                            let hint = if d.id.is_some() { t!("conn_dialog.unchanged") } else { "".into() };
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut d.password)
                                        .password(!d.show_password)
                                        .hint_text(hint)
                                        .desired_width(270.0),
                                );
                                ui.toggle_value(&mut d.show_password, "👁");
                            });
                            ui.end_row();
                            ui.label(t!("conn_dialog.color"));
                            ui.horizontal(|ui| {
                                let mut on = d.color.is_some();
                                if ui.checkbox(&mut on, "").changed() {
                                    d.color = on.then_some([215, 128, 134]);
                                }
                                if let Some(rgb) = d.color.as_mut() {
                                    ui.color_edit_button_srgb(rgb);
                                    // Scelta rapida tra i colori già usati da altre connessioni.
                                    for used in &used_colors {
                                        let [r, g, b] = *used;
                                        let swatch = egui::Button::new("").fill(egui::Color32::from_rgb(r, g, b)).min_size(egui::vec2(18.0, 18.0));
                                        if ui.add(swatch).on_hover_text(t!("conn_dialog.use_color")).clicked() {
                                            *rgb = *used;
                                        }
                                    }
                                }
                            });
                            ui.end_row();
                        });
                        ui.add_space(6.0);
                        ui.weak(t!("conn_dialog.password_note"));
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            let testing = self.test_rx.is_some();
                            if testing {
                                if ui.button(t!("conn_dialog.cancel_test")).clicked() {
                                    cancel_test = true;
                                }
                            } else if ui.button(t!("conn_dialog.test")).clicked() {
                                test = true;
                            }
                            if ui.button(t!("conn_dialog.save")).clicked() {
                                save = true;
                            }
                            if ui
                                .add_enabled(self.draft.id.is_some(), egui::Button::new(t!("conn_dialog.delete")))
                                .clicked()
                            {
                                delete = true;
                            }
                            if testing {
                                ui.spinner();
                            }
                        });
                        if let Some((ok, msg)) = &self.message {
                            let color = if *ok {
                                egui::Color32::from_rgb(0x2e, 0x9e, 0x44)
                            } else {
                                egui::Color32::from_rgb(200, 0, 0)
                            };
                            ui.colored_label(color, msg.as_str());
                        }
                    });
                });
            });
        self.open = open;
        // Scartare il receiver abbandona il test in corso: l'esito del thread viene ignorato.
        if cancel_test || !open {
            self.test_rx = None;
        }

        if let Some(sel) = select {
            self.message = None;
            self.draft = match sel.and_then(|id| store.get(id)) {
                Some(c) => Draft::from(c),
                None => Draft::new(),
            };
        }
        if test {
            self.start_test(ctx);
        }
        if save {
            let id = self.draft.id.unwrap_or_else(|| store.alloc_id());
            match self.draft.to_saved(id) {
                Err(e) => self.message = Some((false, e)),
                Ok(saved) => {
                    let mut err = None;
                    if !self.draft.password.is_empty()
                        && let Err(e) = connections::set_password(id, &self.draft.password)
                    {
                        err = Some(e);
                    }
                    store.upsert(saved);
                    if let Err(e) = store.save() {
                        err = Some(e);
                    }
                    self.draft.id = Some(id);
                    self.draft.password.clear();
                    self.message = Some(match err {
                        Some(e) => (false, e),
                        None => (true, t!("conn_dialog.saved").to_string()),
                    });
                    events.push(DialogEvent::Saved(id));
                }
            }
        }
        if delete && let Some(id) = self.draft.id {
            store.remove(id);
            let _ = store.save();
            self.draft = Draft::new();
            self.message = None;
            events.push(DialogEvent::Deleted(id));
        }
        events
    }
}
