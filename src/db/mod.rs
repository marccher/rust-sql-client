pub mod oracle;
pub mod pool;

use std::fmt;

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

#[derive(Debug, Clone)]
pub struct QueryResult {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<CellValue>>,
    /// true se esiste almeno un'altra riga oltre a quelle restituite
    /// (abilita "Carica altre"). Esatto, non una stima: il driver chiede
    /// una riga in più del necessario proprio per saperlo.
    pub has_more: bool,
}

#[derive(Debug, Clone)]
pub enum DbError {
    Connection(String),
    Query(String),
}

impl fmt::Display for DbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DbError::Connection(e) => write!(f, "Connessione fallita: {e}"),
            DbError::Query(e) => write!(f, "Errore query: {e}"),
        }
    }
}

impl std::error::Error for DbError {}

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
