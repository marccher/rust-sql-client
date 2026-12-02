use crate::db::pool::ConnectionPool;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const ACQUIRE_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_ROWS: usize = 50_000;

#[derive(Clone, Debug)]
pub struct Column {
    pub name: String,
    pub data_type: String,
}

#[derive(Default)]
enum Load<T> {
    #[default]
    NotLoaded,
    Loading,
    Ready(Arc<T>),
    Failed(String),
}

/// Stato di un caricamento, come lo vede la UI.
pub enum Loaded<T> {
    Loading,
    Ready(Arc<T>),
    Failed(String),
}

impl<T> Load<T> {
    fn view(&self) -> Option<Loaded<T>> {
        match self {
            Load::NotLoaded => None,
            Load::Loading => Some(Loaded::Loading),
            Load::Ready(v) => Some(Loaded::Ready(Arc::clone(v))),
            Load::Failed(e) => Some(Loaded::Failed(e.clone())),
        }
    }

    fn is_failed(&self) -> bool {
        matches!(self, Load::Failed(_))
    }
}

#[derive(Default)]
struct State {
    tables: Load<Vec<String>>,
    owners: HashMap<String, Load<Vec<String>>>,
    columns: HashMap<String, Load<Vec<Column>>>,
    /// Oggetti per tipo (TABLE, VIEW, FUNCTION...) per il navigatore.
    objects: HashMap<String, Load<Vec<String>>>,
    /// Righe per tabella secondo le statistiche (USER_TABLES.NUM_ROWS).
    row_counts: Load<HashMap<String, i64>>,
}

/// Metadati del database caricati in background alla prima richiesta e tenuti
/// in cache: servono all'autocompletamento e al navigatore ad albero.
pub struct Schema {
    pool: Arc<ConnectionPool>,
    state: Arc<Mutex<State>>,
}

/// Solo identificatori semplici: finiscono dentro SQL come letterali.
fn safe_ident(s: &str) -> Option<String> {
    let u = s.to_uppercase();
    let ok = !u.is_empty()
        && u.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '$' | '#'));
    ok.then_some(u)
}

fn first_column(rows: Vec<Vec<String>>) -> Vec<String> {
    rows.into_iter().filter_map(|r| r.into_iter().next()).collect()
}

impl Schema {
    pub fn new(pool: Arc<ConnectionPool>) -> Self {
        Self {
            pool,
            state: Arc::default(),
        }
    }

    pub fn pool(&self) -> &Arc<ConnectionPool> {
        &self.pool
    }

    /// Dopo un DDL (o su richiesta) la cache non è più affidabile.
    pub fn clear(&self) {
        *self.state.lock().unwrap() = State::default();
    }

    /// Riprova ciò che era fallito (richiesta esplicita dell'utente).
    pub fn retry_failed(&self) {
        let mut st = self.state.lock().unwrap();
        if st.tables.is_failed() {
            st.tables = Load::NotLoaded;
        }
        st.owners.retain(|_, v| !v.is_failed());
        st.columns.retain(|_, v| !v.is_failed());
        st.objects.retain(|_, v| !v.is_failed());
        if st.row_counts.is_failed() {
            st.row_counts = Load::NotLoaded;
        }
    }

