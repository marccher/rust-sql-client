use crate::completion;
use rust_i18n::t;
use crate::completion_ui::{self, Popup};
use crate::conn_dialog::{ConnDialog, DialogEvent};
use crate::connections::{self, Store};
use crate::db::oracle::OracleConnection;
use crate::db::pool::ConnectionPool;
use crate::edit::{self, Edits};
use crate::db::{DbConnection, DbError, QueryResult};
use crate::navigator::{self, FolderDlg, Kind, NavAction, NavState};
use crate::tree::Folder;
use crate::object_sql;
use crate::schema::Schema;
use crate::schema_edit;
use crate::snippets::{self, Snippets};
use crate::sql_split;
use crate::workspace::{SavedTab, Workspace};
use crate::tab::{
    ObjectInfo, PAGE_SIZE, QueryStatus, QueryTab, ResultView, SchemaState, Section, TabKind, TxConn,
    ValueViewer,
};
use crate::view::{
    DBEAVER_DARK, DBEAVER_THEME, cell_text, dbeaver_visuals, palette, render_record,
    render_results_table, show_value_viewer,
};
use crate::editor_tools;
use crate::find_bar::{self, Caret};
use egui_code_editor::{CodeEditor, Syntax};

fn byte_of(s: &str, char_idx: usize) -> usize {
    s.char_indices().nth(char_idx).map_or(s.len(), |(b, _)| b)
}
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

/// Quante query possono girare insieme per connessione (una connessione ciascuna).
const POOL_MAX_CONNECTIONS: usize = 4;
const POOL_ACQUIRE_TIMEOUT: Duration = Duration::from_secs(10);
/// Una connessione libera da più di così viene chiusa; alla richiesta
/// successiva se ne apre una nuova.
const POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(120);
const AUX_MAX_ROWS: usize = 50_000;
const FONT_SIZE: f32 = 13.0;

enum Action {
    Run(String),
    /// Script: gli statement si eseguono in ordine, il risultato mostrato è quello dell'ultimo.
    Script(Vec<String>),
    /// Riesegue l'ultima query mantenendo l'ordinamento.
    Resort,
    LoadMore,
    Commit,
    Rollback,
    SetManualTx(bool),
    SaveEdits,
    SaveSchema(Section),
    Cancel,
    Export(crate::export::ExportFormat),
    CancelExport,
}

pub struct SqlClientApp {
    tabs: Vec<QueryTab>,
    active_tab: usize,
    next_tab_id: u64,
    store: Store,
    /// Una "sessione" (pool + metadati) per connessione usata.
    sessions: HashMap<u64, Schema>,
    session_errors: HashMap<u64, String>,
    nav: NavState,
    dialog: ConnDialog,
    snippets: Snippets,
    snippet_dialog: Option<snippets::Dialog>,
    syntax: Syntax,
    dark: bool,
    completion: Option<Popup>,
    last_saved: Workspace,
    about: crate::about::About,
}

