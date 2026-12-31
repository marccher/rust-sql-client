use crate::sql_split;
use rust_i18n::t;
use super::sdo;
use super::{CellValue, ConnectionConfig, DbConnection, DbError, QueryResult};

pub struct OracleConnection {
    inner: oracledb::Connection,
    /// true dopo un errore: lo stato del protocollo è incerto, la connessione
    /// non va rimessa nel pool.
    poisoned: bool,
    /// false = transazione manuale (commit/rollback espliciti).
    autocommit: bool,
    interrupt: Option<std::sync::Arc<oracledb::InterruptHandle>>,
}

/// Come leggere una colonna. Il tipo si decide UNA volta per colonna dai
/// metadati, invece di provare conversioni a caso cella per cella (ogni
/// tentativo fallito costruiva un errore).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Text,
    Number,
    Timestamp,
    Float32,
    Float64,
    Binary,
    Geometry,
    Other,
}

/// Classifica dal nome del tipo Oracle ("VARCHAR2(100)", "NUMBER(10,2)", ...).
fn kind_of(type_name: &str) -> Kind {
    let t = type_name.to_uppercase();
    if t.starts_with("BINARY_FLOAT") {
        Kind::Float32
    } else if t.starts_with("BINARY_DOUBLE") {
        Kind::Float64
    } else if t.starts_with("NUMBER") || t.starts_with("FLOAT") {
        Kind::Number
    } else if t.starts_with("TIMESTAMP") || t.starts_with("DATE") {
        Kind::Timestamp
    } else if t.contains("SDO_GEOMETRY") || t == "OBJECT" {
        Kind::Geometry
    } else if t.contains("RAW") || t.contains("BLOB") {
        Kind::Binary
    } else if t.contains("CHAR") || t.contains("CLOB") || t.starts_with("LONG") || t.contains("ROWID")
    {
        Kind::Text
    } else {
        Kind::Other
    }
}

/// Legge un SDO_GEOMETRY e lo restituisce come WKT.
fn geometry_wkt(g: &mut oracledb::DbObject) -> Option<String> {
    let gtype = g.get::<Option<i64>>("SDO_GTYPE").ok()??;
    let srid = g.get::<Option<i64>>("SDO_SRID").ok()?;
    let point = g
        .take::<Option<oracledb::DbObject>>("SDO_POINT")
        .ok()?
        .map(|p| {
            ["X", "Y", "Z"]
                .iter()
                .filter_map(|a| p.get::<Option<f64>>(*a).ok().flatten())
                .collect::<Vec<f64>>()
        });
    let elem_info: Vec<usize> = g
        .take::<Option<oracledb::DbCollection>>("SDO_ELEM_INFO")
        .ok()?
        .map(Vec::try_from)
        .transpose()
        .ok()?
        .unwrap_or_default();
    let ordinates: Vec<f64> = g
        .take::<Option<oracledb::DbCollection>>("SDO_ORDINATES")
        .ok()?
        .map(Vec::try_from)
        .transpose()
        .ok()?
        .unwrap_or_default();
    Some(sdo::to_wkt(usize::try_from(gtype).ok()?, srid, point, &elem_info, &ordinates))
}

/// Salta spazi e commenti iniziali (`-- ...` e `/* ... */`).
fn skip_comments(mut s: &str) -> &str {
    loop {
        s = s.trim_start();
        if let Some(rest) = s.strip_prefix("--") {
            s = rest.split_once('\n').map_or("", |(_, r)| r);
        } else if let Some(rest) = s.strip_prefix("/*") {
            s = rest.split_once("*/").map_or("", |(_, r)| r);
        } else {
            return s;
        }
    }
}

/// La paginazione funziona solo avvolgendo una SELECT (o una WITH).
fn is_select(sql: &str) -> bool {
    let head: String = skip_comments(sql)
        .chars()
        .take(6)
        .collect::<String>()
        .to_uppercase();
    head.starts_with("SELECT") || head.starts_with("WITH") || head.starts_with('(')
}

