use crate::db::oracle::OracleConnection;
use crate::db::pool::ConnectionPool;
use crate::db::{ConnectionConfig, QueryResult};
use crate::tab::{PAGE_SIZE, QueryStatus, QueryTab};
use egui_code_editor::{CodeEditor, ColorTheme, Syntax};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

/// Quante query possono girare insieme (una connessione ciascuna).
const POOL_MAX_CONNECTIONS: usize = 4;
const POOL_ACQUIRE_TIMEOUT: Duration = Duration::from_secs(10);
/// Una connessione libera da più di così viene chiusa; alla richiesta
/// successiva se ne apre una nuova.
const POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Clone, Copy)]
enum Action {
    Run,
    LoadMore,
}

pub struct SqlClientApp {
    tabs: Vec<QueryTab>,
    active_tab: usize,
    next_tab_id: u64,
    pool: Arc<ConnectionPool>,
    syntax: Syntax,
}

impl SqlClientApp {
    pub fn new(_cc: &eframe::CreationContext<'_>) -> Self {
        let config = ConnectionConfig {
            host: std::env::var("ORA_HOST").unwrap_or_default(),
            port: std::env::var("ORA_PORT")
                .ok()
                .and_then(|p| p.parse().ok())
                .unwrap_or(1521),
            service_name: std::env::var("ORA_SERVICE").unwrap_or_default(),
            username: std::env::var("ORA_USER").unwrap_or_default(),
            password: std::env::var("ORA_PASSWORD").unwrap_or_default(),
        };

        let pool = ConnectionPool::new(
            config,
            POOL_MAX_CONNECTIONS,
            POOL_IDLE_TIMEOUT,
            Box::new(OracleConnection::connect),
        );

        // Costruita una volta sola (non a ogni frame).
        let mut syntax = Syntax::sql().with_case_sensitive(false);
        syntax.keywords.extend([
            "CONNECT", "PRIOR", "START", "MERGE", "EXCEPTION", "PRAGMA", "DECLARE", "BEGIN",
            "LOOP", "REGEXP_LIKE", "ROWNUM", "FETCH", "OFFSET",
        ]);

        Self {
            tabs: vec![QueryTab::new(1, "Tab 1")],
            active_tab: 0,
            next_tab_id: 2,
            pool,
            syntax,
        }
    }

    fn new_tab(&mut self) {
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        self.tabs.push(QueryTab::new(id, format!("Tab {id}")));
        self.active_tab = self.tabs.len() - 1;
    }

    fn close_tab(&mut self, idx: usize) {
        if self.tabs.len() == 1 {
            return;
        }
        self.tabs.remove(idx);
        if self.active_tab >= self.tabs.len() {
            self.active_tab = self.tabs.len() - 1;
        }
    }

    /// Lancia una pagina su un thread di lavoro. `load_more = false` è
    /// "Esegui" (riparte da zero), `true` è "Carica altre" (riparte da dove
    /// sei arrivato). In entrambi i casi la connessione torna nel pool appena
    /// la pagina è letta: nessun tab tiene una connessione occupata.
    fn start_query(&mut self, ctx: &egui::Context, tab_idx: usize, load_more: bool) {
        let tab = &mut self.tabs[tab_idx];
        if matches!(tab.status, QueryStatus::Running) {
            return;
        }

        let offset = if load_more {
            tab.result.as_ref().map_or(0, |r| r.rows.len())
        } else {
            tab.executed_sql = tab.sql.clone();
            tab.result = None;
            0
        };
        if tab.executed_sql.trim().is_empty() {
            return;
        }

        let sql = tab.executed_sql.clone();
        let pool = Arc::clone(&self.pool);
        let ctx = ctx.clone();
        let (tx, rx) = mpsc::channel();
        tab.pending = Some(rx);
        tab.status = QueryStatus::Running;

        std::thread::spawn(move || {
            let start = Instant::now();
            let outcome = pool
                .acquire(POOL_ACQUIRE_TIMEOUT)
                .and_then(|mut conn| conn.execute_query(&sql, offset, PAGE_SIZE))
                .map(|page| (page, start.elapsed().as_millis()))
                .map_err(|e| e.to_string());
            let _ = tx.send(outcome);
            ctx.request_repaint();
        });
    }

    fn poll_pending(&mut self) {
        for tab in &mut self.tabs {
            let Some(rx) = &tab.pending else {
                continue;
            };
            let msg = match rx.try_recv() {
                Ok(m) => m,
                Err(mpsc::TryRecvError::Empty) => continue,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Err("Il thread di esecuzione si è interrotto in modo inatteso".to_string())
                }
            };
            tab.pending = None;

            match msg {
                Ok((page, elapsed_ms)) => {
                    tab.status = QueryStatus::Success { elapsed_ms };
                    match &mut tab.result {
                        // "Carica altre": accoda alle righe già mostrate.
                        Some(existing) => {
                            existing.rows.extend(page.rows);
                            existing.has_more = page.has_more;
                        }
                        None => tab.result = Some(page),
                    }
                }
                Err(e) => tab.status = QueryStatus::Error(e),
            }
        }
    }
}

