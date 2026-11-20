use super::{ConnectionConfig, DbConnection, DbError};
use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

type Factory =
    Box<dyn Fn(&ConnectionConfig) -> Result<Box<dyn DbConnection>, DbError> + Send + Sync>;

struct State {
    /// Connessioni libere, dalla più vecchia (davanti) alla più recente.
    idle: VecDeque<(Box<dyn DbConnection>, Instant)>,
    /// Quante connessioni esistono in totale (libere + in uso).
    created: usize,
}

/// Pool generico: non sa nulla di Oracle, riceve una factory.
///
/// Le connessioni libere da più di `idle_timeout` vengono chiuse da un thread
/// di servizio, anche se l'app resta ferma: è il "si disconnette dopo un
/// timeout" — alla richiesta successiva se ne apre una nuova.
pub struct ConnectionPool {
    config: ConnectionConfig,
    factory: Factory,
    state: Mutex<State>,
    condvar: Condvar,
    max_size: usize,
    idle_timeout: Duration,
}

/// Guard RAII: quando esce di scope la connessione torna nel pool (se sana)
/// oppure viene scartata.
pub struct PooledConnection {
    conn: Option<Box<dyn DbConnection>>,
    pool: Arc<ConnectionPool>,
}

impl std::ops::Deref for PooledConnection {
    type Target = dyn DbConnection;
    fn deref(&self) -> &Self::Target {
        self.conn.as_deref().expect("connessione già rilasciata")
    }
}

impl std::ops::DerefMut for PooledConnection {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.conn.as_deref_mut().expect("connessione già rilasciata")
    }
}

impl Drop for PooledConnection {
    fn drop(&mut self) {
        let Some(mut conn) = self.conn.take() else {
            return;
        };
        let alive = conn.is_alive(); // fuori dal lock: potrebbe fare I/O

        let dead = {
            let mut st = self.pool.state.lock().unwrap();
            if alive {
                st.idle.push_back((conn, Instant::now()));
                None
            } else {
                st.created -= 1;
                Some(conn)
            }
        };
        self.pool.condvar.notify_one();
        drop(dead); // la chiusura del socket avviene fuori dal lock
    }
}

impl ConnectionPool {
    pub fn new(
        config: ConnectionConfig,
        max_size: usize,
        idle_timeout: Duration,
        factory: Factory,
    ) -> Arc<Self> {
        let pool = Arc::new(Self {
            config,
            factory,
            state: Mutex::new(State {
                idle: VecDeque::new(),
                created: 0,
            }),
            condvar: Condvar::new(),
            max_size,
            idle_timeout,
        });

        // Thread di servizio: tiene solo un riferimento debole, quindi non
        // impedisce al pool di essere distrutto.
        let weak = Arc::downgrade(&pool);
        let tick = (idle_timeout / 4).clamp(Duration::from_secs(1), Duration::from_secs(30));
        let _ = std::thread::Builder::new()
            .name("pool-reaper".into())
            .spawn(move || {
                loop {
                    std::thread::sleep(tick);
                    match weak.upgrade() {
                        Some(pool) => pool.reap_idle(),
                        None => break,
                    }
                }
            });

        pool
    }

    /// Chiude le connessioni libere da più di `idle_timeout`.
    pub fn reap_idle(&self) {
        let expired = {
            let mut st = self.state.lock().unwrap();
            let now = Instant::now();
            let mut keep = VecDeque::new();
            let mut expired = Vec::new();
            for (conn, since) in st.idle.drain(..) {
                if now.duration_since(since) >= self.idle_timeout {
                    expired.push(conn);
                } else {
                    keep.push_back((conn, since));
                }
            }
            st.idle = keep;
            st.created -= expired.len();
            expired
        };
        drop(expired); // socket chiusi fuori dal lock
    }

    fn wrap(self: &Arc<Self>, conn: Box<dyn DbConnection>) -> PooledConnection {
        PooledConnection {
            conn: Some(conn),
            pool: Arc::clone(self),
        }
    }

