# Analisi del progetto `client-sql-egui`

Progetto desktop scritto in Rust (`egui`/`eframe`) che implementa un client SQL leggero per Oracle in stile DBeaver (~8.380 righe di codice in `src/`).

Verifiche eseguite al momento dell'analisi:
- `cargo check --message-format=short`: esito positivo, nessun warning.
- `cargo test --quiet`: 39 unit test eseguiti, tutti superati (`39 passed; 0 failed`).

---

## Punti di forza

### 1. Architettura del layer DB e concorrenza
- [`src/db/mod.rs`](src/db/mod.rs) definisce il trait `DbConnection` (`execute_query`, `interrupter`, `set_autocommit`, `commit`, `rollback`, `is_alive`), isolando efficacemente il driver database dal resto dell'applicazione.
- [`src/db/pool.rs`](src/db/pool.rs) gestisce il pooling con particolare attenzione alla correttezza concorrenziale:
  - Guard RAII (`PooledConnection`) per il rilascio automatico delle connessioni.
  - Thread di servizio (`pool-reaper`) basato su `Weak<ConnectionPool>`, così da non mantenere in vita il pool artificialmente.
  - Controlli `is_alive()` e chiusura delle connessioni scadute o danneggiate (`drop(dead)` / `drop(expired)`) eseguiti esplicitamente fuori dal `Mutex` per evitare contese sui lock durante l'I/O.

### 2. Gestione pragmatica delle particolarità Oracle
- [`src/db/oracle.rs`](src/db/oracle.rs):
  - Uso del flag `poisoned` per evitare che connessioni in stato di protocollo incerto rientrino nel pool dopo un errore.
  - Classificazione del tipo di colonna effettuata una volta sola dai metadati (`kind_of`) anziché tentare conversioni speculative cella per cella.
  - Paginazione con `OFFSET :1 ROWS FETCH NEXT :2 ROWS ONLY` accodata direttamente quando possibile, evitando di avvolgere la query in una subquery e prevenendo errori `ORA-00918` in presenza di join con colonne omonime.

### 3. Completezza funzionale e riuso del codice
- Editing in griglia tramite `ROWID` ([`src/edit.rs`](src/edit.rs)).
- Costruzione DDL per modifica della struttura delle tabelle ([`src/schema_edit.rs`](src/schema_edit.rs)).
- Esportazione CSV e XLSX in streaming a pagine ([`src/export.rs`](src/export.rs)), sfruttando la feature `constant_memory` di `rust_xlsxwriter`.
- Autocompletamento contestuale ([`src/completion.rs`](src/completion.rs)) e splitter SQL/PL/SQL ([`src/sql_split.rs`](src/sql_split.rs)).
- Struttura ad albero generica `Folder<T>` ([`src/tree.rs`](src/tree.rs)) condivisa tra gestione delle connessioni e repertorio snippet.

### 4. Prestazioni, dimensione del binario e documentazione interna
- [`Cargo.toml`](Cargo.toml) evita feature superflue (es. niente `all_loaders` su `egui_extras`) e abilita `lto = true`, `codegen-units = 1` e `strip = true` per il profilo `release`.
- I commenti nel codice e [`SKILL.md`](SKILL.md) documentano in modo chiaro il *perché* delle scelte architetturali e dei workaround adottati.

---

## Aspetti migliorabili

1. **Dimensione di [`src/app.rs`](src/app.rs) (2.181 righe)**
   - Rappresenta circa un quarto dell'intera codebase; il solo metodo `eframe::App::ui` occupa oltre 700 righe (a partire dalla riga 1267).
   - Suddividerlo in sotto-moduli dedicati (es. barra dei tab, toolbar/pannello editor, orchestrazione worker asincroni e transazioni) migliorerebbe leggibilità e manutenibilità.

2. **Gestione del fork locale `vendor/oracledb`**
   - Pinnare una copia locale patchata in [`Cargo.toml`](Cargo.toml) risolve in modo pratico i bug della versione upstream, ma conviene mantenere tracciato in modo esplicito il diff delle modifiche locali per facilitare futuri aggiornamenti del driver.

3. **Storage delle credenziali in [`src/connections.rs`](src/connections.rs)**
   - Attualmente è attivo `Backend::File` (password cifrate con AES-256-GCM e chiave `credentials.key` con permessi `0o600` su Unix nella stessa directory di configurazione) per evitare popup del portachiavi di sistema.
   - Poiché il supporto a `Backend::Keyring` è già implementato nello stesso file, valutarne l'attivazione opzionale dalle impostazioni sarebbe utile in ottica di distribuzione ad altri utenti.

4. **Piccole pulizie**
   - Rimuovere il blocco commentato residuo in [`src/main.rs`](src/main.rs) (righe 39–42).
   - Rimuovere eventuali file di sistema come `src/.DS_Store` (e valutarne l'esclusione in `.gitignore`).