impl eframe::App for SqlClientApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.poll_pending();
        let ctx = ui.ctx().clone();

        // Le azioni si raccolgono nei closure e si applicano dopo: dentro i
        // closure `self.tabs` è già preso in prestito dalla UI.
        let mut select: Option<usize> = None;
        let mut close: Option<usize> = None;
        let mut add_tab = false;

        egui::Panel::top("tabs").show(ui, |ui| {
            ui.horizontal(|ui| {
                for (i, tab) in self.tabs.iter().enumerate() {
                    if ui
                        .selectable_label(i == self.active_tab, tab.title.as_str())
                        .clicked()
                    {
                        select = Some(i);
                    }
                    if self.tabs.len() > 1 && ui.small_button("×").clicked() {
                        close = Some(i);
                    }
                }
                if ui.button("+").clicked() {
                    add_tab = true;
                }
            });
        });

        if let Some(i) = select {
            self.active_tab = i;
        }
        if let Some(i) = close {
            self.close_tab(i);
        }
        if add_tab {
            self.new_tab();
        }

        let tab_idx = self.active_tab;
        let mut action: Option<Action> = None;

        egui::CentralPanel::default().show(ui, |ui| {
            let tab = &mut self.tabs[tab_idx];
            let running = matches!(tab.status, QueryStatus::Running);
            let has_more = tab.result.as_ref().is_some_and(|r| r.has_more);

            // Ctrl/Cmd+Invio esegue, come negli altri client SQL. Va
            // consumato PRIMA dell'editor, altrimenti inserisce un a-capo.
            let shortcut = ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter));
            if shortcut && !running {
                action = Some(Action::Run);
            }

            ui.horizontal(|ui| {
                if ui
                    .add_enabled(!running, egui::Button::new("▶ Esegui"))
                    .clicked()
                {
                    action = Some(Action::Run);
                }
                if ui
                    .add_enabled(
                        !running && has_more,
                        egui::Button::new(format!("Carica altre {PAGE_SIZE}")),
                    )
                    .clicked()
                {
                    action = Some(Action::LoadMore);
                }

                match &tab.status {
                    QueryStatus::Idle => {
                        ui.label("Pronto");
                    }
                    QueryStatus::Running => {
                        ui.spinner();
                        ui.label("Esecuzione in corso...");
                    }
                    QueryStatus::Success { elapsed_ms } => {
                        let shown = tab.result.as_ref().map_or(0, |r| r.rows.len());
                        let plus = if has_more { "+" } else { "" };
                        ui.colored_label(
                            egui::Color32::GREEN,
                            format!("OK · {elapsed_ms} ms · {shown}{plus} righe"),
                        );
                    }
                    QueryStatus::Error(e) => {
                        ui.colored_label(egui::Color32::RED, e.as_str());
                    }
                }
            });

            ui.separator();

            CodeEditor::default()
                .id_source(format!("editor_{}", tab.id))
                .with_rows(12)
                .with_fontsize(14.0)
                .with_theme(ColorTheme::GRUVBOX)
                .with_numlines(true)
                .show(ui, &mut tab.sql, &self.syntax);

            ui.separator();

            if let Some(result) = &tab.result {
                render_results_table(ui, result);
            }
        });

        match action {
            Some(Action::Run) => self.start_query(&ctx, tab_idx, false),
            Some(Action::LoadMore) => self.start_query(&ctx, tab_idx, true),
            None => {}
        }
    }
}

/// Griglia con scroll virtuale: vengono disegnate solo le righe visibili.
fn render_results_table(ui: &mut egui::Ui, result: &QueryResult) {
    use egui_extras::{Column, TableBuilder};

    egui::ScrollArea::horizontal().show(ui, |ui| {
        let mut builder = TableBuilder::new(ui)
            .striped(true)
            .resizable(true)
            .cell_layout(egui::Layout::left_to_right(egui::Align::Center));

        for _ in &result.columns {
            builder = builder.column(Column::initial(120.0).at_least(60.0).clip(true));
        }

        builder
            .header(22.0, |mut header| {
                for col in &result.columns {
                    header.col(|ui| {
                        ui.strong(col.as_str());
                    });
                }
            })
            .body(|body| {
                body.rows(20.0, result.rows.len(), |mut row| {
                    let idx = row.index();
                    for cell in &result.rows[idx] {
                        row.col(|ui| {
                            ui.label(cell.to_string());
                        });
                    }
                });
            });
    });
}