impl SqlClientApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        install_table_font(&cc.egui_ctx);
        let store = Store::load();
        let first = store.connections.first().map(|c| c.id);

        // Costruita una volta sola (non a ogni frame).
        let mut syntax = Syntax::sql().with_case_sensitive(false);
        syntax.keywords.extend([
            "CONNECT", "PRIOR", "START", "MERGE", "EXCEPTION", "PRAGMA", "DECLARE", "BEGIN",
            "LOOP", "REGEXP_LIKE", "ROWNUM", "FETCH", "OFFSET",
        ]);

        let ws = Workspace::load();
        let mut tabs: Vec<QueryTab> = ws
            .tabs
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let mut tab = QueryTab::new(i as u64 + 1, format!("Tab {}", i + 1));
                tab.conn = t.conn.filter(|c| store.get(*c).is_some());
                tab.sql = t.sql.clone();
                tab
            })
            .collect();
        if tabs.is_empty() {
            let mut first_tab = QueryTab::new(1, "Tab 1");
            first_tab.conn = first;
            tabs.push(first_tab);
        }
        let next_tab_id = tabs.len() as u64 + 1;
        let active_tab = ws.active.min(tabs.len() - 1);
        let dark = ws.dark;
        let lang = if ws.lang.is_empty() {
            sys_locale::get_locale().unwrap_or_default()
        } else {
            ws.lang.clone()
        };
        let code = LANGUAGES.iter().find(|(c, _)| lang.starts_with(c)).map_or("en", |(c, _)| *c);
        rust_i18n::set_locale(code);
        apply_theme(&cc.egui_ctx, dark);
        if ws.zoom >= 0.5 && ws.zoom <= 4.0 {
            cc.egui_ctx.set_zoom_factor(ws.zoom);
        }

        let mut dialog = ConnDialog::default();
        if store.connections.is_empty() {
            dialog.open_new(vec![]);
        }

        Self {
            about: Default::default(),
            tabs,
            active_tab,
            next_tab_id,
            nav: NavState {
                selected_conn: first,
                query_closed: ws.nav_query_closed,
                conn_closed: ws.nav_conn_closed,
                split: (ws.nav_split > 0.0).then_some(ws.nav_split),
                ..Default::default()
            },
            store,
            sessions: HashMap::new(),
            session_errors: HashMap::new(),
            dialog,
            snippets: Snippets::load(),
            snippet_dialog: None,
            syntax,
            dark,
            completion: None,
            last_saved: ws,
        }
    }

    /// Crea la sessione (il pool si connette al primo uso, non qui).
    fn connect(&mut self, id: u64) {
        self.session_errors.remove(&id);
        let Some(conn) = self.store.get(id) else {
            return;
        };
        match connections::get_password(id) {
            Ok(pw) => {
                let pool = ConnectionPool::new(
                    conn.config_with(pw),
                    POOL_MAX_CONNECTIONS,
                    POOL_IDLE_TIMEOUT,
                    Box::new(OracleConnection::connect),
                );
                self.sessions.insert(id, Schema::new(pool));
            }
            Err(e) => {
                self.session_errors.insert(id, e);
            }
        }
    }

    fn pool_for(&mut self, conn: Option<u64>) -> Result<Arc<ConnectionPool>, String> {
        let id = conn.ok_or_else(|| t!("app.select_connection").to_string())?;
        if !self.sessions.contains_key(&id) && !self.session_errors.contains_key(&id) {
            self.connect(id);
        }
        match self.sessions.get(&id) {
            Some(s) => Ok(Arc::clone(s.pool())),
            None => Err(self
                .session_errors
                .get(&id)
                .cloned()
                .unwrap_or_else(|| t!("app.connection_unavailable").to_string())),
        }
    }

    fn drop_session(&mut self, id: u64) {
        self.sessions.remove(&id);
        self.session_errors.remove(&id);
    }

    fn new_tab(&mut self, conn: Option<u64>, sql: Option<String>) {
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        let mut tab = QueryTab::new(id, format!("Tab {id}"));
        tab.conn = conn.or(self.nav.selected_conn);
        if let Some(sql) = sql {
            tab.sql = sql;
        }
        self.tabs.push(tab);
        self.active_tab = self.tabs.len() - 1;
    }

    fn open_object(&mut self, conn: u64, object_type: &str, name: &str) {
        let existing = self.tabs.iter().position(|t| {
            t.conn == Some(conn)
                && matches!(&t.kind, TabKind::Object(o) if o.object_type == object_type && o.name == name)
        });
        if let Some(i) = existing {
            self.active_tab = i;
            return;
        }
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        let mut tab = QueryTab::new(id, name);
        tab.conn = Some(conn);
        tab.kind = TabKind::Object(ObjectInfo {
            object_type: object_type.to_string(),
            name: name.to_string(),
        });
        if object_sql::has_data(object_type) {
            tab.section = Section::Data;
            tab.auto_run = true;
        } else {
            tab.section = Section::Ddl;
        }
        self.tabs.push(tab);
        self.active_tab = self.tabs.len() - 1;
    }

    /// Salva i tab di query (non gli oggetti) quando qualcosa è cambiato.
    fn save_workspace(&mut self, ctx: &egui::Context) {
        let mut ws = Workspace {
            dark: self.dark,
            lang: rust_i18n::locale().to_string(),
            zoom: ctx.zoom_factor(),
            nav_query_closed: self.nav.query_closed,
            nav_conn_closed: self.nav.conn_closed,
            nav_split: self.nav.split.unwrap_or(0.0),
            ..Default::default()
        };
        for (i, tab) in self.tabs.iter().enumerate() {
            if matches!(tab.kind, TabKind::Query) {
                if i == self.active_tab {
                    ws.active = ws.tabs.len();
                }
                ws.tabs.push(SavedTab {
                    conn: tab.conn,
                    sql: tab.sql.clone(),
                });
            }
        }
        if ws != self.last_saved {
            if ws.save().is_ok() {
                self.last_saved = ws;
            }
        }
    }

    fn close_tab(&mut self, idx: usize) {
        // Il drop della connessione manuale la chiude: modifiche non
        // confermate annullate.
        self.tabs.remove(idx);
        if self.tabs.is_empty() {
            self.new_tab(None, None);
            return;
        }
        if self.active_tab >= self.tabs.len() {
            self.active_tab = self.tabs.len() - 1;
        }
    }

    /// Lancia una pagina su un thread di lavoro. `Some(sql)` è "Esegui"
    /// (riparte da zero), `None` è "Carica altre" (riparte da dove sei
    /// arrivato, sulla stessa query). In entrambi i casi la connessione torna
    /// nel pool appena la pagina è letta: nessun tab tiene una connessione occupata.
    fn start_query(&mut self, ctx: &egui::Context, tab_idx: usize, sql: Option<String>) {
        let tab = &mut self.tabs[tab_idx];
        if matches!(tab.status, QueryStatus::Running) {
            return;
        }

        let is_run = sql.is_some();
        let want_edit = if is_run {
            match &tab.kind {
                TabKind::Query => true,
                TabKind::Object(i) => i.object_type == "TABLE",
            }
        } else {
            tab.result.as_ref().is_some_and(|r| r.source_table.is_some())
        };
        // ORDER BY sulla query intera: l'ordinamento vale per tutte le righe, non solo la pagina.
        let order_by = tab.sort.and_then(|(c, asc)| {
            let name = tab.result.as_ref()?.columns.get(c)?.replace('"', "\"\"");
            Some(format!(" ORDER BY \"{name}\" {}", if asc { "ASC" } else { "DESC" }))
        });
        let offset = match sql {
            None => tab.result.as_ref().map_or(0, |r| r.rows.len()),
            Some(sql) => {
                let old_sql = std::mem::replace(&mut tab.executed_sql, sql);
                tab.prev = tab.result.take().map(|r| (r, old_sql));
                tab.dml_msg = None;
                tab.selected_row = None;
                tab.edits = Edits::default();
                tab.editing = None;
                tab.sel_cell = None;
                0
            }
        };
        if tab.executed_sql.trim().is_empty() {
            return;
        }
        let sql = tab.executed_sql.clone();
        let script = std::mem::take(&mut tab.script);
        let conn = tab.conn;
        let pool = match self.pool_for(conn) {
            Ok(p) => p,
            Err(e) => {
                self.tabs[tab_idx].status = QueryStatus::Error(e);
                return;
            }
        };

        let tab = &mut self.tabs[tab_idx];
        let ctx = ctx.clone();
        let (tx, rx) = mpsc::channel();
        tab.pending = Some(rx);
        tab.status = QueryStatus::Running;

        let manual = tab.manual_tx;
        let slot = Arc::clone(&tab.tx_conn);
        let dirty = Arc::clone(&tab.dirty);
        // Flag nuovi a ogni esecuzione: un thread abbandonato non interferisce con la successiva.
        tab.cancel = Arc::default();
        tab.cancelled = Arc::default();
        let cancel = Arc::clone(&tab.cancel);
        let cancelled = Arc::clone(&tab.cancelled);

        std::thread::spawn(move || {
            let start = Instant::now();
            // Prima la versione con ROWID (risultato modificabile); se non
            // funziona (vista, query complessa) si ripiega sulla query originale.
            let sorted = |q: &str| match &order_by {
                Some(o) => format!("SELECT * FROM ({}){o}", q.trim().trim_end_matches(';').trim_end()),
                None => q.to_string(),
            };
            let exec = |conn: &mut dyn DbConnection| -> Result<QueryResult, DbError> {
                if cancelled.load(Ordering::Relaxed) {
                    return Err(DbError::Query("interrotta".into()));
                }
                *cancel.lock().unwrap() = conn.interrupter();
                for (i, stmt) in script.iter().enumerate() {
                    if cancelled.load(Ordering::Relaxed) {
                        return Err(DbError::Query("interrotta".into()));
                    }
                    let page = conn.execute_query(stmt, 0, PAGE_SIZE).map_err(|e| {
                        DbError::Query(t!("app.script_error", n = i + 1, total = script.len() + 1, e = e).to_string())
                    })?;
                    if manual && page.message.is_some() {
                        dirty.fetch_add(1, Ordering::Relaxed);
                    }
                }
                if want_edit && let Some((table, rewritten)) = edit::rewrite_for_edit(&sql) {
                    match conn.execute_query(&sorted(&rewritten), offset, PAGE_SIZE) {
                        Ok(mut page) => {
                            edit::extract_rowids(&mut page, table);
                            return Ok(page);
                        }
                        Err(e) if !is_run || cancelled.load(Ordering::Relaxed) => return Err(e),
                        Err(_) => {}
                    }
                }
                conn.execute_query(&sorted(&sql), offset, PAGE_SIZE)
            };
            let outcome = if manual {
                with_tx_conn(&slot, &pool, |conn| {
                    let page = exec(conn)?;
                    if page.message.is_some() {
                        dirty.fetch_add(1, Ordering::Relaxed);
                    }
                    Ok(page)
                })
            } else {
                pool.acquire(POOL_ACQUIRE_TIMEOUT)
                    .and_then(|mut conn| exec(&mut *conn))
            }
            .map(|page| (page, start.elapsed().as_millis()))
            .map_err(|e| e.to_string());
            *cancel.lock().unwrap() = None;
            let was_cancelled = cancelled.load(Ordering::Relaxed);
            // Connessione chiusa a forza: la transazione manuale è persa.
            let forced = was_cancelled
                && matches!(&outcome, Err(e) if !e.contains("ORA-01013") && !e.contains("interrotta"));
            if forced && manual {
                *slot.lock().unwrap() = None;
                dirty.store(0, Ordering::Relaxed);
            }
            let outcome = if was_cancelled && outcome.is_err() {
                Err(if forced && manual {
                    t!("app.interrupted_forced").to_string()
                } else {
                    t!("app.interrupted_no_commit").to_string()
                })
            } else {
                outcome
            };
            let _ = tx.send(outcome);
            ctx.request_repaint();
        });
    }

    /// Chiede il file di destinazione e avvia l'esportazione dell'intera query.
    fn start_export(&mut self, ctx: &egui::Context, tab_idx: usize, fmt: crate::export::ExportFormat) {
        let tab = &self.tabs[tab_idx];
        if tab.export.is_some() || tab.executed_sql.trim().is_empty() {
            return;
        }
        let sql = tab.executed_sql.trim().trim_end_matches(';').trim_end().to_string();
        let conn = tab.conn;
        let default_name = match &tab.kind {
            TabKind::Object(o) => o.name.clone(),
            TabKind::Query => "risultato".to_string(),
        };
        let Some(path) = rfd::FileDialog::new()
            .set_file_name(format!("{default_name}.{}", fmt.extension()))
            .add_filter(fmt.extension(), &[fmt.extension()])
            .save_file()
        else {
            return;
        };
        match self.pool_for(conn) {
            Ok(pool) => {
                let tab = &mut self.tabs[tab_idx];
                tab.export_msg = None;
                tab.export = Some(crate::export::start(pool, sql, fmt, path, ctx.clone()));
            }
            Err(e) => self.tabs[tab_idx].export_msg = Some(Err(e)),
        }
    }

    /// Chiede al database di annullare l'istruzione in corso (ORA-01013).
    fn cancel_query(&mut self, tab_idx: usize) {
        let tab = &mut self.tabs[tab_idx];
        let already = tab.cancelled.swap(true, Ordering::Relaxed);
        let interrupt = tab.cancel.lock().unwrap().clone();
        // Connessione/pool ancora in attesa, oppure secondo click dopo un'interruzione
        // senza risposta (rete lenta): si abbandona il thread e si libera la UI.
        let Some(interrupt) = interrupt.filter(|_| !already) else {
            tab.pending = None;
            tab.save_pending = None;
            tab.status = QueryStatus::Error(t!("app.interrupted_no_response").to_string());
            return;
        };
        interrupt(false);
        // Se il server non risponde all'interruzione (es. istruzione che non
        // legge il socket) dopo 1 secondo si chiude la connessione.
        let slot = Arc::clone(&tab.cancel);
        std::thread::spawn(move || {
            for _ in 0..10 {
                std::thread::sleep(std::time::Duration::from_millis(100));
                match slot.lock().unwrap().as_ref() {
                    Some(cur) if Arc::ptr_eq(cur, &interrupt) => {}
                    _ => return,
                }
            }
            interrupt(true);
        });
    }

    /// Applica le modifiche in sospeso al database. Tutto o niente: in
    /// transazione manuale si usa un savepoint, altrimenti una transazione
    /// dedicata confermata solo se ogni istruzione riesce.
    fn start_save(&mut self, ctx: &egui::Context, tab_idx: usize) {
        let tab = &self.tabs[tab_idx];
        if matches!(tab.status, QueryStatus::Running) || tab.save_pending.is_some() {
            return;
        }
        let Some(result) = &tab.result else { return };
        let Some(table) = result.source_table.clone() else {
            return;
        };
        let stmts = edit::build_statements(result, &table, &tab.edits);
        if stmts.is_empty() {
            return;
        }
        let conn = tab.conn;
        let pool = match self.pool_for(conn) {
            Ok(p) => p,
            Err(e) => {
                self.tabs[tab_idx].status = QueryStatus::Error(e);
                return;
            }
        };
        let tab = &mut self.tabs[tab_idx];
        let manual = tab.manual_tx;
        let slot = Arc::clone(&tab.tx_conn);
        let dirty = Arc::clone(&tab.dirty);
        // Flag nuovi a ogni esecuzione: un thread abbandonato non interferisce con la successiva.
        tab.cancel = Arc::default();
        tab.cancelled = Arc::default();
        let cancel = Arc::clone(&tab.cancel);
        let cancelled = Arc::clone(&tab.cancelled);
        let (tx, rx) = mpsc::channel();
        tab.save_pending = Some(rx);
        tab.status = QueryStatus::Running;
        let ctx = ctx.clone();

        std::thread::spawn(move || {
            let run_all = |conn: &mut dyn DbConnection| -> Result<(), DbError> {
                // Rende interrompibile anche il salvataggio (es. riga bloccata da un lock).
                *cancel.lock().unwrap() = conn.interrupter();
                for s in &stmts {
                    let r = conn.execute_query(s, 0, 1)?;
                    let affected = r
                        .message
                        .as_deref()
                        .and_then(|m| m.split_whitespace().next())
                        .and_then(|n| n.parse::<usize>().ok());
                    // UPDATE/DELETE devono toccare esattamente la riga: altrimenti
                    // è stata cambiata o cancellata da qualcun altro.
                    if !s.starts_with("INSERT") && affected != Some(1) {
                        return Err(DbError::Query(t!("app.row_changed", s = s).to_string()));
                    }
                }
                Ok(())
            };
            let res = if manual {
                with_tx_conn(&slot, &pool, |conn| {
                    conn.execute_query("SAVEPOINT edit_save", 0, 1)?;
                    match run_all(conn) {
                        Ok(()) => {
                            dirty.fetch_add(stmts.len(), Ordering::Relaxed);
                            Ok(())
                        }
                        Err(e) => {
                            let _ = conn.execute_query("ROLLBACK TO SAVEPOINT edit_save", 0, 1);
                            Err(e)
                        }
                    }
                })
            } else {
                pool.acquire(POOL_ACQUIRE_TIMEOUT).and_then(|mut conn| {
                    conn.set_autocommit(false);
                    let r = run_all(&mut *conn).and_then(|()| conn.commit());
                    if r.is_err() {
                        let _ = conn.rollback();
                    }
                    conn.set_autocommit(true);
                    // Dopo un'interruzione forzata la connessione è chiusa: la prova la fa scartare dal pool.
                    if cancelled.load(Ordering::Relaxed) {
                        let _ = conn.execute_query("SELECT 1 FROM DUAL", 0, 1);
                    }
                    r
                })
            };
            *cancel.lock().unwrap() = None;
            let forced = cancelled.load(Ordering::Relaxed)
                && matches!(&res, Err(e) if !e.to_string().contains("ORA-01013"));
            if forced && manual {
                *slot.lock().unwrap() = None;
                dirty.store(0, Ordering::Relaxed);
            }
            let _ = tx.send(res.map(|()| true).map_err(|e| e.to_string()));
            ctx.request_repaint();
        });
    }

    /// Esegue il DDL generato dalle modifiche a una sezione di struttura.
    /// Il DDL Oracle fa commit da solo: in caso di errore ci si ferma alla
    /// prima istruzione fallita.
    fn start_schema_save(&mut self, ctx: &egui::Context, tab_idx: usize, section: Section) {
        let tab = &self.tabs[tab_idx];
        let TabKind::Object(info) = &tab.kind else {
            return;
        };
        if tab.schema_pending.is_some() {
            return;
        }
        let (Some(Ok(result)), Some(state)) = (tab.aux.get(&section), tab.schema.get(&section))
        else {
            return;
        };
        let stmts = match schema_edit::build(section, &info.name, result, &state.edits) {
            Ok(s) if !s.is_empty() => s,
            Ok(_) => return,
            Err(e) => {
                self.tabs[tab_idx].schema_msg = Some(Err(e));
                return;
            }
        };
        let conn = tab.conn;
        let pool = match self.pool_for(conn) {
            Ok(p) => p,
            Err(e) => {
                self.tabs[tab_idx].schema_msg = Some(Err(e));
                return;
            }
        };
        let (tx, rx) = mpsc::channel();
        self.tabs[tab_idx].schema_pending = Some(rx);
        self.tabs[tab_idx].schema_msg = None;
        let ctx = ctx.clone();

        std::thread::spawn(move || {
            let res = pool
                .acquire(POOL_ACQUIRE_TIMEOUT)
                .map_err(|e| e.to_string())
                .and_then(|mut conn| {
                    for (i, s) in stmts.iter().enumerate() {
                        conn.execute_query(s, 0, 1).map_err(|e| {
                            format!("{e}\n➡ {s}\n{}", t!("app.stmts_done_of", i = i, total = stmts.len()))
                        })?;
                    }
                    Ok(stmts.len())
                });
            let _ = tx.send(res);
            ctx.request_repaint();
        });
    }

    /// Commit o rollback sulla connessione dedicata del tab.
    fn start_tx_end(&mut self, ctx: &egui::Context, tab_idx: usize, commit: bool) {
        let tab = &self.tabs[tab_idx];
        if matches!(tab.status, QueryStatus::Running) {
            return;
        }
        let conn = tab.conn;
        let Ok(pool) = self.pool_for(conn) else {
            return;
        };
        let tab = &mut self.tabs[tab_idx];
        let slot = Arc::clone(&tab.tx_conn);
        let dirty = Arc::clone(&tab.dirty);
        let (tx, rx) = mpsc::channel();
        // Come il salvataggio, ma senza rieseguire la query (potrebbe essere un DML).
        tab.save_pending = Some(rx);
        tab.status = QueryStatus::Running;
        let ctx = ctx.clone();

        std::thread::spawn(move || {
            let outcome = with_tx_conn(&slot, &pool, |conn| {
                if commit { conn.commit() } else { conn.rollback() }?;
                dirty.store(0, Ordering::Relaxed);
                Ok(false)
            })
            .map_err(|e| e.to_string());
            let _ = tx.send(outcome);
            ctx.request_repaint();
        });
    }

    /// Attiva/disattiva la transazione manuale. Disattivandola la connessione
    /// dedicata torna in auto-commit e va rilasciata al pool.
    fn set_manual_tx(&mut self, tab_idx: usize, on: bool) {
        let tab = &mut self.tabs[tab_idx];
        tab.manual_tx = on;
        if !on {
            release_tx_conn(&tab.tx_conn);
        }
    }

    /// Colonne o DDL di un oggetto, caricati alla prima apertura della sezione.
    fn start_aux(&mut self, ctx: &egui::Context, tab_idx: usize, section: Section) {
        let tab = &self.tabs[tab_idx];
        let TabKind::Object(info) = &tab.kind else {
            return;
        };
        let sql = match section {
            Section::Ddl => object_sql::ddl_sql(&info.object_type, &info.name),
            other => match object_sql::aux_sql(other, &info.name) {
                Some(sql) => sql,
                None => return,
            },
        };
        let conn = tab.conn;
        let full_ddl = (section == Section::Ddl && !object_sql::dependent_kinds(&info.object_type).is_empty())
            .then(|| (info.object_type.clone(), info.name.clone()));

        let pool = match self.pool_for(conn) {
            Ok(p) => p,
            Err(e) => {
                let tab = &mut self.tabs[tab_idx];
                match section {
                    Section::Ddl => tab.ddl = Some(Err(e)),
                    other => {
                        tab.aux.insert(other, Err(e));
                    }
                }
                return;
            }
        };

        let (tx, rx) = mpsc::channel();
        self.tabs[tab_idx].aux_pending = Some((section, rx));
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let res = pool
                .acquire(POOL_ACQUIRE_TIMEOUT)
                .map_err(|e| e.to_string())
                .and_then(|mut c| match &full_ddl {
                    Some((ty, name)) => full_ddl_result(&mut *c, &sql, ty, name),
                    None => c.execute_query(&sql, 0, AUX_MAX_ROWS).map_err(|e| e.to_string()),
                });
            let _ = tx.send(res);
            ctx.request_repaint();
        });
    }

    fn poll_pending(&mut self) {
        for tab in &mut self.tabs {
            if let Some((section, rx)) = &tab.aux_pending {
                let section = *section;
                let res = match rx.try_recv() {
                    Ok(r) => Some(r),
                    Err(mpsc::TryRecvError::Empty) => None,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        Some(Err(t!("app.thread_load").to_string()))
                    }
                };
                if let Some(res) = res {
                    tab.aux_pending = None;
                    match section {
                        Section::Ddl => tab.ddl = Some(res.map(|r| object_sql::ddl_text(&r))),
                        other => {
                            let mut res = res;
                            let is_table =
                                matches!(&tab.kind, TabKind::Object(i) if i.object_type == "TABLE");
                            if is_table
                                && schema_edit::is_editable(other)
                                && let Ok(r) = &mut res
                            {
                                schema_edit::mark_columns(other, r);
                            }
                            tab.aux.insert(other, res);
                        }
                    }
                }
            }

            if let Some(rx) = &tab.schema_pending {
                let res = match rx.try_recv() {
                    Ok(r) => Some(r),
                    Err(mpsc::TryRecvError::Empty) => None,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        Some(Err(t!("app.thread_edit").to_string()))
                    }
                };
                if let Some(res) = res {
                    tab.schema_pending = None;
                    // Anche in caso di errore parte delle istruzioni può essere
                    // già stata eseguita (il DDL non è annullabile): si ricarica.
                    tab.schema.clear();
                    tab.aux.clear();
                    tab.ddl = None;
                    tab.auto_run = true;
                    if let Some(schema) = tab.conn.and_then(|c| self.sessions.get(&c)) {
                        schema.clear();
                    }
                    tab.schema_msg = Some(res.map(|n| t!("app.stmts_done", n = n).to_string()));
                }
            }

            if let Some(job) = &tab.export {
                let done = match job.rx.try_recv() {
                    Ok(r) => Some(r),
                    Err(mpsc::TryRecvError::Empty) => None,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        Some(Err(t!("app.thread_export").to_string()))
                    }
                };
                if let Some(res) = done {
                    tab.export_msg = Some(res.map(|n| t!("app.exported", n = n, path = job.path.display().to_string()).to_string()));
                    tab.export = None;
                }
            }

            if let Some(rx) = &tab.save_pending {
                let res = match rx.try_recv() {
                    Ok(r) => Some(r),
                    Err(mpsc::TryRecvError::Empty) => None,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        Some(Err(t!("app.thread_save").to_string()))
                    }
                };
                if let Some(res) = res {
                    tab.save_pending = None;
                    match res {
                        Ok(rerun) => {
                            tab.status = QueryStatus::Idle;
                            tab.rerun = rerun;
                        }
                        Err(e) => tab.status = QueryStatus::Error(e),
                    }
                }
            }

            let Some(rx) = &tab.pending else {
                continue;
            };
            let msg = match rx.try_recv() {
                Ok(m) => m,
                Err(mpsc::TryRecvError::Empty) => continue,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Err(t!("app.thread_run").to_string())
                }
            };
            tab.pending = None;

            match msg {
                Ok((page, elapsed_ms)) => {
                    tab.status = QueryStatus::Success { elapsed_ms };
                    let ddl = ["CREATE", "DROP", "ALTER", "RENAME"];
                    if page.message.is_some()
                        && ddl.contains(&sql_split::first_word(&tab.executed_sql).as_str())
                        && let Some(schema) = tab.conn.and_then(|c| self.sessions.get(&c))
                    {
                        schema.clear();
                    }
                    let prev = tab.prev.take();
                    tab.dml_msg = None;
                    match (&mut tab.result, prev) {
                        // DML: la griglia precedente resta, col suo messaggio nello stato.
                        (None, Some((result, sql))) if page.message.is_some() => {
                            tab.result = Some(result);
                            tab.executed_sql = sql;
                            tab.dml_msg = page.message;
                        }
                        // "Carica altre": accoda alle righe già mostrate.
                        (Some(existing), _) => {
                            existing.rows.extend(page.rows);
                            existing.has_more = page.has_more;
                        }
                        (None, _) => tab.result = Some(page),
                    }
                }
                Err(e) => tab.status = QueryStatus::Error(e),
            }
        }
    }

    fn apply_nav_actions(&mut self, ctx: &egui::Context, actions: Vec<NavAction>) {
        for a in actions {
            let a = match a {
                NavAction::Confirmed(inner) => *inner,
                NavAction::ConnFolderDelete(ref path) if self.store.root.at(path).is_some_and(|f| f.count() > 0) => {
                    let f = self.store.root.at(path).unwrap();
                    let msg = t!("app.confirm_delete_conn_folder", name = f.name.as_str(), n = f.count());
                    self.nav.confirm = Some((a, msg.to_string()));
                    continue;
                }
                NavAction::SnippetDelete(ref path, None) if self.snippets.root.at(path).is_some_and(|f| f.count() > 0) => {
                    let f = self.snippets.root.at(path).unwrap();
                    let msg = t!("app.confirm_delete_query_folder", name = f.name.as_str(), n = f.count());
                    self.nav.confirm = Some((a, msg.to_string()));
                    continue;
                }
                a => a,
            };
            // Le modifiche agli alberi cambiano gli indici: la selezione non vale più.
            if matches!(
                a,
                NavAction::Move(..)
                    | NavAction::Undo(_)
                    | NavAction::SnippetDelete(..)
                    | NavAction::ConnFolderNew(..)
                    | NavAction::ConnFolderRename(..)
                    | NavAction::ConnFolderDelete(_)
            ) {
                self.nav.sel_query.clear();
                self.nav.sel_conn.clear();
            }
            match a {
                NavAction::Select(id) => self.nav.selected_conn = Some(id),
                NavAction::Connect(id) => {
                    if !self.sessions.contains_key(&id) && !self.session_errors.contains_key(&id) {
                        self.connect(id);
                    } else if self.session_errors.contains_key(&id) {
                        self.session_errors.remove(&id);
                        self.connect(id);
                    }
                    ctx.request_repaint();
                }
                NavAction::Refresh(id) => {
                    self.session_errors.remove(&id);
                    if let Some(s) = self.sessions.get(&id) {
                        s.clear();
                    }
                }
                NavAction::NewConnection(folder) => self.dialog.open_new(folder),
                NavAction::EditConnection(id) => {
                    if let Some(c) = self.store.get(id) {
                        self.dialog.open_edit(c);
                    }
                }
                NavAction::NewEditor(id, sql) => self.new_tab(Some(id), sql),
                NavAction::InsertSql(sql) => match self.tabs.get_mut(self.active_tab) {
                    Some(tab) if matches!(tab.kind, TabKind::Query) => {
                        let at = byte_of(&tab.sql, tab.cursor);
                        tab.sql.insert_str(at, &sql);
                        tab.cursor += sql.chars().count();
                    }
                    _ => self.new_tab(None, Some(sql)),
                },
                NavAction::SnippetDialog(target) => {
                    self.snippet_dialog = Some(snippets::Dialog::open(&self.snippets, target));
                }
                NavAction::SnippetDelete(path, query) => self.snippets.delete(&path, query),
                NavAction::Move(Kind::Query, what, to) => self.snippets.move_to(&what, &to),
                NavAction::Move(Kind::Conn, what, to) => self.store.move_to(&what, &to),
                NavAction::Undo(Kind::Query) => self.snippets.undo(),
                NavAction::Undo(Kind::Conn) => self.store.undo(),
                NavAction::ConnFolderDialog(d) => {
                    let name = match &d {
                        FolderDlg::Rename(p) => self.store.root.at(p).map(|f| f.name.clone()).unwrap_or_default(),
                        FolderDlg::New(_) => String::new(),
                    };
                    self.nav.folder_dialog = Some((d, name));
                }
                NavAction::ConnFolderNew(path, name) => self.store.edit_folders(|r| {
                    if let Some(f) = r.at_mut(&path) {
                        f.folders.push(Folder { name, ..Default::default() });
                    }
                }),
                NavAction::ConnFolderRename(path, name) => self.store.edit_folders(|r| {
                    if let Some(f) = r.at_mut(&path) {
                        f.name = name;
                    }
                }),
                NavAction::ConnFolderDelete(path) => self.store.edit_folders(|r| r.remove_folder(&path)),
                NavAction::Confirmed(_) => {} // già spacchettata sopra
                NavAction::OpenObject {
                    conn,
                    object_type,
                    name,
                } => self.open_object(conn, object_type, &name),
            }
        }
    }

    fn apply_dialog_events(&mut self, events: Vec<DialogEvent>) {
        for e in events {
            match e {
                DialogEvent::Saved(id) => {
                    self.nav.sel_conn.clear();
                    // Parametri cambiati: la vecchia sessione non vale più.
                    self.drop_session(id);
                    self.nav.selected_conn.get_or_insert(id);
                    for t in self.tabs.iter_mut().filter(|t| t.conn.is_none()) {
                        t.conn = Some(id);
                    }
                }
                DialogEvent::Deleted(id) => {
                    self.nav.sel_conn.clear();
                    self.drop_session(id);
                    if self.nav.selected_conn == Some(id) {
                        self.nav.selected_conn = None;
                    }
                    for t in self.tabs.iter_mut().filter(|t| t.conn == Some(id)) {
                        t.conn = None;
                    }
                }
            }
        }
    }
}

