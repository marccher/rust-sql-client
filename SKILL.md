---
name: rust-sql-client
description: Base di conoscenza del client SQL in stile DBeaver per Oracle (Rust, egui/eframe). Usala quando lavori su questo progetto: architettura, funzionalità, driver Oracle vendorizzato, i18n, convenzioni e limiti noti.
---

# Rust SQL Client (egui) — base di conoscenza del progetto

Client SQL leggero in stile DBeaver per Oracle, scritto in Rust con `egui`/`eframe`.
Obiettivo: poca memoria (release ≈ 100–120 MB con wgpu), caricamento dei dati più veloce di DBeaver e comportamento/aspetto come DBeaver.
Lingua dell'interfaccia e delle risposte: italiano.

## Comandi

```
cargo build --release          # sempre release: la debug usa ~550 MB
cargo run --release
cargo test --release           # 43 test (sql_split, completion, credenziali, edit, schema_edit, timestamp, export, tree, pool, sdo, editor_tools, find_bar)
```

- Non testare mai contro DB reali senza che l'utente lo sappia: i login falliti possono bloccare l'account.
- Per provare l'avvio senza toccare la config reale: `HOME=/tmp/x ./target/release/rust_sql_client`.
- Su macOS `sed -i` richiede `''`. Non usare `pkill`: usare `kill <PID>`.

## Struttura (`src/`)

| File | Ruolo |
|---|---|
| `main.rs` | Entry point, lancia eframe |
| `app.rs` | Orchestrazione: layout, tab, sessioni, esecuzione query, caricamenti ausiliari, salvataggio workspace |
| `tab.rs` | `QueryTab`, `TabKind` (Query/Object), `Section`, `ValueViewer`, `SchemaState`, `PAGE_SIZE = 200` |
| `edit.rs` | Modifica dei risultati: `Edits`, `EditCell`, `GridEdit`, `rewrite_for_edit` (SELECT → SELECT con ROWID), `build_statements` (INSERT/UPDATE/DELETE), letterali SQL |
| `export.rs` | Esportazione CSV/xlsx a pagine (1000 righe) in streaming, con `Job` (progresso, annulla) |
| `schema_edit.rs` | Modifica della struttura tabella (colonne, vincoli, FK, indici, trigger) → DDL |
| `view.rs` | Temi (DBeaver chiaro/scuro), griglia (stile DBeaver, editing, tastiera), vista Record, finestra valore cella (modificabile) |
| `navigator.rs` | Albero a sinistra: connessione → schema → categorie → oggetti (caricati in modo lazy) |
| `conn_dialog.rs` | Finestra modale "Connessioni" con il solo modulo della connessione in modifica o nuova (si apre dal navigatore: nessun elenco né bottone "Nuova"); test/salva/elimina (chiede conferma nella finestra; i tab aperti sulla connessione restano senza connessione, `apply_dialog_events`; dopo l.eliminazione si chiude), bottone Chiudi |
| `connections.rs` | Persistenza connessioni + password (vedi sotto) |
| `about.rs` | Popup "Informazioni" (versione e link al repository) |
| `find_bar.rs` | Barra di ricerca/sostituzione riutilizzabile (editor, finestra valore, DDL) |
| `locales/{it,en,fr}.yml` | Traduzioni `rust-i18n`, un file per lingua con le stesse chiavi |
| `tree.rs` | `Folder<T>` generica (cartelle annidate per indici, spostamento, ordinamento crescente) usata da query e connessioni |
| `snippets.rs` | Repertorio query ad albero (`snippets.json`), query Admin Oracle di default, dialog di modifica |
| `workspace.rs` | Salva/ripristina tab di query, tab attivo, tema (`workspace.json`) |
| `schema.rs` | Cache metadati (tabelle, colonne, oggetti) per completamento e navigatore |
| `completion.rs` / `completion_ui.rs` | Analisi del contesto e popup di autocompletamento |
| `object_sql.rs` | SQL per dati, colonne, vincoli, FK, riferimenti, trigger, indici, DDL/sorgente |
| `sql_split.rs` | Separazione degli statement, rilevamento PL/SQL |
| `db/` | Trait `DbConnection` (execute_query, set_autocommit, commit, rollback, interrupter), `QueryResult`, pool (`pool.rs`), driver Oracle (`oracle.rs`), conversione SDO_GEOMETRY → WKT (`sdo.rs`) |
| `scripts/package.sh` | Crea l'installer per il sistema corrente con `cargo-packager` (macOS: `.app` firmata ad-hoc + `.dmg`; Linux: `.deb`; Windows: NSIS da Git Bash). Usato anche da `.github/workflows/release.yml` (tag `v*`); configurazione in `[package.metadata.packager]` di `Cargo.toml` |
| `vendor/oracledb/` | Copia locale e modificata del driver Oracle thin (vedi sotto) |

## Funzionalità implementate

