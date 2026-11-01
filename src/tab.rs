use crate::db::QueryResult;
use std::sync::mpsc::Receiver;

/// Righe per pagina. Con tabelle larghe (es. 266 colonne) 200 righe sono
/// già circa 2 MB in memoria.
pub const PAGE_SIZE: usize = 200;

pub enum QueryStatus {
    Idle,
    Running,
    Success { elapsed_ms: u128 },
    Error(String),
}

pub type WorkerOutcome = Result<(QueryResult, u128), String>;

pub struct QueryTab {
    pub id: u64,
    pub title: String,
    /// Testo corrente dell'editor.
    pub sql: String,
    /// SQL eseguito dall'ultimo "Esegui". "Carica altre" usa questo, NON il
    /// testo dell'editor: se nel frattempo lo hai modificato, le pagine
    /// successive devono comunque appartenere alla query che hai lanciato.
    pub executed_sql: String,
    pub status: QueryStatus,
    pub result: Option<QueryResult>,
    pub pending: Option<Receiver<WorkerOutcome>>,
}

impl QueryTab {
    pub fn new(id: u64, title: impl Into<String>) -> Self {
        Self {
            id,
            title: title.into(),
            sql: String::new(),
            executed_sql: String::new(),
            status: QueryStatus::Idle,
            result: None,
            pending: None,
        }
    }
}
