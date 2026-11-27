use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Snippet {
    pub title: String,
    #[serde(default)]
    pub description: String,
    pub sql: String,
}

/// Cartella del repertorio: le cartelle fanno da categoria e possono annidarsi.
#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Folder {
    pub name: String,
    #[serde(default)]
    pub folders: Vec<Folder>,
    #[serde(default)]
    pub queries: Vec<Snippet>,
}

impl Folder {
    /// Cartella a cui si arriva scendendo per indici di sottocartella.
    pub fn at(&self, path: &[usize]) -> Option<&Folder> {
        path.iter().try_fold(self, |f, &i| f.folders.get(i))
    }

    fn at_mut(&mut self, path: &[usize]) -> Option<&mut Folder> {
        path.iter().try_fold(self, |f, &i| f.folders.get_mut(i))
    }
}

/// Repertorio globale di query, salvato in `snippets.json`.
pub struct Snippets {
    pub root: Folder,
}

fn path() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("rust-sql-client").join("snippets.json"))
}

impl Snippets {
    /// Se il file manca parte con le query di amministrazione Oracle.
    pub fn load() -> Self {
        let root = path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|t| serde_json::from_str(&t).ok());
        Self {
            root: root.unwrap_or_else(defaults),
        }
    }

    fn save(&self) {
        if let Some(p) = path() {
            if let Some(dir) = p.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Ok(text) = serde_json::to_string_pretty(&self.root) {
                let _ = std::fs::write(p, text);
            }
        }
    }

    fn edit(&mut self, f: impl FnOnce(&mut Self)) {
        f(self);
        self.save();
    }

    /// Sposta una query in un'altra cartella (in fondo).
    pub fn move_query(&mut self, from: &[usize], idx: usize, to: &[usize]) {
        if from == to {
            return;
        }
        self.edit(|s| {
            let Some(q) = s.root.at_mut(from).filter(|f| idx < f.queries.len()).map(|f| f.queries.remove(idx)) else {
                return;
            };
            match s.root.at_mut(to) {
                Some(f) => f.queries.push(q),
                None => {
                    if let Some(f) = s.root.at_mut(from) {
                        f.queries.insert(idx, q);
                    }
                }
            }
        });
    }

    /// Elimina una query (`Some(idx)`) o l'intera cartella indicata da `path`.
    pub fn delete(&mut self, path: &[usize], query: Option<usize>) {
        self.edit(|s| match (query, path.split_last()) {
            (Some(i), _) => {
                if let Some(f) = s.root.at_mut(path)
                    && i < f.queries.len()
                {
                    f.queries.remove(i);
                }
            }
            (None, Some((&i, parent))) => {
                if let Some(f) = s.root.at_mut(parent)
                    && i < f.folders.len()
                {
                    f.folders.remove(i);
                }
            }
            (None, None) => {}
        });
    }
}

#[derive(Clone)]
pub enum Target {
    NewFolder(Vec<usize>),
    RenameFolder(Vec<usize>),
    NewQuery(Vec<usize>),
    EditQuery(Vec<usize>, usize),
}

/// Finestra per creare/modificare una cartella o una query.
pub struct Dialog {
    target: Target,
    snippet: Snippet,
}

impl Dialog {
    pub fn open(snippets: &Snippets, target: Target) -> Self {
        let snippet = match &target {
            Target::RenameFolder(p) => Snippet {
                title: snippets.root.at(p).map(|f| f.name.clone()).unwrap_or_default(),
                ..Default::default()
            },
            Target::EditQuery(p, i) => snippets
                .root
                .at(p)
                .and_then(|f| f.queries.get(*i))
                .cloned()
                .unwrap_or_default(),
            _ => Snippet::default(),
        };
        Self { target, snippet }
    }

