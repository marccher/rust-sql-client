pub mod oracle;
pub mod pool;
mod sdo;

use std::fmt;
use rust_i18n::t;

/// Valore di una cella: distingue NULL da stringa vuota.
#[derive(Debug, Clone)]
pub enum CellValue {
    Null,
    Text(String),
    Number(String),
}

impl fmt::Display for CellValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CellValue::Null => write!(f, "(null)"),
            CellValue::Text(s) | CellValue::Number(s) => write!(f, "{s}"),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct QueryResult {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<CellValue>>,
    /// true se esiste almeno un'altra riga oltre a quelle restituite
    /// (abilita "Carica altre"). Esatto, non una stima: il driver chiede
    /// una riga in più del necessario proprio per saperlo.
    pub has_more: bool,
    /// Esito di un'istruzione che non restituisce righe (DML, DDL, PL/SQL).
    pub message: Option<String>,
    /// Tipo Oracle di ogni colonna (vuoto se non noto).
    pub col_types: Vec<String>,
    /// ROWID di ogni riga, presente solo se il risultato è modificabile.
    pub rowids: Vec<String>,
    /// Tabella sorgente se il risultato è modificabile.
    pub source_table: Option<String>,
}

#[derive(Debug, Clone)]
pub enum DbError {
    Connection(String),
    Query(String),
}

impl fmt::Display for DbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DbError::Connection(e) => write!(f, "{}", t!("db.connection_failed", e = e)),
            DbError::Query(e) => write!(f, "{}", t!("db.query_error", e = e)),
        }
    }
}

impl std::error::Error for DbError {}

/// Interrompe dall'esterno la chiamata in corso su una connessione.
/// Con `true` chiude la connessione (ultima risorsa), altrimenti chiede al
/// server di annullare l'istruzione.
pub type Interrupter = std::sync::Arc<dyn Fn(bool) + Send + Sync>;

/// Contratto che ogni database (Oracle oggi, altri domani) deve rispettare.
/// Sincrono/bloccante: va chiamato sempre da un thread di lavoro, mai dalla UI.
pub trait DbConnection: Send {
    /// Esegue `sql` e restituisce SOLO la pagina `[offset, offset + page_size)`.
    /// Il risultato è sempre letto per intero, così la connessione resta
    /// in uno stato pulito e può tornare nel pool subito.
    fn execute_query(
        &mut self,
        sql: &str,
        offset: usize,
        page_size: usize,
    ) -> Result<QueryResult, DbError>;

    /// Se supportato, permette di interrompere la query in corso da un altro
    /// thread; la connessione diventa inutilizzabile.
    fn interrupter(&self) -> Option<Interrupter> {
        None
    }

    /// Con `false` le modifiche restano in transazione fino a commit/rollback.
    fn set_autocommit(&mut self, _on: bool) {}

    fn commit(&mut self) -> Result<(), DbError> {
        Ok(())
    }

    fn rollback(&mut self) -> Result<(), DbError> {
        Ok(())
    }

    /// false = la connessione non va riusata (dopo un errore, per esempio):
    /// il pool la scarta invece di rimetterla in circolo.
    fn is_alive(&mut self) -> bool;
}

#[derive(Debug, Clone)]
pub struct ConnectionConfig {
    pub host: String,
    pub port: u16,
    pub service_name: String,
    pub username: String,
    pub password: String,
}