/// Parole chiave al livello più esterno (fuori da parentesi, stringhe,
/// identificatori tra virgolette e commenti), in maiuscolo.
fn top_level_words(sql: &str) -> Vec<String> {
    let c: Vec<char> = sql.chars().collect();
    let (mut i, mut depth) = (0, 0usize);
    let mut words = Vec::new();
    while i < c.len() {
        match c[i] {
            '\'' | '"' => {
                let q = c[i];
                i += 1;
                while i < c.len() && c[i] != q {
                    i += 1;
                }
            }
            '-' if c.get(i + 1) == Some(&'-') => {
                while i < c.len() && c[i] != '\n' {
                    i += 1;
                }
            }
            '/' if c.get(i + 1) == Some(&'*') => {
                i += 2;
                while i + 1 < c.len() && !(c[i] == '*' && c[i + 1] == '/') {
                    i += 1;
                }
                i += 1;
            }
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ch if ch.is_alphabetic() || ch == '_' => {
                let start = i;
                while i + 1 < c.len() && (c[i + 1].is_alphanumeric() || matches!(c[i + 1], '_' | '$' | '#')) {
                    i += 1;
                }
                if depth == 0 {
                    words.push(c[start..=i].iter().collect::<String>().to_uppercase());
                }
            }
            _ => {}
        }
        i += 1;
    }
    words
}

/// Pagina con OFFSET/FETCH con bind variable. Di norma si accoda alla query
/// così com'è: avvolgerla in una subquery fallirebbe con ORA-00918 quando due
/// tabelle in join hanno colonne con lo stesso nome. Se la query ha già un
/// suo FETCH/OFFSET o un FOR UPDATE, l'unica via è avvolgerla.
/// L'a-capo prima della clausola serve se la query finisce con un commento `-- ...`.
fn paginate(sql: &str) -> String {
    let words = top_level_words(sql);
    let own_limit = words.iter().any(|w| matches!(w.as_str(), "FETCH" | "OFFSET" | "FOR"));
    if own_limit {
        format!("SELECT * FROM (\n{sql}\n) OFFSET :1 ROWS FETCH NEXT :2 ROWS ONLY")
    } else {
        format!("{sql}\nOFFSET :1 ROWS FETCH NEXT :2 ROWS ONLY")
    }
}

/// `2025-06-04T12:10:44.000000000` -> `2025-06-04 12:10:44.000`: millisecondi
/// sempre, altre cifre solo se significative.
fn format_timestamp(s: &str) -> String {
    let s = s.replacen('T', " ", 1);
    let Some((head, frac)) = s.split_once('.') else {
        return s;
    };
    let (digits, suffix) = match frac.find(|c: char| !c.is_ascii_digit()) {
        Some(i) => frac.split_at(i),
        None => (frac, ""),
    };
    let trimmed = digits.trim_end_matches('0');
    let keep = &digits[..trimmed.len().max(3).min(digits.len())];
    format!("{head}.{keep}{suffix}")
}

impl OracleConnection {
    pub fn connect(config: &ConnectionConfig) -> Result<Box<dyn DbConnection>, DbError> {
        let connect_string = format!("{}:{}/{}", config.host, config.port, config.service_name);

        // Il driver è una beta: un panic durante l'handshake non deve chiudere l'app.
        let conn = std::panic::catch_unwind(|| {
            oracledb::Config::default()
                .set_credentials(&config.username, &config.password)
                .set_connect_string(&connect_string)
                .and_then(oracledb::connect)
        })
        .map_err(|_| DbError::Connection(t!("oracle.driver_internal_error").to_string()))?
        .map_err(|e| DbError::Connection(e.to_string()))?;

        let conn_interrupt = conn
            .interrupt_handle()
            .ok()
            .flatten()
            .map(std::sync::Arc::new);
        Ok(Box::new(OracleConnection {
            inner: conn,
            poisoned: false,
            autocommit: true,
            interrupt: conn_interrupt,
        }))
    }

    fn read_cell(row: &mut oracledb::Row, i: usize, kind: Kind) -> CellValue {
        fn cell<T, E>(r: Result<Option<T>, E>, f: impl FnOnce(T) -> CellValue) -> CellValue {
            match r {
                Ok(Some(v)) => f(v),
                Ok(None) => CellValue::Null,
                Err(_) => CellValue::Text(t!("oracle.unreadable").to_string()),
            }
        }

        match kind {
            Kind::Text | Kind::Other => cell(row.get::<Option<String>>(i), CellValue::Text),
            Kind::Number => cell(row.get::<Option<oracledb::OracleNumber>>(i), |n| {
                CellValue::Number(n.to_string())
            }),
            Kind::Timestamp => cell(row.get::<Option<oracledb::OracleTimestamp>>(i), |t| {
                CellValue::Text(format_timestamp(&t.to_string()))
            }),
            Kind::Float32 => cell(row.get::<Option<f32>>(i), |v| {
                CellValue::Number(v.to_string())
            }),
            Kind::Float64 => cell(row.get::<Option<f64>>(i), |v| {
                CellValue::Number(v.to_string())
            }),
            Kind::Geometry => cell(row.take::<Option<oracledb::DbObject>>(i), |mut g| {
                let name = g.object_type().name().to_string();
                CellValue::Text(if name == "SDO_GEOMETRY" {
                    geometry_wkt(&mut g).unwrap_or_else(|| t!("oracle.unreadable").to_string())
                } else {
                    t!("oracle.object", name = name).to_string()
                })
            }),
            Kind::Binary => cell(row.get::<Option<Vec<u8>>>(i), |b| {
                CellValue::Text(t!("oracle.bytes", n = b.len()).to_string())
            }),
        }
    }