/// Registra la famiglia "table" usata dalle celle; se il font di sistema
/// manca ripiega sulla font proporzionale di default.
fn install_table_font(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let mut chain = fonts.families[&egui::FontFamily::Proportional].clone();
    let paths = [
        "/System/Library/Fonts/Supplemental/Arial.ttf",
        "C:\\Windows\\Fonts\\arial.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    ];
    if let Some(bytes) = paths.iter().find_map(|p| std::fs::read(p).ok()) {
        fonts.font_data.insert("table".into(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
        chain.insert(0, "table".into());
    }
    fonts.families.insert(egui::FontFamily::Name("table".into()), chain);
    ctx.set_fonts(fonts);
}

/// Fissa il tema scelto, ignorando quello del sistema: con `set_visuals`
/// da solo vale per il tema attivo, che all'avvio può essere diverso.
/// Lingue dell'interfaccia: codice (file in `locales/`) e nome nella lingua stessa.
const LANGUAGES: [(&str, &str); 5] = [("it", "Italiano"), ("en", "English"), ("fr", "Français"), ("fur", "Furlan"), ("vec", "Vèneto")];

fn apply_theme(ctx: &egui::Context, dark: bool) {
    ctx.set_theme(if dark {
        egui::ThemePreference::Dark
    } else {
        egui::ThemePreference::Light
    });
    ctx.set_visuals_of(egui::Theme::Light, dbeaver_visuals(dark));
    ctx.set_visuals_of(egui::Theme::Dark, dbeaver_visuals(dark));
    ctx.all_styles_mut(|s| s.interaction.tooltip_delay = 0.1);
}

/// I tab di query si chiamano come la loro connessione; con più tab sulla
/// stessa connessione si aggiunge un numero progressivo.
fn query_tab_labels(tabs: &[QueryTab], store: &Store) -> Vec<String> {
    let mut seen: HashMap<Option<u64>, usize> = HashMap::new();
    let total: HashMap<Option<u64>, usize> = tabs
        .iter()
        .filter(|t| matches!(t.kind, TabKind::Query))
        .fold(HashMap::new(), |mut m, t| {
            *m.entry(t.conn).or_default() += 1;
            m
        });
    tabs.iter()
        .map(|t| {
            if !matches!(t.kind, TabKind::Query) {
                return tab_label(t);
            }
            let name = t
                .conn
                .and_then(|c| store.get(c))
                .map_or_else(|| t!("app.no_connection").to_string(), |c| c.name.clone());
            let n = seen.entry(t.conn).or_default();
            *n += 1;
            if total[&t.conn] > 1 {
                format!("{name} ({n})")
            } else {
                name
            }
        })
        .collect()
}

fn tab_label(tab: &QueryTab) -> String {
    match &tab.kind {
        TabKind::Query => tab.title.clone(),
        TabKind::Object(o) => {
            let icon = crate::navigator::CATEGORIES
                .iter()
                .find(|(t, _, _)| *t == o.object_type)
                .map_or("", |(_, _, i)| *i);
            format!("{icon} {}", o.name)
        }
    }
}

fn status_label(ui: &mut egui::Ui, tab: &QueryTab, has_more: bool) {
    match &tab.status {
        QueryStatus::Idle => {
            ui.label("");
        }
        QueryStatus::Running => {
            ui.spinner();
            ui.label(t!("app.running"));
        }
        QueryStatus::Success { elapsed_ms } => {
            let shown = tab.result.as_ref().map_or(0, |r| r.rows.len());
            let plus = if has_more { "+" } else { "" };
            let detail = match tab.dml_msg.as_ref().or(tab.result.as_ref().and_then(|r| r.message.as_ref())) {
                Some(m) => m.clone(),
                None => t!("app.n_rows", n = format!("{shown}{plus}")).to_string(),
            };
            ui.colored_label(palette(ui).ok, format!("OK · {elapsed_ms} ms · {detail}"));
        }
        QueryStatus::Error(e) => {
            ui.colored_label(palette(ui).error, e.as_str());
        }
    }
}

/// Parti del testo da sottolineare in base all'errore dell'ultima esecuzione:
/// ORA-00904 nomina l'identificatore; ORA-00942 no, quindi si prendono le
/// tabelle non qualificate dello script che non risultano nello schema.
fn error_spans(ctx: &egui::Context, tab: &QueryTab, schema: Option<&Schema>) -> Vec<(usize, usize)> {
    let QueryStatus::Error(e) = &tab.status else {
        return Vec::new();
    };
    if e.contains("ORA-00904")
        && let Some(name) = e.split('"').nth(1)
    {
        return completion::word_spans(&tab.sql, name);
    }
    if e.contains("ORA-00942")
        && let Some(known) = schema.and_then(|s| s.tables(ctx))
    {
        return completion::table_refs(&tab.sql)
            .into_iter()
            .filter(|r| r.schema.is_none() && !known.iter().any(|n| n.eq_ignore_ascii_case(&r.name)))
            .map(|r| r.span)
            .collect();
    }
    Vec::new()
}

fn underline_spans(ui: &egui::Ui, output: &egui::text_edit::TextEditOutput, spans: &[(usize, usize)]) {
    let painter = ui.painter().with_clip_rect(output.response.rect.intersect(ui.max_rect()).intersect(ui.clip_rect()));
    let stroke = egui::Stroke::new(1.5, palette(ui).error);
    for &(from, to) in spans {
        let a = output.galley.pos_from_cursor(egui::text::CCursor::new(from));
        let b = output.galley.pos_from_cursor(egui::text::CCursor::new(to));
        if (a.bottom() - b.bottom()).abs() > 1.0 {
            continue;
        }
        let y = output.galley_pos.y + a.bottom();
        let (x0, x1) = (output.galley_pos.x + a.left(), output.galley_pos.x + b.left());
        painter.line_segment([egui::pos2(x0, y), egui::pos2(x1, y)], stroke);
    }
}

/// Griglia/record con i bottoni di vista. Imposta `action` per caricare altre righe.
fn show_results(ui: &mut egui::Ui, tab: &mut QueryTab, action: &mut Option<Action>) {
    let has_more = tab.result.as_ref().is_some_and(|r| r.has_more);
    let Some(result) = tab.result.as_ref().filter(|r| r.message.is_none()) else {
        return;
    };
    let loaded_ok = matches!(tab.status, QueryStatus::Success { .. });
    let total = result.rows.len();
    let mut want_more = false;
    let mut open_cell: Option<(usize, usize)> = None;

    ui.horizontal(|ui| {
        ui.selectable_value(&mut tab.view, ResultView::Grid, crate::view::icon_text(ui, "■", "Grid"));
        ui.selectable_value(&mut tab.view, ResultView::Record, "☰ Record");
        ui.separator();
        if let Some(job) = &tab.export {
            ui.spinner();
            ui.label(t!("app.exporting", n = job.progress.load(Ordering::Relaxed)));
            if ui.button(format!("✖ {}", t!("app.cancel"))).clicked() {
                *action = Some(Action::CancelExport);
            }
            ui.ctx().request_repaint_after(Duration::from_millis(200));
        } else {
            ui.menu_button(format!("⬇ {}", t!("app.export")), |ui| {
                if ui.button("CSV…").on_hover_text(t!("app.export_all_tip")).clicked() {
                    *action = Some(Action::Export(crate::export::ExportFormat::Csv));
                    ui.close();
                }
                if ui.button("Excel (xlsx)…").on_hover_text(t!("app.export_xlsx_tip")).clicked() {
                    *action = Some(Action::Export(crate::export::ExportFormat::Xlsx));
                    ui.close();
                }
            });
            match &tab.export_msg {
                Some(Ok(m)) => {
                    ui.colored_label(palette(ui).ok, m.as_str());
                }
                Some(Err(e)) => {
                    ui.colored_label(palette(ui).error, e.as_str());
                }
                None => {}
            }
        }
        if tab.view == ResultView::Record && total > 0 {
            ui.separator();
            let cur = tab.selected_row.unwrap_or(0).min(total - 1);
            let mut next = cur;
            if ui.add_enabled(cur > 0, egui::Button::new("◀")).clicked() {
                next = cur - 1;
            }
            let can_next = cur + 1 < total || (has_more && loaded_ok);
            if ui.add_enabled(can_next, egui::Button::new("▶")).clicked() {
                if cur + 1 < total {
                    next = cur + 1;
                } else {
                    want_more = true;
                }
            }
            let plus = if has_more { "+" } else { "" };
            ui.label(t!("app.row_of", cur = cur + 1, total = format!("{total}{plus}")));
            tab.selected_row = Some(next);
        }
    });

    let editable = result.source_table.is_some();
    if editable {
        ui.horizontal(|ui| {
            let busy = matches!(tab.status, QueryStatus::Running);
            let n_rows = result.rows.len();
            if ui
                .add_enabled(!busy, egui::Button::new(t!("app.new_row")))
                .on_hover_text(t!("app.new_row_tip"))
                .clicked()
            {
                tab.edits.inserted.push(vec![String::new(); result.columns.len()]);
                tab.selected_row = Some(n_rows + tab.edits.inserted.len() - 1);
                tab.view = ResultView::Grid;
            }
            let can_delete = !busy && tab.selected_row.is_some();
            if ui
                .add_enabled(can_delete, egui::Button::new(format!("🗑 {}", t!("app.delete_row"))))
                .on_hover_text(t!("app.delete_row_tip_undo"))
                .clicked()
                && let Some(sel) = tab.selected_row
            {
                if sel < n_rows {
                    if !tab.edits.deleted.remove(&sel) {
                        tab.edits.deleted.insert(sel);
                    }
                } else if sel - n_rows < tab.edits.inserted.len() {
                    tab.edits.inserted.remove(sel - n_rows);
                    tab.selected_row = None;
                }
            }
            let n = tab.edits.count();
            if !busy && n > 0 && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::S)) {
                *action = Some(Action::SaveEdits);
            }
            if ui
                .add_enabled(!busy && n > 0, egui::Button::new(format!("💾 {} ({n})", t!("app.save"))))
                .clicked()
            {
                *action = Some(Action::SaveEdits);
            }
            if ui
                .add_enabled(n > 0, egui::Button::new(format!("✖ {}", t!("app.cancel_edits"))))
                .clicked()
            {
                tab.edits = Edits::default();
                tab.editing = None;
            }
            ui.weak("(?)").on_hover_text(t!("app.keys_hint_save"));
        });
    }

    match tab.view {
        ResultView::Grid => {
            let sort_before = tab.sort;
            let (near_end, clicked, dbl) =
                render_results_table(
                ui,
                result,
                tab.selected_row,
                &mut open_cell,
                editable.then_some(crate::edit::GridEdit {
                    edits: &mut tab.edits,
                    editing: &mut tab.editing,
                    sel: &mut tab.sel_cell,
                }),
                Some(&mut tab.sort),
            );
            if tab.sort != sort_before {
                *action = Some(Action::Resort);
            }
            if clicked.is_some() {
                tab.selected_row = clicked;
            }
            if dbl {
                tab.view = ResultView::Record;
            }
            // Scroll arrivato in fondo: carica la pagina successiva.
            want_more |= near_end;
        }
        ResultView::Record if total > 0 => {
            let cur = tab.selected_row.unwrap_or(0).min(total - 1);
            render_record(ui, result, cur, &mut open_cell);
        }
        ResultView::Record => {}
    }
    // Solo dopo un successo, per non ritentare in loop su errore.
    if want_more && has_more && loaded_ok {
        *action = Some(Action::LoadMore);
    }

    if let Some((r, c)) = open_cell {
        tab.viewer = make_viewer(
            result,
            editable.then_some(&tab.edits),
            None,
            format!("{} · {}", result.columns[c], t!("app.row_n", n = r + 1)),
            r,
            c,
        );
    }
}

impl eframe::App for SqlClientApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.poll_pending();
        let ctx = ui.ctx().clone();

        // Il tab attivo ha bisogno della sua sessione (completamento, metadati).
        if let Some(c) = self.tabs[self.active_tab].conn
            && !self.sessions.contains_key(&c)
            && !self.session_errors.contains_key(&c)
        {
            self.connect(c);
        }

        // Le azioni si raccolgono nei closure e si applicano dopo: dentro i
        // closure `self.tabs` è già preso in prestito dalla UI.
        let mut select: Option<usize> = None;
        let mut close: Option<usize> = None;
        let mut moved: Option<(usize, usize)> = None;
        let mut toggle_theme = false;
        let mut nav_actions: Vec<NavAction> = Vec::new();

        let labels = query_tab_labels(&self.tabs, &self.store);
        let tab_colors: Vec<Option<egui::Color32>> = self
            .tabs
            .iter()
            .map(|t| t.conn.and_then(|c| self.store.get(c)).and_then(|c| c.egui_color()))
            .collect();
        egui::Panel::top("tabs").show(ui, |ui| {
            ui.horizontal(|ui| {
                let active = self.active_tab;
                let last_id = egui::Id::new("last_active_tab");
                let focus_id = egui::Id::new("focus_tab");
                let focus_tab = ui.data_mut(|d| d.remove_temp::<usize>(focus_id));
                let changed = ui.data(|d| d.get_temp::<usize>(last_id)) != Some(active);
                ui.data_mut(|d| d.insert_temp(last_id, active));
                // Prima i controlli a destra, poi i tab nello spazio rimasto
                // (con scroll orizzontale) così non finiscono sotto i bottoni.
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    // Bottoni impostazioni ravvicinati: si leggono come un gruppo
                    let spacing = std::mem::replace(&mut ui.spacing_mut().item_spacing.x, 1.0);
                    let (icon, hint) = if self.dark {
                        ("☀", t!("theme_light"))
                    } else {
                        ("🌙", t!("theme_dark"))
                    };
                    if ui.button(icon).on_hover_text(hint).clicked() {
                        toggle_theme = true;
                    }

                    ui.menu_button(format!("🌐 {}", rust_i18n::locale().to_uppercase()), |ui| {
                        for (code, name) in LANGUAGES {
                            if ui.selectable_label(*rust_i18n::locale() == *code, name).clicked() {
                                rust_i18n::set_locale(code);
                                ui.close();
                            }
                        }
                    })
                    .response
                    .on_hover_text(t!("language"));
                    if ui.button("ℹ").on_hover_text(t!("about.title")).clicked() {
                        self.about.open();
                    }
                    ui.spacing_mut().item_spacing.x = spacing;
                    ui.menu_button("⏷", |ui| {
                        for (i, label) in labels.iter().enumerate() {
                            if ui.selectable_label(i == active, label).clicked() {
                                select = Some(i);
                                ui.close();
                            }
                        }
                    })
                    .response
                    .on_hover_text(t!("tab_list"));
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        egui::ScrollArea::horizontal()
                            .id_salt("tab_strip")
                            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    let mut rects = Vec::new();
                                    let mut dropped = None;
                                    let mut dragging = None;
                                    for (i, label) in labels.iter().enumerate() {
                                      // tab e × formano un'unica coppia, senza spazio in mezzo
                                      ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 0.0;
                                        // Tab e × sono un unico widget: un solo riquadro, un solo evidenziato
                                        let pad = ui.spacing().button_padding;
                                        let galley = ui.painter().layout_no_wrap(
                                            label.clone(),
                                            egui::TextStyle::Button.resolve(ui.style()),
                                            ui.visuals().text_color(),
                                        );
                                        let x_w = 16.0;
                                        let size = egui::vec2(
                                            pad.x + galley.size().x + 6.0 + x_w + pad.x * 0.5,
                                            (galley.size().y + 2.0 * pad.y).max(ui.spacing().interact_size.y),
                                        );
                                        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                                        let tab_id = ui.id().with(("tab", i));
                                        let r = ui.interact(rect, tab_id, egui::Sense::click_and_drag());
                                        let x_rect = egui::Rect::from_min_size(
                                            egui::pos2(rect.right() - x_w - pad.x * 0.5, rect.top()),
                                            egui::vec2(x_w, rect.height()),
                                        );
                                        let x_resp = ui.interact(x_rect, tab_id.with("close"), egui::Sense::click());
                                        let vis = ui.style().interact_selectable(&r, i == active);
                                        let fill = match tab_colors[i] {
                                            Some(c) if i == active => c,
                                            Some(c) => c.gamma_multiply(0.5),
                                            None if i == active => ui.visuals().selection.bg_fill,
                                            None if r.hovered() || x_resp.hovered() => ui.visuals().widgets.hovered.weak_bg_fill,
                                            None => egui::Color32::TRANSPARENT,
                                        };
                                        let painter = ui.painter();
                                        painter.rect_filled(rect, vis.corner_radius, fill);
                                        if r.has_focus() {
                                            painter.rect_stroke(
                                                rect,
                                                vis.corner_radius,
                                                ui.visuals().widgets.active.bg_stroke,
                                                egui::StrokeKind::Inside,
                                            );
                                        }
                                        let text_color = vis.text_color();
                                        painter.galley(
                                            egui::pos2(rect.left() + pad.x, rect.center().y - galley.size().y / 2.0),
                                            galley,
                                            text_color,
                                        );
                                        if x_resp.hovered() {
                                            painter.rect_filled(
                                                x_rect.shrink2(egui::vec2(1.0, 4.0)),
                                                vis.corner_radius,
                                                ui.visuals().widgets.hovered.bg_fill,
                                            );
                                        }
                                        painter.text(
                                            x_rect.center(),
                                            egui::Align2::CENTER_CENTER,
                                            "×",
                                            egui::TextStyle::Button.resolve(ui.style()),
                                            text_color,
                                        );
                                        rects.push(r.rect);
                                        if r.drag_stopped() {
                                            dropped = Some(i);
                                        }
                                        if r.dragged() {
                                            dragging = Some(i);
                                        }
                                        if r.clicked() && !x_resp.hovered() {
                                            select = Some(i);
                                            r.request_focus();
                                        }
                                        if focus_tab == Some(i) {
                                            r.request_focus();
                                        }
                                        if r.has_focus() {
                                            // Con il focus sul tab le frecce cambiano tab
                                            let (prev, next) = ui.input_mut(|inp| {
                                                let prev = inp.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft);
                                                let next = inp.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight);
                                                (prev, next)
                                            });
                                            let target = if prev && i > 0 {
                                                Some(i - 1)
                                            } else if next && i + 1 < labels.len() {
                                                Some(i + 1)
                                            } else {
                                                None
                                            };
                                            if let Some(t) = target {
                                                select = Some(t);
                                                ui.data_mut(|d| d.insert_temp(focus_id, t));
                                                ui.ctx().request_repaint();
                                            }
                                        }
                                        if i == active && changed {
                                            r.scroll_to_me(None);
                                        }
                                        if x_resp.clicked() {
                                            close = Some(i);
                                        }
                                        if i + 1 < labels.len() {
                                            // Separatore verticale a metà dello spazio tra due tab
                                            let x = rect.right() + 4.0;
                                            ui.painter().vline(
                                                x,
                                                rect.y_range(),
                                                ui.visuals().widgets.noninteractive.bg_stroke,
                                            );
                                        }
                                      });
                                    }
                                    // Trascinando un tab sopra un altro lo si sposta in quella posizione.
                                    let pointer = ui.input(|i| i.pointer.interact_pos());
                                    if let (Some(from), Some(p)) = (dragging.or(dropped), pointer) {
                                        let to = rects.iter().position(|r| p.x < r.right()).unwrap_or(rects.len() - 1);
                                        if dropped.is_some() {
                                            if to != from {
                                                moved = Some((from, to));
                                            }
                                        } else {
                                            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                                            if to != from {
                                                // Barra di inserimento nel punto in cui finirà il tab.
                                                let x = if to > from { rects[to].right() } else { rects[to].left() };
                                                ui.painter().vline(
                                                    x,
                                                    rects[to].y_range(),
                                                    egui::Stroke::new(3.0, ui.visuals().hyperlink_color),
                                                );
                                            }
                                            let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("tab_ghost"));
                                            ui.ctx().layer_painter(layer).text(
                                                p + egui::vec2(12.0, 14.0),
                                                egui::Align2::LEFT_TOP,
                                                labels[from].clone(),
                                                egui::FontId::proportional(13.0),
                                                ui.visuals().strong_text_color(),
                                            );
                                        }
                                    }
                                });
                            });
                    });
                });
            });
        });

        egui::Panel::left("navigator")
            .resizable(true)
            .default_size(320.0)
            .min_size(160.0)
            .show(ui, |ui| {
                navigator::show(
                    ui,
                    &self.store,
                    &self.snippets,
                    &self.sessions,
                    &self.session_errors,
                    &mut self.nav,
                    &mut nav_actions,
                );
            });

        self.about.show(&ctx);
        if toggle_theme {
            self.dark = !self.dark;
            apply_theme(&ctx, self.dark);
        }
        if let Some((from, to)) = moved {
            let tab = self.tabs.remove(from);
            self.tabs.insert(to, tab);
            let a = self.active_tab;
            self.active_tab = if a == from {
                to
            } else if from < a && a <= to {
                a - 1
            } else if to <= a && a < from {
                a + 1
            } else {
                a
            };
        } else if let Some(i) = select {
            self.active_tab = i;
        }
        if let Some(i) = close {
            self.close_tab(i);
        }

        let tab_idx = self.active_tab.min(self.tabs.len() - 1);
        let mut action: Option<Action> = None;
        let mut want_aux: Option<Section> = None;

        egui::CentralPanel::default().show(ui, |ui| {
            let tab = &mut self.tabs[tab_idx];
            let running = matches!(tab.status, QueryStatus::Running);
            // Inizio dell'esecuzione in corso, per il cronometro del bottone Interrompi.
            let start_id = egui::Id::new(("run_start", tab.id));
            let started = if running {
                ui.data_mut(|d| d.get_temp_mut_or_insert_with(start_id, || Some(Instant::now())).unwrap_or_else(Instant::now))
            } else {
                ui.data_mut(|d| d.remove_temp::<Option<Instant>>(start_id));
                Instant::now()
            };
            let has_more = tab.result.as_ref().is_some_and(|r| r.has_more);

            match tab.kind {
                TabKind::Query => {
                    // Cmd/Ctrl+Invio esegue lo statement sotto il cursore (o la
                    // selezione). Va consumato PRIMA dell'editor, altrimenti
                    // inserisce un a-capo.
                    let shortcut = ui
                        .input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter));
                    let mut run = shortcut && !running;
                    let mut explain = false;
                    let mut script = ui.input_mut(|i| i.consume_key(egui::Modifiers::ALT, egui::Key::X)) && !running;
                    let fmt_key = ui.input_mut(|i| {
                        i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::F)
                    });
                    // Con la finestra del valore aperta le scorciatoie sono sue.
                    let (open_find, do_find) = if tab.viewer.is_some() {
                        (false, None)
                    } else {
                        find_bar::keys(ui)
                    };
                    let mut do_format = fmt_key;
                    if open_find {
                        tab.find.open(&tab.sql, tab.selection);
                    }

                    ui.horizontal_wrapped(|ui| {
                        if running {
                            if stop_button(ui, started)
                                .on_hover_text(t!("app.cancel_tip"))
                                .clicked()
                            {
                                action = Some(Action::Cancel);
                            }
                        } else if ui
                            .button(format!("▶ {}", t!("app.run")))
                            .on_hover_text(t!("app.run_tip"))
                            .clicked()
                        {
                            run = true;
                        }
                        if ui
                            .add_enabled(!running, egui::Button::new(format!("▶▶ {}", t!("app.script"))))
                            .on_hover_text(t!("app.script_tip"))
                            .clicked()
                        {
                            script = true;
                        }
                        if ui
                            .add_enabled(!running, egui::Button::new(t!("app.plan")))
                            .on_hover_text(t!("app.plan_tip"))
                            .clicked()
                        {
                            explain = true;
                        }
                        ui.separator();
                        if ui
                            .button(t!("app.format"))
                            .on_hover_text(t!("app.format_tip"))
                            .clicked()
                        {
                            do_format = true;
                        }
                        if ui.button(t!("app.find")).on_hover_text(t!("app.find_tip")).clicked() {
                            tab.find.open(&tab.sql, tab.selection);
                        }
                        ui.separator();
                        let ops = tab.dirty.load(Ordering::Relaxed);
                        let dirty = ops > 0;
                        let mut manual = tab.manual_tx;
                        if ui
                            .add_enabled(
                                !running && !dirty,
                                egui::Checkbox::new(&mut manual, t!("app.manual_tx")),
                            )
                            .on_hover_text(t!("app.manual_tx_tip"))
                            .changed()
                        {
                            action = Some(Action::SetManualTx(manual));
                        }
                        if tab.manual_tx {
                            let commit_btn = if dirty {
                                egui::Button::new(
                                    egui::RichText::new(format!("✔ {ops} Commit")).color(egui::Color32::BLACK).strong(),
                                )
                                .fill(egui::Color32::from_rgb(235, 170, 60))
                            } else {
                                egui::Button::new("✔ Commit")
                            };
                            if ui
                                .add_enabled(!running && dirty, commit_btn)
                                .clicked()
                            {
                                action = Some(Action::Commit);
                            }
                            if ui
                                .add_enabled(!running && dirty, egui::Button::new("↩ Rollback"))
                                .on_hover_text(t!("app.rollback_tip"))
                                .clicked()
                            {
                                action = Some(Action::Rollback);
                            }
                        }
                        status_label(ui, tab, has_more);
                    });

                    ui.separator();

                    let mut caret = Caret { cursor: tab.cursor, selection: tab.selection };
                    let mut matches = tab.find.bar(ui, &tab.sql, &caret, do_find, true);
                    if do_format || tab.find.replace_pending() {
                        // Salva il testo attuale come punto di undo, altrimenti
                        // la modifica dell'intero testo non è annullabile.
                        let id = egui::Id::new(format!("editor_{}", tab.id));
                        if let Some(mut st) = egui::text_edit::TextEditState::load(ui.ctx(), id) {
                            let mut undoer = st.undoer();
                            let cursor = egui::text_selection::CCursorRange::one(egui::text::CCursor::new(tab.cursor));
                            undoer.add_undo(&(cursor, tab.sql.clone()));
                            st.set_undoer(undoer);
                            st.store(ui.ctx(), id);
                        }
                    }
                    if do_format {
                        let (a, b) = tab.selection.unwrap_or((0, tab.sql.chars().count()));
                        let (b0, b1) = (byte_of(&tab.sql, a), byte_of(&tab.sql, b));
                        let formatted = editor_tools::format_sql(&tab.sql[b0..b1]);
                        tab.sql.replace_range(b0..b1, formatted.trim());
                    }
                    if tab.find.apply_replace(&mut tab.sql, &mut caret) {
                        matches = editor_tools::find_all(&tab.sql, &tab.find.text, tab.find.match_case);
                    }

                    let has_output =
                        tab.result.is_some() || !matches!(tab.status, QueryStatus::Idle);
                    let panel_id = egui::Id::new(("editor_panel", tab.id));
                    let frac = tab.editor_frac;
                    let conn_color = tab.conn.and_then(|c| self.store.get(c)).and_then(|c| c.egui_color());
                    let editor_ui = |ui: &mut egui::Ui| {
                            let row_h = ui
                            .fonts_mut(|f| f.row_height(&egui::FontId::monospace(FONT_SIZE)));
                        let popup_open =
                            self.completion.as_ref().is_some_and(|p| p.tab_id == tab.id);
                        let keys = completion_ui::read_keys(ui, popup_open);
                        let stroke = match conn_color {
                            Some(c) => egui::Stroke::new(4.0, c),
                            None => egui::Stroke::NONE,
                        };
                        tab.find.reveal(ui);
                        let (output, _) = egui::Frame::new()
                            .stroke(stroke)
                            .inner_margin(0.0)
                            .show(ui, |ui| {
                                let rows = ((ui.available_height() / row_h).floor() as usize).max(2);
                                CodeEditor::default()
                                    .id_source(format!("editor_{}", tab.id))
                                    .with_rows(rows)
                                    .with_fontsize(FONT_SIZE)
                                    .with_theme(if self.dark { DBEAVER_DARK } else { DBEAVER_THEME })
                                    .with_numlines(true)
                                    .vscroll(true)
                                    .show(ui, &mut tab.sql, &self.syntax)
                            })
                            .inner;
                        let schema = tab.conn.and_then(|c| self.sessions.get(&c));
                        underline_spans(ui, &output, &error_spans(ui.ctx(), tab, schema));
                        tab.find.after(ui, &output, &matches, &mut caret);
                        tab.cursor = caret.cursor;
                        tab.selection = caret.selection;
                        if let Some(schema) = tab.conn.and_then(|c| self.sessions.get(&c)) {
                            completion_ui::update(
                                ui,
                                &mut self.completion,
                                keys,
                                tab,
                                &output,
                                schema,
                                &self.syntax.keywords,
                            );
                        }
                    };
                    // Editor e risultati si dividono lo spazio in proporzione
                    // (default 2/3 - 1/3), così restano flessibili al ridimensionamento.
                    // L'editor sta sempre nello stesso contenitore: lo scroll non si perde.
                    let full = ui.available_rect_before_wrap();
                    const MIN_PART: f32 = 60.0;
                    const HANDLE: f32 = 6.0;
                    let top_h = if has_output {
                        (full.height() * frac).clamp(MIN_PART, (full.height() - MIN_PART).max(MIN_PART))
                    } else {
                        full.height()
                    };
                    let top_rect = egui::Rect::from_min_size(full.min, egui::vec2(full.width(), top_h));
                    ui.scope_builder(egui::UiBuilder::new().id_salt(panel_id).max_rect(top_rect), editor_ui);
                    let handle = egui::Rect::from_min_size(
                        egui::pos2(full.min.x, full.min.y + top_h),
                        egui::vec2(full.width(), HANDLE),
                    );
                    if has_output {
                        let resp = ui
                            .interact(handle, panel_id.with("split"), egui::Sense::drag())
                            .on_hover_cursor(egui::CursorIcon::ResizeVertical);
                        if resp.dragged() && full.height() > 0.0 {
                            tab.editor_frac =
                                ((top_h + resp.drag_delta().y) / full.height()).clamp(0.1, 0.9);
                        }
                        let y = handle.center().y;
                        ui.painter().hline(
                            full.x_range(),
                            y,
                            ui.visuals().widgets.noninteractive.bg_stroke,
                        );
                    }

                    let selected: Option<String> = tab
                        .selection
                        .map(|(a, b)| tab.sql.chars().skip(a).take(b - a).collect());
                    if script || (run && selected.as_deref().is_some_and(|s| sql_split::statements(s).len() > 1)) {
                        action = Some(Action::Script(sql_split::statements(selected.as_deref().unwrap_or(&tab.sql))));
                    } else if run || explain {
                        let sql = match &selected {
                            Some(sel) => sql_split::clean_selection(sel),
                            None => sql_split::statement_at(&tab.sql, tab.cursor),
                        };
                        if !sql.is_empty() {
                            let sql = if explain {
                                format!("EXPLAIN PLAN FOR {}", sql.trim().trim_end_matches(';'))
                            } else {
                                sql
                            };
                            action = Some(Action::Run(sql));
                        }
                    }
                    if has_output {
                        let rest = egui::Rect::from_min_max(egui::pos2(full.min.x, handle.max.y), full.max);
                        ui.scope_builder(egui::UiBuilder::new().max_rect(rest), |ui| {
                            show_results(ui, tab, &mut action);
                        });
                    }
                }
                TabKind::Object(_) => {
                    let TabKind::Object(info) = &tab.kind else {
                        unreachable!()
                    };
                    let info = info.clone();
                    let table_like = object_sql::has_data(&info.object_type);
                    let mut reload = false;

                    ui.horizontal_wrapped(|ui| {
                        ui.strong(&info.name);
                        ui.weak(info.object_type.to_lowercase());
                        ui.separator();
                        if table_like {
                            for &sec in object_sql::sections(&info.object_type) {
                                ui.selectable_value(&mut tab.section, sec, sec.label());
                            }
                        } else {
                            ui.label(t!("app.source"));
                        }
                        if running {
                            if stop_button(ui, started).clicked() {
                                action = Some(Action::Cancel);
                            }
                        } else if ui.button(format!("⟳ {}", t!("app.reload"))).clicked() {
                            reload = true;
                        }
                        if tab.section == Section::Data {
                            status_label(ui, tab, has_more);
                        }
                    });
                    ui.separator();

                    if reload {
                        tab.aux.clear();
                        tab.ddl = None;
                        tab.aux_pending = None;
                        if table_like && !running {
                            action = Some(Action::Run(object_sql::data_sql(&info.name)));
                        }
                    }
                    if tab.auto_run {
                        tab.auto_run = false;
                        action = Some(Action::Run(object_sql::data_sql(&info.name)));
                    }

                    let is_table = info.object_type == "TABLE";
                    if tab.section != Section::Data {
                        match &tab.schema_msg {
                            Some(Ok(m)) => {
                                ui.colored_label(palette(ui).ok, m.as_str());
                            }
                            Some(Err(e)) => {
                                ui.colored_label(palette(ui).error, e.as_str());
                            }
                            None => {}
                        }
                    }
                    if tab.schema_pending.is_some() {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(t!("app.schema_editing"));
                        });
                    }

                    match tab.section {
                        Section::Data => show_results(ui, tab, &mut action),
                        section @ (Section::Columns
                        | Section::Constraints
                        | Section::ForeignKeys
                        | Section::References
                        | Section::Triggers
                        | Section::Indexes) => {
                            match tab.aux.get(&section) {
                                None => {
                                    want_aux = Some(section);
                                    ui.spinner();
                                }
                                Some(Err(e)) => {
                                    ui.colored_label(palette(ui).error, e.as_str());
                                }
                                Some(Ok(r))
                                    if is_table && schema_edit::is_editable(section) =>
                                {
                                    let state = tab.schema.entry(section).or_default();
                                    let mut open_cell = None;
                                    schema_section_ui(
                                        ui,
                                        r,
                                        state,
                                        section,
                                        &info.name,
                                        tab.schema_pending.is_some(),
                                        &mut action,
                                        &mut open_cell,
                                    );
                                    if let Some((row, c)) = open_cell {
                                        tab.viewer = make_viewer(
                                            r,
                                            tab.schema.get(&section).map(|s| &s.edits),
                                            Some(section),
                                            r.columns[c].clone(),
                                            row,
                                            c,
                                        );
                                    }
                                }
                                Some(Ok(r)) if r.rows.is_empty() => {
                                    ui.weak(t!("app.no_items"));
                                }
                                Some(Ok(r)) => {
                                    let mut open_cell = None;
                                    render_results_table(ui, r, None, &mut open_cell, None, None);
                                    if let Some((row, c)) = open_cell {
                                        tab.viewer =
                                            make_viewer(r, None, None, r.columns[c].clone(), row, c);
                                    }
                                }
                            }
                        }
                        Section::Ddl => match &tab.ddl {
                            None => {
                                want_aux = Some(Section::Ddl);
                                ui.spinner();
                            }
                            Some(Err(e)) => {
                                ui.colored_label(palette(ui).error, e.as_str());
                            }
                            Some(Ok(text)) => {
                                let (open_find, step) = find_bar::keys(ui);
                                if open_find {
                                    tab.ddl_find.open(text, tab.ddl_caret.selection);
                                }
                                ui.horizontal(|ui| {
                                    if ui.button(t!("app.copy")).clicked() {
                                        ui.ctx().copy_text(text.clone());
                                    }
                                    if ui.button(t!("app.find")).on_hover_text(t!("app.find_tip")).clicked() {
                                        tab.ddl_find.open(text, tab.ddl_caret.selection);
                                    }
                                    ui.weak(t!("app.n_rows", n = text.lines().count()));
                                });
                                let matches = tab.ddl_find.bar(ui, text, &tab.ddl_caret, step, false);
                                let row_h = ui.fonts_mut(|f| {
                                    f.row_height(&egui::FontId::monospace(FONT_SIZE))
                                });
                                let rows = ((ui.available_height() / row_h).floor() as usize).max(4);
                                tab.ddl_find.reveal(ui);
                                // &str come buffer: sola lettura.
                                let mut ro: &str = text;
                                let (output, _) = CodeEditor::default()
                                    .id_source(format!("ddl_{}", tab.id))
                                    .with_rows(rows)
                                    .with_fontsize(FONT_SIZE)
                                    .with_theme(if self.dark { DBEAVER_DARK } else { DBEAVER_THEME })
                                    .with_numlines(true)
                                    .vscroll(true)
                                    .show(ui, &mut ro, &self.syntax);
                                tab.ddl_find.after(ui, &output, &matches, &mut tab.ddl_caret);
                            }
                        },
                    }
                }
            }
            show_value_viewer(ui, tab);
        });

        if let Some(section) = want_aux
            && self.tabs[tab_idx].aux_pending.is_none()
        {
            self.start_aux(&ctx, tab_idx, section);
        }
        if self.tabs[tab_idx].rerun
            && !matches!(self.tabs[tab_idx].status, QueryStatus::Running)
        {
            self.tabs[tab_idx].rerun = false;
            action = Some(Action::Resort);
        }
        match action {
            Some(Action::Run(sql)) => {
                self.tabs[tab_idx].sort = None;
                self.start_query(&ctx, tab_idx, Some(sql));
            }
            Some(Action::Script(mut stmts)) => {
                if let Some(last) = stmts.pop() {
                    let tab = &mut self.tabs[tab_idx];
                    tab.sort = None;
                    tab.script = stmts;
                    self.start_query(&ctx, tab_idx, Some(last));
                }
            }
            Some(Action::Resort) => {
                let sql = self.tabs[tab_idx].executed_sql.clone();
                self.start_query(&ctx, tab_idx, Some(sql));
            }
            Some(Action::LoadMore) => self.start_query(&ctx, tab_idx, None),
            Some(Action::Commit) => self.start_tx_end(&ctx, tab_idx, true),
            Some(Action::Rollback) => self.start_tx_end(&ctx, tab_idx, false),
            Some(Action::Cancel) => self.cancel_query(tab_idx),
            Some(Action::Export(fmt)) => self.start_export(&ctx, tab_idx, fmt),
            Some(Action::CancelExport) => {
                if let Some(job) = &self.tabs[tab_idx].export {
                    job.cancel.store(true, Ordering::Relaxed);
                }
            }
            Some(Action::SaveSchema(section)) => self.start_schema_save(&ctx, tab_idx, section),
            Some(Action::SaveEdits) => self.start_save(&ctx, tab_idx),
            Some(Action::SetManualTx(on)) => self.set_manual_tx(tab_idx, on),
            None => {}
        }

        if let Some(d) = &mut self.snippet_dialog
            && d.show(&ctx, &mut self.snippets)
        {
            self.snippet_dialog = None;
            self.nav.sel_query.clear();
        }
        let events = self.dialog.show(&ctx, &mut self.store);
        self.apply_dialog_events(events);
        self.apply_nav_actions(&ctx, nav_actions);
        self.save_workspace(&ctx);
    }
}

