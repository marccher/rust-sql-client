use rust_i18n::t;
use crate::db::{Interrupter, QueryResult};
use crate::edit::{EditCell, Edits};
use std::collections::HashMap;
use crate::db::pool::PooledConnection;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};

/// Connessione dedicata al tab in modalità transazione manuale.
pub type TxConn = Arc<Mutex<Option<PooledConnection>>>;

/// Righe per pagina. Con tabelle larghe (es. 266 colonne) 200 righe sono
/// già circa 2 MB in memoria.
pub const PAGE_SIZE: usize = 200;

#[derive(Clone, Copy, PartialEq)]
pub enum ResultView {
    Grid,
    Record,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Section {
    Data,
    Columns,
    Constraints,
    ForeignKeys,
    References,
    Triggers,
    Indexes,
    Ddl,
}

impl Section {
    pub fn label(self) -> String {
        match self {
            Section::Data => t!("tab.data"),
            Section::Columns => t!("tab.columns"),
            Section::Constraints => t!("tab.constraints"),
            Section::ForeignKeys => t!("tab.foreign_keys"),
            Section::References => t!("tab.references"),
            Section::Triggers => t!("tab.triggers"),
            Section::Indexes => t!("tab.indexes"),
            Section::Ddl => t!("tab.ddl"),
        }
        .to_string()
    }
}

#[derive(Clone)]
pub struct ObjectInfo {
    pub object_type: String,
    pub name: String,
}

pub enum TabKind {
    Query,
    Object(ObjectInfo),
}

pub struct ValueViewer {
    pub title: String,
    pub text: String,
    /// Valore all'apertura (o all'ultimo "Applica"): serve a sapere se è cambiato.
    pub orig: String,
    /// Cella (riga, colonna) a cui applicare la modifica, se modificabile.
    pub target: Option<(usize, usize)>,
    /// Sezione di struttura di appartenenza (None = risultato dei dati).
    pub scope: Option<Section>,
    pub editable: bool,
}

/// Modifiche in sospeso su una sezione di struttura (colonne, indici...).
#[derive(Default)]
pub struct SchemaState {
    pub edits: Edits,
    pub editing: Option<EditCell>,
    pub sel: Option<(usize, usize)>,
    pub selected_row: Option<usize>,
}

pub enum QueryStatus {
    Idle,
    Running,
    Success { elapsed_ms: u128 },
    Error(String),
}

pub type WorkerOutcome = Result<(QueryResult, u128), String>;

pub struct QueryTab {
    pub id: u64,
    /// Connessione a cui è legato il tab.
    pub conn: Option<u64>,
    pub kind: TabKind,
    pub section: Section,
    /// Sezioni tabellari (colonne, vincoli, indici...) caricate alla prima apertura.
    pub aux: HashMap<Section, Result<QueryResult, String>>,
    pub ddl: Option<Result<String, String>>,
    pub aux_pending: Option<(Section, Receiver<Result<QueryResult, String>>)>,
    /// Esegui automaticamente al prossimo frame (tab di un oggetto).
    pub auto_run: bool,
    pub title: String,
    /// Testo corrente dell'editor.
    pub sql: String,
    /// SQL eseguito dall'ultimo "Esegui". "Carica altre" usa questo, NON il
    /// testo dell'editor: se nel frattempo lo hai modificato, le pagine
    /// successive devono comunque appartenere alla query che hai lanciato.
    pub executed_sql: String,
    /// Ultimo cursore/selezione dell'editor (indici in caratteri): servono
    /// a "Esegui" anche quando il click sul bottone ha tolto il focus.
    pub cursor: usize,
    pub selection: Option<(usize, usize)>,
    pub find: FindState,
    pub selected_row: Option<usize>,
    /// Ordinamento della griglia: (colonna, crescente).
    pub sort: Option<(usize, bool)>,
    pub view: ResultView,
    /// Finestra con il valore completo di una cella (CLOB, testi lunghi).
    pub viewer: Option<ValueViewer>,
    pub status: QueryStatus,
    pub result: Option<QueryResult>,
    pub pending: Option<Receiver<WorkerOutcome>>,
    /// Transazione manuale: niente auto-commit, bottoni Commit/Rollback.
    pub manual_tx: bool,
    /// Quota dell'altezza data all'editor (il resto va ai risultati).
    pub editor_frac: f32,
    /// Risultato e query precedenti, rimessi al loro posto se l'esecuzione è un DML.
    pub prev: Option<(QueryResult, String)>,
    /// Esito dell'ultimo DML eseguito sopra la griglia mantenuta.
    pub dml_msg: Option<String>,
    pub tx_conn: TxConn,
    /// Numero di operazioni non ancora confermate (0 = nessuna).
    pub dirty: Arc<AtomicUsize>,
    /// Modifiche in sospeso sul risultato (se modificabile).
    pub edits: Edits,
    pub editing: Option<EditCell>,
    pub sel_cell: Option<(usize, usize)>,
    /// Ok(true) = dopo l'operazione va rieseguita la query.
    pub save_pending: Option<Receiver<Result<bool, String>>>,
    /// Rilancia l'ultima query al prossimo frame (dopo un salvataggio).
    pub rerun: bool,
    /// Interruzione della query in corso (impostata dal thread di lavoro).
    pub cancel: Arc<Mutex<Option<Interrupter>>>,
    pub cancelled: Arc<AtomicBool>,
    pub export: Option<crate::export::Job>,
    /// Esito dell'ultima esportazione.
    pub export_msg: Option<Result<String, String>>,
    pub schema: HashMap<Section, SchemaState>,
    pub schema_pending: Option<Receiver<Result<usize, String>>>,
    /// Esito dell'ultima modifica di struttura.
    pub schema_msg: Option<Result<String, String>>,
}

impl QueryTab {
    pub fn new(id: u64, title: impl Into<String>) -> Self {
        Self {
            id,
            conn: None,
            kind: TabKind::Query,
            section: Section::Data,
            aux: HashMap::new(),
            ddl: None,
            aux_pending: None,
            export: None,
            export_msg: None,
            auto_run: false,
            title: title.into(),
            sql: String::new(),
            executed_sql: String::new(),
            cursor: 0,
            selection: None,
            find: FindState::default(),
            selected_row: None,
            sort: None,
            view: ResultView::Grid,
            viewer: None,
            status: QueryStatus::Idle,
            result: None,
            pending: None,
            manual_tx: false,
            editor_frac: 2.0 / 3.0,
            prev: None,
            dml_msg: None,
            tx_conn: Arc::new(Mutex::new(None)),
            dirty: Arc::new(AtomicUsize::new(0)),
            edits: Edits::default(),
            editing: None,
            sel_cell: None,
            save_pending: None,
            rerun: false,
            cancel: Arc::new(Mutex::new(None)),
            cancelled: Arc::new(AtomicBool::new(false)),
            schema: HashMap::new(),
            schema_pending: None,
            schema_msg: None,
        }
    }
}

/// Barra di ricerca dell'editor.
#[derive(Default)]
pub struct FindState {
    pub open: bool,
    pub text: String,
    pub match_case: bool,
    pub focus: bool,
    /// Selezione da applicare all'editor al prossimo frame (indici in caratteri).
    pub jump: Option<(usize, usize)>,
    pub not_found: bool,
    /// Scroll orizzontale (px) da applicare all'editor al prossimo frame.
    pub reveal_dx: f32,
}