    fn run(
        &mut self,
        wrapped: &str,
        offset: usize,
        page_size: usize,
    ) -> Result<QueryResult, DbError> {
        let off = i32::try_from(offset).unwrap_or(i32::MAX);
        // Una riga in più del necessario: è così che sappiamo con certezza
        // se esiste un'altra pagina.
        let lim = u32::try_from(page_size + 1).unwrap_or(u32::MAX);

        let cursor = self
            .inner
            .query(wrapped, &[&off, &lim])
            .map_err(|e| DbError::Query(e.to_string()))?;

        let columns: Vec<String> = cursor
            .columns()
            .iter()
            .map(|c| c.name().to_string())
            .collect();
        let col_types: Vec<String> = cursor
            .columns()
            .iter()
            .map(|c| c.data_type().to_string())
            .collect();
        let kinds: Vec<Kind> = cursor
            .columns()
            .iter()
            .map(|c| kind_of(&c.data_type().to_string()))
            .collect();

        let mut rows: Vec<Vec<CellValue>> = Vec::with_capacity(page_size.min(1024));
        // Il cursore viene letto fino in fondo (al massimo page_size + 1
        // righe, per costruzione della query): mai abbandonato a metà.
        for row_result in cursor {
            let mut row = row_result.map_err(|e| DbError::Query(e.to_string()))?;
            rows.push(
                kinds
                    .iter()
                    .enumerate()
                    .map(|(i, k)| Self::read_cell(&mut row, i, *k))
                    .collect(),
            );
        }

        let has_more = rows.len() > page_size;
        rows.truncate(page_size);

        Ok(QueryResult {
            columns,
            rows,
            has_more,
            message: None,
            col_types,
            ..Default::default()
        })
    }

    /// DML, DDL e PL/SQL: nessuna paginazione. Auto-commit per default, come
    /// DBeaver: ogni connessione del pool deve vedere subito le modifiche.
    fn run_statement(&mut self, sql: &str) -> Result<QueryResult, DbError> {
        let affected = self
            .inner
            .execute(sql, &[])
            .map_err(|e| DbError::Query(e.to_string()))?
            .rows_affected();
        if self.autocommit {
            self.inner
                .commit()
                .map_err(|e| DbError::Query(e.to_string()))?;
        }

        let word = sql_split::first_word(sql);
        let message = match word.as_str() {
            "INSERT" | "UPDATE" | "DELETE" | "MERGE" => t!("oracle.rows_affected", n = affected).to_string(),
            _ => "Istruzione eseguita".to_string(),
        };
        Ok(QueryResult {
            columns: vec![],
            rows: vec![],
            has_more: false,
            message: Some(message),
            ..Default::default()
        })
    }
}

impl DbConnection for OracleConnection {
    fn execute_query(
        &mut self,
        sql: &str,
        offset: usize,
        page_size: usize,
    ) -> Result<QueryResult, DbError> {
        let trimmed = sql.trim();
        // Nei blocchi PL/SQL il `;` finale va tenuto.
        let body = if sql_split::is_plsql(trimmed) {
            trimmed
        } else {
            trimmed.trim_end_matches(';').trim_end()
        };

        let result = if is_select(body) {
            self.run(&paginate(body), offset, page_size)
        } else if sql_split::first_word(body) == "EXPLAIN" {
            // Il piano si legge con una seconda query, sulla stessa connessione.
            self.run_statement(body).and_then(|_| {
                self.run(
                    &paginate("SELECT plan_table_output FROM TABLE(DBMS_XPLAN.DISPLAY())"),
                    0,
                    page_size,
                )
            })
        } else {
            self.run_statement(body)
        };
        // In transazione manuale un errore SQL non deve buttare la connessione:
        // si perderebbe il lavoro non ancora confermato.
        if let Err(e) = &result {
            if e.to_string().contains("ORA-01013") {
                // Annullata dall'utente: il server ha già annullato l'istruzione.
                // Il rollback è per sicurezza (es. commit interrotto a metà).
                if self.autocommit {
                    let _ = self.inner.rollback();
                }
            } else if self.autocommit {
                self.poisoned = true;
            }
        }
        result
    }