    /// Mostra la finestra; ritorna `true` quando va chiusa.
    pub fn show(&mut self, ctx: &egui::Context, snippets: &mut Snippets) -> bool {
        let is_query = matches!(self.target, Target::NewQuery(_) | Target::EditQuery(..));
        let title = match self.target {
            Target::NewFolder(_) => "Nuova cartella",
            Target::RenameFolder(_) => "Rinomina cartella",
            Target::NewQuery(_) => "Nuova query",
            Target::EditQuery(..) => "Modifica query",
        };
        let mut close = false;
        let mut save = false;
        egui::Modal::new(egui::Id::new("snippet_dialog")).show(ctx, |ui| {
                ui.set_width((ctx.content_rect().width() * 0.8).min(1100.0));
                ui.heading(title);
                ui.label(if is_query { "Titolo" } else { "Nome" });
                ui.add(egui::TextEdit::singleline(&mut self.snippet.title).desired_width(f32::INFINITY));
                if is_query {
                    ui.label("Descrizione");
                    ui.add(egui::TextEdit::singleline(&mut self.snippet.description).desired_width(f32::INFINITY));
                    ui.label("SQL");
                    let mut no_wrap = |ui: &egui::Ui, text: &dyn egui::TextBuffer, _wrap: f32| {
                        let font = egui::TextStyle::Monospace.resolve(ui.style());
                        let color = ui.visuals().text_color();
                        ui.fonts_mut(|f| f.layout(text.as_str().to_owned(), font, color, f32::INFINITY))
                    };
                    egui::ScrollArea::both().max_height(360.0).show(ui, |ui| {
                        ui.add(
                            egui::TextEdit::multiline(&mut self.snippet.sql)
                                .code_editor()
                                .layouter(&mut no_wrap)
                                .desired_rows(10)
                                .desired_width(f32::INFINITY),
                        );
                    });
                }
                let valid = !self.snippet.title.trim().is_empty() && (!is_query || !self.snippet.sql.trim().is_empty());
                ui.horizontal(|ui| {
                    save = ui.add_enabled(valid, egui::Button::new("Salva")).clicked();
                    close = ui.button("Annulla").clicked();
                });
            });
        if save {
            let s = std::mem::take(&mut self.snippet);
            let target = self.target.clone();
            snippets.edit(|sn| match target {
                Target::NewFolder(p) => {
                    if let Some(f) = sn.root.at_mut(&p) {
                        f.folders.push(Folder {
                            name: s.title.trim().into(),
                            ..Default::default()
                        });
                    }
                }
                Target::RenameFolder(p) => {
                    if let Some(f) = sn.root.at_mut(&p) {
                        f.name = s.title.trim().into();
                    }
                }
                Target::NewQuery(p) => {
                    if let Some(f) = sn.root.at_mut(&p) {
                        f.queries.push(s);
                    }
                }
                Target::EditQuery(p, i) => {
                    if let Some(q) = sn.root.at_mut(&p).and_then(|f| f.queries.get_mut(i)) {
                        *q = s;
                    }
                }
            });
            close = true;
        }
        close
    }
}

fn q(title: &str, description: &str, sql: &str) -> Snippet {
    Snippet {
        title: title.into(),
        description: description.into(),
        sql: sql.into(),
    }
}

fn folder(name: &str, queries: Vec<Snippet>) -> Folder {
    Folder {
        name: name.into(),
        folders: vec![],
        queries,
    }
}