- **Editor multi-statement**: Cmd/Ctrl+Invio esegue lo statement sotto il cursore o la selezione. Statement separati da `;` o riga vuota; i blocchi PL/SQL finiscono con una riga `/`. **Script**: bottone **▶▶ Script** / Alt+X esegue in ordine tutti gli statement della selezione (o dell'intero editor); anche Cmd/Ctrl+Invio con una selezione di più statement. `sql_split::statements` li separa; `Action::Script` mette i primi in `QueryTab::script` e l'ultimo in `executed_sql`: il thread di `start_query` esegue prima lo script (si ferma al primo errore: `app.script_error` indica quale) e mostra il risultato dell'ultimo. Senza transazione manuale ogni statement fa autocommit.
- **Repertorio query** (`snippets.rs`, `navigator::folder_ui`): albero globale in una sezione "Query" del navigatore, sotto "Connessioni" (due sezioni indipendenti, ognuna con titolo cliccabile su tutta la larghezza (`section_title`, disegnato con il painter) con ⏵/⏷ per aprire/chiudere e proprio filtro; altezza regolabile con una maniglia trascinabile, `NavState::split`, stessa tecnica di editor/griglia: `scope_builder` con `max_rect`); cartelle e sottocartelle fanno da categoria, ogni query ha titolo, descrizione e SQL. Doppio click o menu contestuale → inserita nell'editor attivo alla posizione del cursore (o in un nuovo editor se il tab attivo è un oggetto). Nessun nodo radice: cartelle e query di primo livello stanno direttamente nella sezione, con i bottoni 📁/＋ (`plus_button`: "+" disegnato a mano per centrarlo in verticale) nell'intestazione per crearne. Menu contestuale: nuova query/cartella, modifica, rinomina, elimina (senza conferma). **Spostamento**: si trascinano query e cartelle (anche multiple, vedi "Cartelle e drag & drop" in fondo) su una cartella (bordo evidenziato, `dnd_*` di egui con payload `Moving`); durante il trascinamento compare "⤒ Sposta in cima (radice)". Layout del navigatore (sezioni chiuse e altezza) salvato in `workspace.json` (`nav_*`). Il filtro della sezione Query cerca in nome cartella, titolo, descrizione e SQL. Salvato in `snippets.json`; se manca parte con la cartella **Admin** (Tablespace, Sessioni, Lock, Prestazioni: query su `DBA_*`/`V$*`, servono i privilegi). Dialog di modifica: `snippets::Dialog`, un `egui::Modal` (anche la finestra Connessioni lo è: blocca i click sul resto dell'interfaccia).
- **Tab**: si riordinano trascinandoli con il mouse (al rilascio il tab va nella posizione sotto il puntatore, `moved` in `app.rs`). Il bottone **Interrompi** mostra nel testo il tempo trascorso `mm:ss` (`h:mm:ss` oltre l'ora) (inizio salvato in `ui.data` per tab, azzerato quando non è più in esecuzione).
- **Layout**: editor e risultati si dividono l'altezza in proporzione (`QueryTab::editor_frac`, default 2/3 – 1/3), divisione manuale con maniglia trascinabile (non `Panel`): ridimensionando la finestra le proporzioni restano. L'editor sta sempre nello stesso contenitore (`scope_builder` con `id_salt`), quindi lo scroll non si perde all'esecuzione.
- **Risultati**: colonna `#` con il numero di riga, caricamento automatico di altre 200 righe a fine scroll, vista Grid e vista Record (◀ ▶, con l'icona di tipo accanto al nome di ogni colonna come nella griglia), finestra col valore completo (CLOB) aperta da menu tasto destro "Visualizza / modifica valore", Maiusc+Invio, o doppio click su CLOB/testi lunghi/multi-riga (nelle griglie non modificabili anche doppio click su qualsiasi cella).
- **DML/DDL/PL/SQL**: eseguiti senza paginazione; messaggio "N righe interessate" nella barra di stato: la griglia precedente resta visibile (`QueryTab::prev`/`dml_msg`; ordinamento, "Carica altre" e salvataggio usano ancora la SELECT originale; i dati non si aggiornano finché non si rilancia la SELECT). Auto-commit di default, oppure transazione manuale (vedi sotto).
- **Paginazione**: si accoda `OFFSET :1 ROWS FETCH NEXT :2 ROWS ONLY` alla query (non si avvolge in una subquery, per evitare ORA-00918 con colonne duplicate nei join). Si avvolge solo se la query ha già FETCH/OFFSET/FOR.
- **Autocompletamento**: Ctrl+Space o `.`; 10 righe; tabelle dopo FROM/JOIN/UPDATE/INTO, colonne per `alias.`, tabelle per `schema.`.
- **Navigatore**: tabelle, viste, viste materializzate, sequenze, funzioni, procedure, package, trigger, tipi. Filtro, menu contestuale (Nuovo editor SQL, Aggiorna, …; nessun "Disconnetti": la sessione si riapre da sola al click), doppio click apre l'oggetto. Il nome di ogni connessione usa il suo colore (se impostato, vedi "Colore della connessione") altrimenti il colore di testo normale; lo stato è dato solo dal pallino (⏺ attiva, ○ non attiva). Gli errori di connessione usano lo stesso rosso `palette(ui).error` dell'errore sopra l'editor, adattato al tema.
- **Tab oggetto**: tabelle → Dati, Colonne, Vincoli, Foreign keys, Riferimenti, Trigger, Indici, DDL. Viste → Dati, Colonne, Trigger, DDL. Codice PL/SQL → Sorgente. Il DDL di tabelle/viste è completo (indici, FK, trigger, commenti, grant, via `DBMS_METADATA`).
- **Tab di query**: nome = nome della connessione (con `(1)`, `(2)` se più tab sulla stessa); testo SQL, connessione, tab attivo e tema salvati e ripristinati.
- **Barra dei tab**: i controlli a destra (ℹ info, 🌐 lingua, tema) hanno sempre il loro spazio e sono ravvicinati (1 px) per leggersi come gruppo impostazioni; i tab stanno in una `ScrollArea` orizzontale (senza barra) e scorrono da soli fino al tab attivo quando cambia. Menu **⏷** con l'elenco di tutti i tab; niente bottoni "Connessioni…" e "+" (si usa il navigatore). Cliccando un tab questo prende il focus: con il focus **←/→** passano al tab precedente/successivo (il focus segue il tab, via `focus_tab` in temp data). Tab/Maiusc+Tab NON sono gestiti (saltavano 2 tab per via di ×); ogni tab è un **unico widget** disegnato a mano (riquadro, etichetta e **×** dentro lo stesso rettangolo; `ui.interact` separato per la × con `Sense::CLICK`, non focalizzabile), così riempimento, hover e focus coprono tutto il tab.
- **Barra sopra l'editor**: nessuna combo della connessione nel tab (la connessione si sceglie dal navigatore); la barra va a capo (`horizontal_wrapped`) così lo stato/errore di esecuzione non viene tagliato quando si restringe la finestra.
- **Icona finestra**: `icon.png` è incorporata con `include_bytes!` e impostata in `main.rs` con `eframe::icon_data::from_png_bytes` (tutte le piattaforme; se il PNG non si carica si usa l'icona di default). L'icona dell'installer viene da `icon-512.png`, `icon.icns` e `icon.ico` (lista unica `icons` del packager); `build.rs` incorpora `icon.ico` nell'`.exe` Windows (`winresource`) e `main.rs` nasconde la console su Windows.
- **Colore della connessione**: `SavedConnection::color: Option<[u8; 3]>` (`#[serde(default)]`, compatibile con i file esistenti; `egui_color()` lo converte). Nel pannello Connessioni riga "Colore": checkbox (default rosso `215,128,134`), selettore e quadratini di scelta rapida con i colori già usati da altre connessioni (senza doppioni, escluso quello in modifica). Usato da: nome nel navigatore; sfondo dei tab della connessione (`Button::fill`: colore pieno se selezionato, `gamma_multiply(0.5)` altrimenti; senza colore resta lo stile normale); bordo di 4 px intorno all'editor (`egui::Frame` con `inner_margin(0.0)` dentro `CodeEditor`; il `Panel::top` dell'editor usa `Frame::NONE` perché è già dentro il margine del `CentralPanel`).
- **Ordinamento colonne (lato database)**: ogni intestazione della griglia ha a destra un'icona (due triangoli disegnati con `Shape::convex_polygon`, i glifi ▲▼ non sono nel font) che cicla asc → desc → nessuno. `QueryTab::sort: Option<(colonna, crescente)>`; il click lancia `Action::Resort`, che riesegue `executed_sql` e in `start_query` avvolge la query (anche quella riscritta per ROWID) in `SELECT * FROM (...) ORDER BY "COL" ASC|DESC`, quindi ordina tutte le righe e non solo la pagina. `Action::Run` (Esegui) azzera `sort`; `Resort` lo mantiene (anche per il `rerun` dopo un salvataggio). Solo nella griglia dei risultati (`render_results_table(.., sort)`; `None` nelle schede struttura). Limiti: le modifiche non salvate si perdono al riordino; join con colonne omonime danno ORA-00918.
- **Zoom**: lo zoom egui (Cmd/Ctrl + e −) è salvato in `workspace.json` e ripristinato all'avvio.
- **Temi**: chiaro e scuro in stile DBeaver; nel tema chiaro il testo dei widget è quasi nero (`fg_stroke` `#101010`, nero in hover/attivo) invece del grigio 60 di egui, `[NULL]` `#808080`; i bottoni (`widgets.inactive`) hanno sfondo più scuro dello sfondo del pannello e un bordo visibile in entrambi i temi (chiaro: `#d9d9d9`/bordo `#b4b4b4`; scuro: `#55595c`/bordo `#707477`); `apply_theme` imposta gli stessi visuals su entrambi i temi egui (altrimenti all'avvio vale il tema di sistema).

### Esportazione (CSV / Excel)

Menu **⤓ Esporta** nella barra dei risultati (query e sezione Dati dei tab oggetto): CSV o xlsx, selettore file nativo (`rfd`). Esporta **tutte** le righe della query (non solo quelle caricate), rieseguendola a pagine da 1000 (`OFFSET/FETCH`, come la paginazione: senza `ORDER BY` l'ordine tra pagine non è garantito) su una connessione propria del pool, quindi non vede le modifiche non confermate di una transazione manuale. Memoria costante: il CSV è scritto a flusso (RFC 4180, `,`, CRLF, UTF-8 senza BOM; NULL = vuoto); l'xlsx usa `rust_xlsxwriter` con feature `constant_memory` (numeri come numeri, intestazione in grassetto, max 1.048.576 righe e 32.767 caratteri per cella). Progresso e **✖ Annulla** nella barra; in caso di errore/annullamento il file parziale è cancellato. Costo: ~+1 MB di binario.

### Transazione manuale, commit e rollback

- Checkbox **"Transazione manuale"** per tab di query: il tab tiene una connessione dedicata (`QueryTab::tx_conn`, creata al primo uso con `set_autocommit(false)`), bottoni **✔ Commit** / **↩ Rollback** abilitati solo con operazioni pendenti (`dirty` è un contatore: +1 per statement DML, +N per un salvataggio dalla griglia). Con operazioni pendenti il bottone diventa arancione e mostra il numero ("✔ 4 Commit"); dopo commit/rollback torna normale. Commit/Rollback usano `save_pending` (`Ok(false)` = nessun rerun) e **non rieseguono la query** né cancellano la griglia: rieseguire un DML riaprirebbe una nuova operazione pendente.
- Il checkbox si blocca finché ci sono modifiche pendenti. Chiudere il tab con modifiche pendenti chiude la connessione (rollback implicito, senza conferma).
- `OracleConnection::is_alive` è `false` in modalità manuale: la connessione non torna mai nel pool in quello stato. In modalità manuale un errore SQL non scarta la connessione (si perderebbe il lavoro non confermato).
- Il DDL Oracle fa commit implicito e non è annullabile.

### Modifica diretta dei dati (stile DBeaver)

- Modificabili: tab oggetto di tipo TABLE (sezione Dati) e risultati di SELECT semplici su una tabella (colonne semplici o `*`, niente alias/join/GROUP BY/funzioni; `WHERE`/`ORDER BY` ammessi). Viste e query complesse restano in sola lettura.
- Meccanismo: `edit::rewrite_for_edit` riscrive la query in `SELECT ROWID AS "__ROWID__", ...`; il worker prova la versione riscritta e, se fallisce (vista, ecc.), ripiega sulla query originale. `extract_rowids` sposta il ROWID in `QueryResult::rowids` e imposta `source_table`. Con "Carica altre" si riscrive solo se il risultato era già modificabile.
- Le modifiche sono **staged** in `QueryTab::edits` (`Edits`: celle modificate, righe da eliminare, righe nuove) e scritte solo con **💾 Salva** / Cmd+Ctrl+S. Stringa vuota = NULL (Oracle tratta `''` come NULL). Colori: giallo modificata, verde nuova, rosso da eliminare.
- Salvataggio tutto-o-niente (`start_save`): in transazione manuale usa `SAVEPOINT edit_save` + `ROLLBACK TO SAVEPOINT`, altrimenti una transazione dedicata confermata solo se tutto riesce. UPDATE/DELETE devono toccare esattamente 1 riga (altrimenti errore: riga cambiata/cancellata). Dopo il salvataggio la query viene rieseguita (`rerun`). In caso di errore le modifiche restano in staging e i bottoni (Nuova riga, 🗑, 💾) restano attivi: sono disabilitati solo mentre lo stato è `Running`.
- Letterali (`edit::literal`): DATE/TIMESTAMP → `DATE '..'` / `TIMESTAMP '..'`, numeri senza apici se parsabili, testo con apici raddoppiati. BLOB/RAW/BFILE non modificabili. Tipi colonna in `QueryResult::col_types`.
- Tastiera della griglia (`view::handle_grid_keys`, attiva solo se nessun campo di testo ha il focus): frecce, Tab/Maiusc+Tab (conferma la cella e apre la successiva), Invio/F2 o digitare per modificare, Esc annulla, Canc segna/ripristina l'eliminazione della riga, Maiusc+Invio apre la finestra del valore. Scroll verticale con `scroll_to_row`; **scroll orizzontale calcolato a mano** (l'`ScrollArea` verticale interna di `TableBuilder` assorbe i `scroll_to_rect`): si cattura il rect della cella selezionata e si imposta `horizontal_scroll_offset` al frame successivo.
- Finestra del valore (`show_value_viewer`): se la cella è modificabile ha **✔ Applica** / **↩ Ripristina** (applica allo staging, poi si salva dalla griglia); funziona anche per righe nuove e per le schede struttura.

### Modifica della struttura tabella

Solo per tab TABLE, sezioni Colonne, Vincoli, Foreign keys, Indici, Trigger (Riferimenti sola lettura). Stessa griglia, tastiera e barra (Nuova riga, 🗑, 💾, ✖) più l'**anteprima del DDL** da eseguire. `schema_edit::mark_columns` marca le colonne in `col_types` con `READONLY` (mai modificabile) o `NEWONLY` (solo nelle righe nuove); `edit::col_editable` le interpreta.

| Sezione | Modifica | Aggiunta | Eliminazione |
|---|---|---|---|
| Colonne | nome (RENAME), tipo, Nullable Y/N, commento | ADD | DROP COLUMN |
| Vincoli | nome, stato ENABLED/DISABLED | PRIMARY KEY/UNIQUE/CHECK | DROP CONSTRAINT |
| Foreign keys | nome, stato | FOREIGN KEY .. REFERENCES (ON DELETE CASCADE/SET NULL) | DROP CONSTRAINT |
| Indici | nome (RENAME) | CREATE [UNIQUE] INDEX | DROP INDEX |
| Trigger | stato | — | DROP TRIGGER |

Ordine di esecuzione: drop, rename, modify, add. Esecuzione sequenziale che si ferma al primo errore (`start_schema_save`, riporta quante istruzioni sono state eseguite); dopo il salvataggio si azzerano cache schema, aux e DDL. Il valore di default delle colonne non è modificabile (`data_default` è LONG).

### Interruzione delle query

Bottone **⏹ Interrompi** (rosso, testo bianco, `stop_button()`, con il cronometro nel testo) mentre una query gira: occupa lo stesso posto di **▶ Esegui** nei tab di query e di **⟳ Ricarica** nei tab oggetto (non è un bottone aggiuntivo). Di norma il tab torna libero solo quando la query è davvero terminata (per non lasciare connessioni occupate); **eccezione (rete/DB lenti)**: se non c'è ancora un interrupter (thread in attesa di `pool.acquire`/connessione) oppure è il **secondo click** dopo un'interruzione senza risposta, `cancel_query` abbandona il thread (`pending`/`save_pending` = `None`, stato `Error("Query interrotta: il server non ha risposto")`). `cancel`/`cancelled` sono ricreati (`Arc::default()`) a ogni `start_query`/`start_save`, così un thread abbandonato vede il proprio flag già a `true` (non esegue la query se ottiene la connessione dopo) e non interferisce con le esecuzioni successive. `OracleConnection::interrupter()` restituisce una closure che chiama `oracledb::InterruptHandle::interrupt`, che scrive sul socket un **marker di interruzione** (`MARKER_TYPE_INTERRUPT`); il thread in attesa riceve il marker, esegue il reset del protocollo (già presente nel driver) e fallisce con **ORA-01013**. Il server annulla l'istruzione per intero (nessun commit in auto-commit; in transazione manuale restano le modifiche precedenti) e la connessione resta valida (`execute_query` non la marca `poisoned` per ORA-01013 e fa un rollback di sicurezza in auto-commit). Con TLS (`tcps`) non si può scrivere sul socket dall'esterno: si ripiega su `shutdown` del socket. Anche il salvataggio delle modifiche della griglia (`start_save`) è interrompibile (stesso `tab.cancel`/`cancelled`; se la connessione viene chiusa a forza in transazione manuale il tab perde la transazione, come per le query). Se il server non risponde all'interruzione (es. attesa di un lock di riga) la connessione viene chiusa a forza dopo 1 s. Non interrompibili: caricamento colonne/indici/DDL.

### Stile della griglia (copia di DBeaver)

Niente linee di griglia; righe alternate (azzurro `#eaf3fd`/bianco in chiaro), hover e selezione; intestazione bianca con linea grigia sotto (stesso `pal.grid` dei separatori), separatori verticali leggeri e icona di tipo (`123`, `A-Z`, 🕒); colonna `#` con sfondo intestazione; padding 6 px a sinistra e a destra (anche per i numeri allineati a destra); numeri in blu, senza separatore delle migliaia; larghezze colonna calcolate da intestazione + primi 60 valori (70–380 px); `item_spacing` azzerato nella tabella per avere fasce continue; timestamp mostrati come `2025-06-04 12:10:44.000` (`oracle::format_timestamp`). **Piano di esecuzione** (`EXPLAIN PLAN FOR …`, letto con `DBMS_XPLAN.DISPLAY` in `oracle.rs`): è un risultato con la sola colonna `PLAN_TABLE_OUTPUT` (`view::is_plan`); `render_results_table` lo disegna in font **monospace** (altrimenti le colonne `|` non si allineano) e `column_widths` per questa colonna usa fino a 200 caratteri × 8 px (max 1600 px) invece di 60 × 7,5 (max 380 px), per non troncare le righe. Il pannello navigatore è largo 320 px e non va a capo (scroll orizzontale).

## Cartella di configurazione

macOS `~/Library/Application Support/rust-sql-client/`, Windows `%APPDATA%\rust-sql-client\`, Linux `~/.config/rust-sql-client/`:

- `snippets.json` — repertorio query (albero di cartelle)
- `connections.json` — connessioni (senza password, con colore opzionale)
- `credentials.json` + `credentials.key` — password cifrate AES-256-GCM, chiave casuale con permessi 0600 (come DBeaver: protegge da letture casuali, non da chi ha accesso alla cartella)
- `workspace.json` — tab di query, tab attivo, tema, zoom dell'interfaccia (`zoom`, da Cmd/Ctrl + e −; valori fuori da 0.5–4.0 ignorati)


**Password**: `connections.rs` ha `enum Backend { File, Keyring }` con `const BACKEND = Backend::File`. Il backend Keyring (macOS Keychain / Windows Credential Manager / Linux Secret Service, crate `keyring`) è tenuto pronto ma **disattivato**: su macOS chiedeva la password a ogni avvio. Nessuna migrazione automatica dal Keychain.

## Driver Oracle: `vendor/oracledb` (modificato)

Il crate `oracledb 26.0.0-beta.5` (thin, pure Rust) è copiato in `vendor/oracledb` e usato con `path`. Modifiche fatte:

1. **Verifier 10G (`0x939`) e 11G (`0x1b25`)** in `src/messages/auth.rs` (`generate_verifier_legacy`). Prima il driver gestiva solo il 12c (`0x4815`) e dava ORA-01017 con password giuste.
   - 10G: chiave = hash DES di utente+password maiuscoli (verificato con SCOTT/TIGER → `F894844C34402B67`), AES-128.
   - 11G: chiave = SHA-1(password+salt)+4 zeri, AES-192.
   - In entrambi i casi la chiave combinata si deriva con PBKDF2-HMAC-SHA512 da `hex(client[..n] ‖ server[..n])`, salt `AUTH_PBKDF2_CSK_SALT`, iterazioni `AUTH_PBKDF2_SDER_COUNT` (n = 16 per 10G, 24 per 11G). Il flag del verifier arriva nel campo `flags` di `AUTH_VFR_DATA`.
   - Il 10G è stato verificato contro un server reale; l'**11G no**.
   - Tipi di verifier sconosciuti → errore leggibile (via `Message::take_pre_process_error`), non panic.
2. **Native Network Encryption non supportata**: il `todo!()` in `connect.rs` è stato sostituito con un errore. I server con `SQLNET.ENCRYPTION_SERVER=REQUIRED` (o checksum REQUIRED) non sono raggiungibili con questo driver.
3. `OracleConnection::connect` usa `catch_unwind`; il profilo release **non** usa più `panic = "abort"`.
4. **`InterruptHandle`** (`connection/mod.rs`, `transport.rs`, `client/mod.rs`, `conn_impl.rs`, esportato in `lib.rs`): `Connection::interrupt_handle()` restituisce un handle `Send + Sync` con una copia del socket e il pacchetto marker di interruzione già costruito (header a 4 o 6 byte secondo `full_packet_size`). Va richiesto dopo la connessione.

Dipendenze aggiunte al vendor: `des`, `sha1`. La copia locale non riceve aggiornamenti del crate originale.

## Limiti noti e idee future

- Interrompi e caricamenti ausiliari: vedi i limiti nelle rispettive sezioni; l'interruzione non è stata testata su un server reale.
- Modifica dati: nessuna richiesta di conferma se si riesegue la query con modifiche in sospeso (vengono scartate); la vista Record non è modificabile; manca il filtro risultati di DBeaver.
- L'albero mostra solo lo schema dell'utente connesso; il completamento per FROM suggerisce solo tabelle dello schema corrente.
- Per i vincoli CHECK non si mostra la condizione (colonna LONG); le query usano `LISTAGG` (Oracle ≥ 11.2).
- Se `Ctrl+Space` non funziona: può essere intercettato dallo switch della tastiera di macOS.
- Per DB che richiedono NNE: serve il crate `oracle` (ODPI-C) con Oracle Instant Client come backend alternativo, oppure TCPS.
- I risultati delle query non sono salvati nel workspace; i tab oggetto non vengono ripristinati.
- Da valutare: virtualizzazione delle liste lunghe nel navigatore, export risultati, migrazione dal Keychain, test live del verifier 11G.

## Note tecniche egui 0.36 / eframe

- `eframe` con feature di default (wgpu): `glow` è stato provato e dava più memoria in uso reale.
- API: `egui::Panel::top/left(...).resizable(true)`; indici del cursore come `CharIndex` (`.into()`); `TextEditState::load/store`; `ui.ctx().copy_text(..)`; `&str` come buffer di sola lettura per `CodeEditor`.
- `TableBuilder` ha una `ScrollArea` verticale interna che scarta i `scroll_target` (anche orizzontali): per scrollare in orizzontale verso una cella usare `horizontal_scroll_offset` sull'`ScrollArea` esterna. `consume_key` va chiamato prima dei widget (es. Tab, altrimenti sposta il focus).
- `TableBuilder` ha `min_scrolled_height` = 200 di default: senza `.min_scrolled_height(0.0)` in uno spazio più basso la tabella viene tagliata, senza scrollbar verticale e senza il caricamento di altre righe.
- Il font di egui non ha tutti i glifi (compaiono quadrati): ▼, ▸, ⇄ non vanno usati; ⏵/⏷/• sì.
- Il "Formatta" dell'intero testo sostituisce `tab.sql` di colpo: prima si aggiunge un punto di undo con `TextEditState::undoer().add_undo(..)` (id del TextEdit = `editor_<tab.id>`), altrimenti Cmd+Z non lo annulla.
- Il riordino dei tab disegna cursore `Grabbing`, barra di inserimento e un'etichetta "fantasma" (`Order::Tooltip`) durante il trascinamento.
- Le label selezionabili catturano il doppio click: usare `.selectable(false)` nelle celle. egui mostra un tooltip automatico sul testo troncato.
- `egui_extras` `row.col` restituisce `(Rect, Response)`; serve `sense(Sense::click())` per i click per cella.
- `egui_code_editor` non supporta le keyword in grassetto come DBeaver.
- Le azioni UI si raccolgono nei closure e si applicano dopo (i campi di `self` sono già presi in prestito dalla UI).
- Il pool di connessioni è lazy: la connessione parte al primo `acquire`.

## Cronologia delle decisioni principali

1. Memoria: la build debug usava ~550 MB, la release ~120 MB; si è confermato wgpu.
2. `.gitignore`: `/target`, `.idea/`, `.vscode/`, `.DS_Store`.
3. UI → stile DBeaver (chiaro/scuro, griglia, record, CLOB, autocompletamento, DML/DDL).
4. Gestione connessioni con finestre, albero schema, tab oggetto; password prima nel Keychain, poi su file cifrato.
5. Problema di login su un DB: causa = verifier 10G non supportato dal driver → vendor + patch (prima tentativo con chiave DES pura fallito: serviva la derivazione PBKDF2, scoperta confrontando con `go-ora`, che si connetteva con la stessa password).
6. Crash all'avvio di un test di connessione: panic del driver (verifier non gestito / NNE) → errori leggibili e `catch_unwind`.
7. Transazione manuale + commit/rollback; modifica diretta dei risultati (ROWID, staging, salvataggio atomico); tastiera della griglia come DBeaver.
8. Stile della griglia riallineato a DBeaver tramite confronto di screenshot (righe alternate, intestazione, padding, timestamp, numeri blu).
9. Modifica della struttura tabella (colonne, vincoli, FK, indici, trigger) con anteprima del DDL.
10. Interruzione delle query: primo tentativo con chiusura del socket (perdeva la connessione e la transazione manuale), poi marker di interruzione nel driver (ORA-01013, rollback dell'istruzione, connessione mantenuta).
11. Zoom persistente, contrasto del tema chiaro, barra dei tab con scroll/menu/frecce, bottone Salva riattivato dopo un errore.
12. Esportazione CSV/xlsx in streaming; interruzione con escalation (dopo 1 s chiusura del socket); × attaccata al tab.
13. Icona finestra da `icon.png`; ordinamento per colonna via `ORDER BY` sul database (azzerato a ogni Esegui); colore per connessione (navigatore, tab, bordo editor, scelta rapida); linea sotto l'intestazione della griglia da rossa a grigia.
14. Tab riordinabili con feedback visivo; cronometro nel bottone Interrompi; salvataggio interrompibile, kill dopo 1 s; contatore operazioni sul bottone Commit (senza rerun); DML che non azzera la griglia; divisione editor/griglia 2/3–1/3 proporzionale; `min_scrolled_height(0)` sulle tabelle.
15. Repertorio query ad albero nel navigatore (globale, cartelle annidabili, cartella Admin Oracle di default).
16. Interrompi sempre efficace: abbandono del thread se non c'è interrupter o al secondo click; flag `cancel`/`cancelled` per esecuzione.

17. **Cartelle e drag & drop (Connessioni e Query)**: entrambi gli alberi usano `tree::Folder<T>` (`Store::root` di id connessione, `Snippets::root`) e lo stesso disegno in `navigator.rs` (`tree_content`/`tree_folder`, `Ops`). Cartelle e foglie sono sempre in ordine crescente (senza maiuscole; ordinamento applicato a ogni modifica e al caricamento, quindi gli indici di percorso coincidono con ciò che si vede). Si trascinano sia foglie sia cartelle (payload `Moving`, bersaglio = cartella o "⤒ Sposta in cima (radice)"; non si può spostare una cartella dentro se stessa; un albero non accetta elementi dell'altro). Rilasciare su una foglia equivale a rilasciare nella sua cartella. Selezione multipla di foglie con Cmd/Ctrl+click (`NavState::sel_query/sel_conn`, azzerata a ogni modifica degli alberi): trascinando una foglia selezionata si spostano tutte. Ogni spostamento salva lo stato precedente (`undo`) e il bottone **Annulla** nell'intestazione della sezione lo ripristina; altre modifiche (nuova/rinomina/elimina) azzerano l'undo. Il menu di una cartella di connessioni ha **Nuova connessione…**: `NavAction::NewConnection(percorso)` → `ConnDialog::open_new(cartella)`; al salvataggio `Store::put_in_folder` la mette in quella cartella (il bottone + dell'intestazione usa la radice). Eliminando una cartella di connessioni le connessioni tornano in radice (`Store::sync`). Se una cartella (connessioni o query) non è vuota, `apply_nav_actions` non esegue l'eliminazione ma imposta `NavState::confirm` (modale `confirm_dialog`); alla conferma l'azione torna come `NavAction::Confirmed`. `Folder::count()` conta gli elementi a tutti i livelli. L'editor occupa tutta l'altezza se non c'è risultato sotto. Le intestazioni usano `dnd_header` (`CollapsingState`) perché `CollapsingHeader` non permette il drag.
18. **Filtro tabelle con record**: bottone `#` a destra del filtro delle Connessioni; mostra solo le tabelle con `NUM_ROWS > 1` da `USER_TABLES` (statistiche, `Schema::row_counts`: potrebbero essere non aggiornate).
19. **Geometrie Oracle (SDO_GEOMETRY)**: `oracle::kind_of` classifica `SDO_GEOMETRY`/`OBJECT` come `Kind::Geometry`; `read_cell` (ora con `&mut Row`, serve `take`) legge l'oggetto e `geometry_wkt` ne estrae `SDO_GTYPE`, `SDO_SRID`, `SDO_POINT`, `SDO_ELEM_INFO`, `SDO_ORDINATES`; `sdo::to_wkt` li converte in testo `SRID=n;WKT` (POINT, LINESTRING, POLYGON, multi-geometrie; rettangoli a 2 angoli espansi a 5 vertici). Altri tipi oggetto mostrano `<oggetto NOME>`; se non leggibile `<non leggibile>`. Cella in sola lettura come testo.
20. **Finestra valore**: se il testo è JSON valido (oggetto o array) compare il bottone **{ } Formatta JSON**, che lo riscrive indentato con `serde_json::to_string_pretty` (poi ✔ Applica per salvarlo nello staging).
21. **Revisione driver**: `vendor/oracledb.patch` contiene le differenze tra `vendor/oracledb` e il crate originale; `REVIEW.md` raccoglie la revisione del codice.
22. **Multilingua (it/en/fr/fur/vec)**: `rust-i18n` (`rust_i18n::i18n!("locales", fallback = "en")` in `main.rs`, `use rust_i18n::t;`, nel codice `t!("chiave")`, parametri `%{n}`). Un solo file per lingua con le stesse chiavi (`locales/it.yml`, `en.yml`, `fr.yml`, `fur.yml`, `vec.yml`), chiavi con prefisso del modulo (`app.`, `navigator.`, `conn_dialog.`, ...). Per aggiungere una lingua: nuovo `locales/<codice>.yml` e una voce in `LANGUAGES` (`app.rs`). Menu **🌐 IT/EN/FR** nella barra dei tab, effetto immediato; lingua salvata in `workspace.json` (`lang`), al primo avvio presa dal sistema (`sys-locale`, altrimenti en). Non tradotti: SQL, messaggi del server Oracle, query Admin di default. Il bottone del tema mostra solo l'icona (☀/🌙) con tooltip tradotto.
23. **Suggerimento tastiera**: nelle barre della griglia/schede struttura il testo lungo delle scorciatoie è un `(?)` con tooltip (`app.keys_hint*`). Il ritardo dei tooltip è 0,1 s (`tooltip_delay` in `apply_theme`, default egui 0,5 s).
24. **Ricerca nel testo (componente riutilizzabile `find_bar.rs`)**: usata dall'editor SQL, dalla finestra del valore (CLOB/testi) e dalla sezione DDL. `FindState` (testo, maiuscole/minuscole, barra aperta) + `Caret` (cursore e selezione). Uso: `keys(ui)` (Cmd/Ctrl+F apre, Cmd/Ctrl+G / F3 successivo, con Maiusc precedente), `find.open(testo, selezione)`, `find.bar(ui, testo, &caret, step)` disegna la barra e restituisce le occorrenze (contatore "N di M"), `find.after(ui, &output, &matches, &mut caret)` evidenzia, esegue il salto e aggiorna il caret (restituisce il rettangolo del salto: nella finestra del valore si usa `ui.scroll_to_rect`). `editor_tools::find_all`/`find` fanno la ricerca. **Sostituisci**: `bar(.., can_replace)` mostra la riga "Sostituisci:" con i bottoni Sostituisci (l'occorrenza selezionata, poi passa alla successiva; Invio nel campo) e Sostituisci tutto; `find.apply_replace(&mut testo, &mut caret)` applica la richiesta (la chiama l'host, che aggiunge prima un punto di undo nell'editor). Attiva per l'editor e per la finestra del valore se modificabile, mai per il DDL. Scroll orizzontale dell'editor: la `ScrollArea` interna di `egui_code_editor` scarta i target impostati da fuori ma consuma `scroll_delta`, quindi si salta con `ui.scroll_with_delta` al frame dopo (`find.reveal(ui)`); quello verticale lo gestisce già il crate. Con la finestra del valore aperta l'editor non gestisce le scorciatoie di ricerca. Stato: `QueryTab::find`/`cursor`/`selection` (editor), `ValueViewer::find`/`caret`, `QueryTab::ddl_find`/`ddl_caret`.
25. **Export CSV**: separatore `;` (`csv_line`); `csv_field` mette tra virgolette i campi che contengono `,`, `;`, virgolette, a capo o spazi ai bordi.
26. **Popup Informazioni (`about.rs`)**: il pulsante ℹ apre un `egui::Modal` con icona (`icon-512.png`, texture caricata alla prima apertura), nome, versione (`CARGO_PKG_VERSION`) e link al repository (`CARGO_PKG_REPOSITORY`). La × di chiusura è sovrapposta all'angolo (`ui.put`), si chiude anche con Esc/clic fuori. Il glifo ✕ non è nel font (quadratino): usare **×**. Niente controllo aggiornamenti (valutato con `ureq`, scartato per il peso delle dipendenze TLS).
27. **Vista record**: il tag del tipo (`123`, `ABC`…) ha larghezza fissa pari al più largo (`ui.set_min_width`, non basta `allocate_ui_with_layout`, che riserva solo lo spazio usato), così i nomi dei campi sono allineati.
28. **Commit**: niente trailer `Co-authored-by: Copilot` (l'utente non vuole Copilot tra i contributor; la storia è stata riscritta per rimuoverlo).