    fn interrupter(&self) -> Option<super::Interrupter> {
        let handle = std::sync::Arc::clone(self.interrupt.as_ref()?);
        Some(std::sync::Arc::new(move |force| {
            if force {
                handle.kill()
            } else {
                handle.interrupt()
            }
        }))
    }

    fn set_autocommit(&mut self, on: bool) {
        self.autocommit = on;
    }

    fn commit(&mut self) -> Result<(), DbError> {
        self.inner
            .commit()
            .map_err(|e| DbError::Query(e.to_string()))
    }

    fn rollback(&mut self) -> Result<(), DbError> {
        self.inner
            .rollback()
            .map_err(|e| DbError::Query(e.to_string()))
    }

    // Una connessione in transazione manuale non torna nel pool: chiuderla
    // annulla ciò che non è stato confermato.
    fn is_alive(&mut self) -> bool {
        !self.poisoned && self.autocommit
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formato_timestamp() {
        assert_eq!(format_timestamp("2025-06-04T12:10:44.000000000"), "2025-06-04 12:10:44.000");
        assert_eq!(format_timestamp("2025-06-04T12:10:44.123456000"), "2025-06-04 12:10:44.123456");
    }

    #[test]
    fn classificazione_tipi() {
        assert_eq!(kind_of("VARCHAR2(100)"), Kind::Text);
        assert_eq!(kind_of("NVARCHAR2(10)"), Kind::Text);
        assert_eq!(kind_of("CHAR(1)"), Kind::Text);
        assert_eq!(kind_of("CLOB"), Kind::Text);
        assert_eq!(kind_of("NUMBER(10,2)"), Kind::Number);
        assert_eq!(kind_of("NUMBER"), Kind::Number);
        assert_eq!(kind_of("DATE"), Kind::Timestamp);
        assert_eq!(kind_of("TIMESTAMP(6)"), Kind::Timestamp);
        assert_eq!(kind_of("TIMESTAMP(6) WITH TIME ZONE"), Kind::Timestamp);
        assert_eq!(kind_of("RAW(16)"), Kind::Binary);
        assert_eq!(kind_of("BLOB"), Kind::Binary);
        assert_eq!(kind_of("LONG RAW"), Kind::Binary);
        assert_eq!(kind_of("BINARY_FLOAT"), Kind::Float32);
        assert_eq!(kind_of("BINARY_DOUBLE"), Kind::Float64);
        assert_eq!(kind_of("INTERVAL DAY TO SECOND"), Kind::Other);
    }

    #[test]
    fn riconosce_le_select() {
        assert!(is_select("select 1 from dual"));
        assert!(is_select("  SELECT * FROM t"));
        assert!(is_select("WITH x AS (SELECT 1 FROM dual) SELECT * FROM x"));
        assert!(is_select("-- commento\nSELECT 1 FROM dual"));
        assert!(is_select("/* hint */ /* altro */ select 1 from dual"));
        assert!(is_select("(SELECT 1 FROM dual)"));
        assert!(!is_select("UPDATE t SET a = 1"));
        assert!(!is_select("DELETE FROM t"));
        assert!(!is_select("BEGIN NULL; END;"));
        assert!(!is_select(""));
    }

    #[test]
    fn la_paginazione_regge_un_commento_finale() {
        let q = paginate("SELECT 1 FROM dual -- fine");
        assert!(q.contains("-- fine\nOFFSET"), "la clausola deve stare su una riga nuova: {q}");
        assert!(q.ends_with("OFFSET :1 ROWS FETCH NEXT :2 ROWS ONLY"));
    }

    #[test]
    fn senza_subquery_per_non_duplicare_le_colonne() {
        let q = paginate("SELECT a.*, b.* FROM a JOIN b ON a.id = b.id ORDER BY a.id");
        assert!(q.starts_with("SELECT a.*, b.*"));
        assert!(!q.contains("SELECT * FROM ("));
    }

    #[test]
    fn con_fetch_proprio_si_avvolge() {
        let q = paginate("SELECT * FROM t FETCH FIRST 5 ROWS ONLY");
        assert!(q.starts_with("SELECT * FROM (\n"));
        // FETCH dentro una subquery o una stringa non conta
        let q = paginate("SELECT 'fetch' FROM (SELECT 1 FROM dual OFFSET 1 ROWS)");
        assert!(!q.starts_with("SELECT * FROM (\n"));
    }
}
