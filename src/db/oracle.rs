use super::{CellValue, ConnectionConfig, DbConnection, DbError, QueryResult};

pub struct OracleConnection {
    inner: oracledb::Connection,
    /// true dopo un errore: lo stato del protocollo è incerto, la connessione
    /// non va rimessa nel pool.
    poisoned: bool,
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
    } else if t.contains("RAW") || t.contains("BLOB") {
        Kind::Binary
    } else if t.contains("CHAR") || t.contains("CLOB") || t.starts_with("LONG") || t.contains("ROWID")
    {
        Kind::Text
    } else {
        Kind::Other
    }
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

/// Avvolge la query in una paginazione OFFSET/FETCH con bind variable.
/// L'a-capo prima di `)` serve se la query finisce con un commento `-- ...`.
fn paginate(sql: &str) -> String {
    format!("SELECT * FROM (\n{sql}\n) OFFSET :1 ROWS FETCH NEXT :2 ROWS ONLY")
}

impl OracleConnection {
    pub fn connect(config: &ConnectionConfig) -> Result<Box<dyn DbConnection>, DbError> {
        let connect_string = format!("{}:{}/{}", config.host, config.port, config.service_name);

        let conn = oracledb::Config::default()
            .set_credentials(&config.username, &config.password)
            .set_connect_string(&connect_string)
            .and_then(oracledb::connect)
            .map_err(|e| DbError::Connection(e.to_string()))?;

        Ok(Box::new(OracleConnection {
            inner: conn,
            poisoned: false,
        }))
    }

    fn read_cell(row: &oracledb::Row, i: usize, kind: Kind) -> CellValue {
        fn cell<T, E>(r: Result<Option<T>, E>, f: impl FnOnce(T) -> CellValue) -> CellValue {
            match r {
                Ok(Some(v)) => f(v),
                Ok(None) => CellValue::Null,
                Err(_) => CellValue::Text("<non leggibile>".into()),
            }
        }

        match kind {
            Kind::Text | Kind::Other => cell(row.get::<Option<String>>(i), CellValue::Text),
            Kind::Number => cell(row.get::<Option<oracledb::OracleNumber>>(i), |n| {
                CellValue::Number(n.to_string())
            }),
            Kind::Timestamp => cell(row.get::<Option<oracledb::OracleTimestamp>>(i), |t| {
                CellValue::Text(t.to_string())
            }),
            Kind::Float32 => cell(row.get::<Option<f32>>(i), |v| {
                CellValue::Number(v.to_string())
            }),
            Kind::Float64 => cell(row.get::<Option<f64>>(i), |v| {
                CellValue::Number(v.to_string())
            }),
            Kind::Binary => cell(row.get::<Option<Vec<u8>>>(i), |b| {
                CellValue::Text(format!("<{} byte>", b.len()))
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
        let kinds: Vec<Kind> = cursor
            .columns()
            .iter()
            .map(|c| kind_of(&c.data_type().to_string()))
            .collect();

        let mut rows: Vec<Vec<CellValue>> = Vec::with_capacity(page_size.min(1024));
        // Il cursore viene letto fino in fondo (al massimo page_size + 1
        // righe, per costruzione della query): mai abbandonato a metà.
        for row_result in cursor {
            let row = row_result.map_err(|e| DbError::Query(e.to_string()))?;
            rows.push(
                kinds
                    .iter()
                    .enumerate()
                    .map(|(i, k)| Self::read_cell(&row, i, *k))
                    .collect(),
            );
        }

        let has_more = rows.len() > page_size;
        rows.truncate(page_size);

        Ok(QueryResult {
            columns,
            rows,
            has_more,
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
        let body = sql.trim().trim_end_matches(';').trim_end();

        // Errore "nostro": la connessione non c'entra, non va avvelenata.
        if !is_select(body) {
            return Err(DbError::Query(
                "Per ora sono supportate solo query SELECT / WITH \
                 (la paginazione non è applicabile a DML, DDL o PL/SQL)"
                    .into(),
            ));
        }

        let result = self.run(&paginate(body), offset, page_size);
        if result.is_err() {
            self.poisoned = true;
        }
        result
    }

    fn is_alive(&mut self) -> bool {
        !self.poisoned
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(q.contains("-- fine\n)"), "la ')' deve stare su una riga nuova: {q}");
        assert!(q.ends_with("OFFSET :1 ROWS FETCH NEXT :2 ROWS ONLY"));
    }
}