    /// Prende la connessione libera più recente, ne apre una nuova se sotto il
    /// limite, oppure aspetta (fino a `timeout`) che qualcuno ne liberi una.
    pub fn acquire(self: &Arc<Self>, timeout: Duration) -> Result<PooledConnection, DbError> {
        let deadline = Instant::now() + timeout;
        let mut st = self.state.lock().unwrap();

        loop {
            if let Some((conn, _)) = st.idle.pop_back() {
                return Ok(self.wrap(conn));
            }

            if st.created < self.max_size {
                st.created += 1;
                drop(st); // connettersi è lento: mai tenere il lock

                return match (self.factory)(&self.config) {
                    Ok(conn) => Ok(self.wrap(conn)),
                    Err(e) => {
                        // Il posto prenotato va restituito, altrimenti dopo
                        // `max_size` tentativi falliti il pool resterebbe
                        // "pieno" di connessioni che non esistono.
                        self.state.lock().unwrap().created -= 1;
                        self.condvar.notify_one();
                        Err(e)
                    }
                };
            }

            let now = Instant::now();
            if now >= deadline {
                return Err(DbError::Connection(
                    "Timeout in attesa di una connessione libera dal pool".into(),
                ));
            }
            let (guard, _) = self.condvar.wait_timeout(st, deadline - now).unwrap();
            st = guard;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::QueryResult;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Fake {
        alive: bool,
    }

    impl DbConnection for Fake {
        fn execute_query(&mut self, _: &str, _: usize, _: usize) -> Result<QueryResult, DbError> {
            Ok(QueryResult {
                columns: vec![],
                rows: vec![],
                has_more: false,
                message: None,
                ..Default::default()
            })
        }
        fn is_alive(&mut self) -> bool {
            self.alive
        }
    }

    fn cfg() -> ConnectionConfig {
        ConnectionConfig {
            host: String::new(),
            port: 0,
            service_name: String::new(),
            username: String::new(),
            password: String::new(),
        }
    }

    fn pool_with(
        max: usize,
        idle: Duration,
        counter: Arc<AtomicUsize>,
        fail: bool,
    ) -> Arc<ConnectionPool> {
        ConnectionPool::new(
            cfg(),
            max,
            idle,
            Box::new(move |_| {
                counter.fetch_add(1, Ordering::SeqCst);
                if fail {
                    Err(DbError::Connection("giù".into()))
                } else {
                    Ok(Box::new(Fake { alive: true }))
                }
            }),
        )
    }

    #[test]
    fn la_connessione_viene_riusata() {
        let n = Arc::new(AtomicUsize::new(0));
        let pool = pool_with(2, Duration::from_secs(60), n.clone(), false);
        drop(pool.acquire(Duration::from_secs(1)).unwrap());
        drop(pool.acquire(Duration::from_secs(1)).unwrap());
        drop(pool.acquire(Duration::from_secs(1)).unwrap());
        assert_eq!(n.load(Ordering::SeqCst), 1, "doveva aprirne una sola");
    }

    #[test]
    fn la_connessione_non_sana_viene_scartata() {
        let n = Arc::new(AtomicUsize::new(0));
        let n2 = n.clone();
        // Factory che produce connessioni già "morte" (is_alive = false).
        let pool = ConnectionPool::new(
            cfg(),
            2,
            Duration::from_secs(60),
            Box::new(move |_| {
                n2.fetch_add(1, Ordering::SeqCst);
                Ok(Box::new(Fake { alive: false }))
            }),
        );
        drop(pool.acquire(Duration::from_secs(1)).unwrap());
        drop(pool.acquire(Duration::from_secs(1)).unwrap());
        assert_eq!(n.load(Ordering::SeqCst), 2, "la morta non va riusata");
    }

    #[test]
    fn al_limite_scatta_il_timeout() {
        let n = Arc::new(AtomicUsize::new(0));
        let pool = pool_with(1, Duration::from_secs(60), n, false);
        let _tenuta = pool.acquire(Duration::from_secs(1)).unwrap();
        let r = pool.acquire(Duration::from_millis(100));
        assert!(matches!(r, Err(DbError::Connection(_))));
    }

    #[test]
    fn una_connessione_fallita_non_consuma_capacita() {
        let n = Arc::new(AtomicUsize::new(0));
        let pool = pool_with(1, Duration::from_secs(60), n.clone(), true);
        for _ in 0..5 {
            let r = pool.acquire(Duration::from_millis(100));
            // Deve sempre fallire per la factory, MAI per "pool pieno".
            match r {
                Err(DbError::Connection(m)) => assert_eq!(m, "giù"),
                _ => panic!("atteso errore della factory"),
            }
        }
        assert_eq!(n.load(Ordering::SeqCst), 5);
    }

    #[test]
    fn le_connessioni_inattive_vengono_chiuse() {
        let n = Arc::new(AtomicUsize::new(0));
        let pool = pool_with(2, Duration::from_millis(50), n.clone(), false);
        drop(pool.acquire(Duration::from_secs(1)).unwrap());
        std::thread::sleep(Duration::from_millis(80));
        pool.reap_idle();
        drop(pool.acquire(Duration::from_secs(1)).unwrap());
        assert_eq!(n.load(Ordering::SeqCst), 2, "la scaduta doveva essere chiusa");
    }
}