/// DDL dell'oggetto più quello dipendente. Il DDL principale deve riuscire;
/// i dipendenti falliscono (ORA-31608) quando non ce ne sono, e allora si saltano.
fn full_ddl_result(
    conn: &mut dyn crate::db::DbConnection,
    main_sql: &str,
    object_type: &str,
    name: &str,
) -> Result<crate::db::QueryResult, String> {
    let _ = conn.execute_query(object_sql::DDL_SETUP_SQL, 0, 1);
    let main = conn.execute_query(main_sql, 0, 1).map_err(|e| e.to_string())?;
    let mut parts = vec![object_sql::ddl_text(&main)];
    for kind in object_sql::dependent_kinds(object_type) {
        let sql = object_sql::dependent_ddl_sql(kind, name);
        if let Ok(r) = conn.execute_query(&sql, 0, 1) {
            let text = object_sql::ddl_text(&r);
            if !text.is_empty() {
                parts.push(text);
            }
        }
    }
    Ok(crate::db::QueryResult {
        columns: vec!["ddl".into()],
        rows: vec![vec![crate::db::CellValue::Text(parts.join("\n\n"))]],
        has_more: false,
        message: None,
        ..Default::default()
    })
}

/// Bottone Interrompi con il tempo trascorso dall'inizio dell'esecuzione.
fn stop_button(ui: &mut egui::Ui, started: Instant) -> egui::Response {
    let secs = started.elapsed().as_secs();
    let time = if secs >= 3600 {
        format!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
    } else {
        format!("{:02}:{:02}", secs / 60, secs % 60)
    };
    ui.ctx().request_repaint_after(Duration::from_millis(500));
    ui.add(
        egui::Button::new(egui::RichText::new(format!("⏹ {} {time}", t!("app.stop"))).color(egui::Color32::WHITE).strong())
            .fill(egui::Color32::from_rgb(200, 40, 40)),
    )
}