/// Query di amministrazione Oracle (richiedono i privilegi sulle viste DBA_/V$).
fn defaults() -> Folder {
    let admin = Folder {
        name: "Admin".into(),
        queries: vec![],
        folders: vec![
            folder(
                "Tablespace",
                vec![
                    q(
                        "Spazio per tablespace",
                        "Dimensione, usato, libero e percentuale per ogni tablespace",
                        "SELECT df.tablespace_name,\n       ROUND(df.total_mb) AS total_mb,\n       ROUND(df.total_mb - NVL(fs.free_mb, 0)) AS used_mb,\n       ROUND(NVL(fs.free_mb, 0)) AS free_mb,\n       ROUND((df.total_mb - NVL(fs.free_mb, 0)) / df.total_mb * 100, 1) AS pct_used\nFROM (SELECT tablespace_name, SUM(bytes) / 1024 / 1024 AS total_mb\n      FROM dba_data_files GROUP BY tablespace_name) df\nLEFT JOIN (SELECT tablespace_name, SUM(bytes) / 1024 / 1024 AS free_mb\n           FROM dba_free_space GROUP BY tablespace_name) fs\n  ON fs.tablespace_name = df.tablespace_name\nORDER BY pct_used DESC",
                    ),
                    q(
                        "Datafile",
                        "File dei tablespace con autoextend e dimensione massima",
                        "SELECT tablespace_name, file_name, ROUND(bytes / 1024 / 1024) AS mb,\n       autoextensible, ROUND(maxbytes / 1024 / 1024) AS max_mb\nFROM dba_data_files\nORDER BY tablespace_name, file_name",
                    ),
                ],
            ),
            folder(
                "Sessioni",
                vec![
                    q(
                        "Sessioni utente",
                        "Sessioni utente con stato e tempo dall'ultima chiamata",
                        "SELECT sid, serial#, username, status, machine, program, sql_id, last_call_et\nFROM v$session\nWHERE type = 'USER'\nORDER BY status, last_call_et DESC",
                    ),
                    q(
                        "Sessioni bloccate",
                        "Chi è in attesa e da quale sessione è bloccato",
                        "SELECT blocked.sid AS blocked_sid, blocked.username AS blocked_user,\n       blocker.sid AS blocker_sid, blocker.serial# AS blocker_serial, blocker.username AS blocker_user,\n       blocked.event, blocked.seconds_in_wait\nFROM v$session blocked\nJOIN v$session blocker ON blocker.sid = blocked.blocking_session\nORDER BY blocked.seconds_in_wait DESC",
                    ),
                    q(
                        "Termina sessione",
                        "Sostituire sid e serial# (es. dalle sessioni bloccate)",
                        "ALTER SYSTEM KILL SESSION 'sid,serial#' IMMEDIATE",
                    ),
                ],
            ),
            folder(
                "Lock",
                vec![
                    q(
                        "Oggetti bloccati",
                        "Oggetti con lock attivi, sessione e modalità",
                        "SELECT lo.session_id AS sid, s.serial#, s.username, o.owner, o.object_name, o.object_type,\n       DECODE(lo.locked_mode, 1, 'NULL', 2, 'ROW SHARE', 3, 'ROW EXCLUSIVE', 4, 'SHARE',\n              5, 'SHARE ROW EXCLUSIVE', 6, 'EXCLUSIVE') AS lock_mode\nFROM v$locked_object lo\nJOIN dba_objects o ON o.object_id = lo.object_id\nJOIN v$session s ON s.sid = lo.session_id\nORDER BY o.object_name",
                    ),
                    q(
                        "Transazioni aperte",
                        "Transazioni non ancora confermate, con inizio e undo usato",
                        "SELECT s.sid, s.serial#, s.username, t.start_time, t.used_ublk, t.used_urec\nFROM v$transaction t\nJOIN v$session s ON s.taddr = t.addr\nORDER BY t.start_time",
                    ),
                ],
            ),
            folder(
                "Prestazioni",
                vec![q(
                    "Query più costose",
                    "Prime 20 query in cache per tempo totale",
                    "SELECT sql_id, executions, ROUND(elapsed_time / 1e6) AS elapsed_s, buffer_gets,\n       SUBSTR(sql_text, 1, 100) AS sql_text\nFROM v$sql\nORDER BY elapsed_time DESC\nFETCH FIRST 20 ROWS ONLY",
                )],
            ),
        ],
    };
    Folder {
        name: "Query".into(),
        folders: vec![admin],
        queries: vec![],
    }
}