    fn spawn(
        &self,
        ctx: &egui::Context,
        sql: String,
        done: impl FnOnce(&mut State, Result<Vec<Vec<String>>, String>) + Send + 'static,
    ) {
        let pool = Arc::clone(&self.pool);
        let state = Arc::clone(&self.state);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let res = pool
                .acquire(ACQUIRE_TIMEOUT)
                .and_then(|mut c| c.execute_query(&sql, 0, MAX_ROWS))
                .map(|r| {
                    r.rows
                        .into_iter()
                        .map(|row| row.iter().map(|c| c.to_string()).collect())
                        .collect()
                })
                .map_err(|e| e.to_string());
            done(&mut state.lock().unwrap(), res);
            ctx.request_repaint();
        });
    }

    /// Tabelle e viste dello schema corrente. `None` finché non sono caricate.
    pub fn tables(&self, ctx: &egui::Context) -> Option<Arc<Vec<String>>> {
        {
            let mut st = self.state.lock().unwrap();
            match &st.tables {
                Load::Ready(v) => return Some(Arc::clone(v)),
                Load::Loading | Load::Failed(_) => return None,
                Load::NotLoaded => st.tables = Load::Loading,
            }
        }
        self.spawn(
            ctx,
            "SELECT object_name FROM user_objects \
             WHERE object_type IN ('TABLE', 'VIEW', 'MATERIALIZED VIEW') ORDER BY object_name"
                .into(),
            |st, res| {
                st.tables = match res {
                    Ok(rows) => Load::Ready(Arc::new(first_column(rows))),
                    Err(e) => Load::Failed(e),
                }
            },
        );
        None
    }

    /// Oggetti dello schema corrente di un dato tipo (per il navigatore).
    /// `object_type` è una costante del programma, non input dell'utente.
    pub fn objects(&self, ctx: &egui::Context, object_type: &str) -> Loaded<Vec<String>> {
        {
            let mut st = self.state.lock().unwrap();
            if let Some(v) = st.objects.get(object_type).and_then(Load::view) {
                return v;
            }
            st.objects.insert(object_type.to_string(), Load::Loading);
        }
        let key = object_type.to_string();
        self.spawn(
            ctx,
            format!(
                "SELECT object_name FROM user_objects WHERE object_type = '{}' \
                 AND object_name NOT LIKE 'BIN$%' ORDER BY object_name",
                object_type.replace('\'', "''")
            ),
            move |st, res| {
                let v = match res {
                    Ok(rows) => Load::Ready(Arc::new(first_column(rows))),
                    Err(e) => Load::Failed(e),
                };
                st.objects.insert(key, v);
            },
        );
        Loaded::Loading
    }

    /// Numero di righe delle tabelle dello schema corrente, dalle statistiche del database.
    pub fn row_counts(&self, ctx: &egui::Context) -> Loaded<HashMap<String, i64>> {
        {
            let mut st = self.state.lock().unwrap();
            if let Some(v) = st.row_counts.view() {
                return v;
            }
            st.row_counts = Load::Loading;
        }
        self.spawn(ctx, "SELECT table_name, num_rows FROM user_tables".into(), |st, res| {
            st.row_counts = match res {
                Ok(rows) => Load::Ready(Arc::new(
                    rows.into_iter()
                        .filter_map(|r| Some((r.first()?.clone(), r.get(1)?.trim().parse().ok()?)))
                        .collect(),
                )),
                Err(e) => Load::Failed(e),
            };
        });
        Loaded::Loading
    }

    /// Tabelle di un altro schema (`SCHEMA.` + completamento).
    pub fn owner_tables(&self, ctx: &egui::Context, owner: &str) -> Option<Arc<Vec<String>>> {
        let owner = safe_ident(owner)?;
        {
            let mut st = self.state.lock().unwrap();
            match st.owners.get(&owner) {
                Some(Load::Ready(v)) => return Some(Arc::clone(v)),
                Some(Load::Loading | Load::Failed(_)) => return None,
                _ => {
                    st.owners.insert(owner.clone(), Load::Loading);
                }
            }
        }
        let key = owner.clone();
        self.spawn(
            ctx,
            format!(
                "SELECT object_name FROM all_objects WHERE owner = '{owner}' \
                 AND object_type IN ('TABLE', 'VIEW', 'MATERIALIZED VIEW') ORDER BY object_name"
            ),
            move |st, res| {
                let v = match res {
                    Ok(rows) => Load::Ready(Arc::new(first_column(rows))),
                    Err(e) => Load::Failed(e),
                };
                st.owners.insert(key, v);
            },
        );
        None
    }

    pub fn columns(
        &self,
        ctx: &egui::Context,
        owner: Option<&str>,
        table: &str,
    ) -> Option<Arc<Vec<Column>>> {
        let table = safe_ident(table)?;
        let owner = match owner {
            Some(o) => Some(safe_ident(o)?),
            None => None,
        };
        let key = match &owner {
            Some(o) => format!("{o}.{table}"),
            None => table.clone(),
        };
        {
            let mut st = self.state.lock().unwrap();
            match st.columns.get(&key) {
                Some(Load::Ready(v)) => return Some(Arc::clone(v)),
                Some(Load::Loading | Load::Failed(_)) => return None,
                _ => {
                    st.columns.insert(key.clone(), Load::Loading);
                }
            }
        }
        let owner_filter = owner
            .as_ref()
            .map(|o| format!(" AND owner = '{o}'"))
            .unwrap_or_default();
        // Con più owner per lo stesso nome vince lo schema corrente.
        let sql = format!(
            "SELECT column_name, data_type, owner FROM all_tab_columns \
             WHERE table_name = '{table}'{owner_filter} \
             ORDER BY CASE WHEN owner = SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA') THEN 0 ELSE 1 END, \
             owner, column_id"
        );
        self.spawn(ctx, sql, move |st, res| {
            let v = match res {
                Ok(rows) => {
                    let first_owner = rows.first().and_then(|r| r.get(2)).cloned();
                    Load::Ready(Arc::new(
                        rows.into_iter()
                            .filter(|r| r.get(2) == first_owner.as_ref())
                            .map(|r| Column {
                                name: r[0].clone(),
                                data_type: r[1].clone(),
                            })
                            .collect(),
                    ))
                }
                Err(e) => Load::Failed(e),
            };
            st.columns.insert(key, v);
        });
        None
    }
}