/// Esegue `f` sulla connessione dedicata del tab, aprendola (in modalità
/// manuale) al primo uso.
fn with_tx_conn<T>(
    slot: &TxConn,
    pool: &Arc<ConnectionPool>,
    f: impl FnOnce(&mut dyn DbConnection) -> Result<T, DbError>,
) -> Result<T, DbError> {
    let mut guard = slot.lock().unwrap();
    if guard.is_none() {
        let mut conn = pool.acquire(POOL_ACQUIRE_TIMEOUT)?;
        conn.set_autocommit(false);
        *guard = Some(conn);
    }
    f(&mut **guard.as_mut().unwrap())
}

fn release_tx_conn(slot: &TxConn) {
    let slot = Arc::clone(slot);
    std::thread::spawn(move || {
        if let Some(mut conn) = slot.lock().unwrap().take() {
            conn.set_autocommit(true);
        }
    });
}

/// Sezione di struttura modificabile: stessa griglia dei dati, più la
/// barra con aggiungi/elimina/salva e l'anteprima del DDL che verrà eseguito.
#[allow(clippy::too_many_arguments)]
fn schema_section_ui(
    ui: &mut egui::Ui,
    r: &QueryResult,
    state: &mut SchemaState,
    section: Section,
    table: &str,
    saving: bool,
    action: &mut Option<Action>,
    open_cell: &mut Option<(usize, usize)>,
) {
    let n_rows = r.rows.len();
    let script = schema_edit::build(section, table, r, &state.edits);
    let n = state.edits.count();
    let can_save = !saving && matches!(&script, Ok(s) if !s.is_empty());

    ui.horizontal(|ui| {
        if schema_edit::insertable(section)
            && ui
                .add_enabled(!saving, egui::Button::new(t!("app.new_row")))
                .on_hover_text(t!("app.new_row_tip_short"))
                .clicked()
        {
            state.edits.inserted.push(vec![String::new(); r.columns.len()]);
            state.selected_row = Some(n_rows + state.edits.inserted.len() - 1);
        }
        if ui
            .add_enabled(!saving && state.selected_row.is_some(), egui::Button::new(format!("🗑 {}", t!("app.delete_row"))))
            .on_hover_text(t!("app.delete_row_tip"))
            .clicked()
            && let Some(sel) = state.selected_row
        {
            if sel < n_rows {
                if !state.edits.deleted.remove(&sel) {
                    state.edits.deleted.insert(sel);
                }
            } else if sel - n_rows < state.edits.inserted.len() {
                state.edits.inserted.remove(sel - n_rows);
                state.selected_row = None;
            }
        }
        let shortcut = ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::S));
        if ui
            .add_enabled(can_save, egui::Button::new(format!("💾 {} ({n})", t!("app.save"))))
            .clicked()
            || (shortcut && can_save)
        {
            *action = Some(Action::SaveSchema(section));
        }
        if ui.add_enabled(n > 0, egui::Button::new(format!("✖ {}", t!("app.cancel_edits")))).clicked() {
            state.edits = Edits::default();
            state.editing = None;
        }
        ui.weak("(?)").on_hover_text(t!("app.keys_hint"));
    });

    match &script {
        Ok(s) if !s.is_empty() => {
            egui::CollapsingHeader::new(t!("app.sql_to_run", n = s.len()))
                .default_open(true)
                .show(ui, |ui| {
                    egui::ScrollArea::vertical().max_height(90.0).show(ui, |ui| {
                        for stmt in s {
                            ui.add(egui::Label::new(egui::RichText::new(format!("{stmt};")).monospace()));
                        }
                    });
                });
        }
        Err(e) => {
            ui.colored_label(palette(ui).error, e.as_str());
        }
        _ => {}
    }

    let (_, clicked, _) = render_results_table(
        ui,
        r,
        state.selected_row,
        open_cell,
        Some(crate::edit::GridEdit {
            edits: &mut state.edits,
            editing: &mut state.editing,
            sel: &mut state.sel,
        }),
        None,
    );
    if clicked.is_some() {
        state.selected_row = clicked;
    }
}

/// Finestra del valore di una cella. Con `edits` (griglia modificabile) il
/// testo include le modifiche in sospeso e si può modificare.
fn make_viewer(
    result: &QueryResult,
    edits: Option<&Edits>,
    scope: Option<Section>,
    title: String,
    row: usize,
    col: usize,
) -> Option<ValueViewer> {
    let text = match edits {
        Some(e) if row < result.rows.len() + e.inserted.len() => {
            edit::current_text(result, e, row, col)
        }
        _ => cell_text(result.rows.get(row)?.get(col)?),
    };
    let editable = edits.is_some_and(|e| {
        edit::col_editable(result, col, row >= result.rows.len()) && !e.deleted.contains(&row)
    });
    Some(ValueViewer {
        title,
        orig: text.clone(),
        text,
        target: editable.then_some((row, col)),
        scope,
        editable,
        find: Default::default(),
        caret: Default::default(),
    })
}
