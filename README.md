# Rust SQL Client

A lightweight, DBeaver-style SQL client for **Oracle**, written in pure Rust with [`egui`/`eframe`](https://github.com/emilk/egui).

The goals are a small memory footprint (about 100–120 MB in release with wgpu) and a look and feel close to DBeaver. The Oracle driver is a pure-Rust thin driver, so **no Oracle Instant Client is required**.

> Status: early version (`0.1.0`). Tested mainly against Oracle databases using the 10G/12c password verifiers (see [Known limitations](#known-limitations)).

## Features

### Editor
- Multi-statement SQL editor with syntax highlighting. `Cmd/Ctrl+Enter` runs the statement under the cursor or the selection.
- Statements are split on `;` or on an empty line. PL/SQL blocks end with a `/` line.
- Autocompletion (`Ctrl+Space` or `.`): tables after `FROM`/`JOIN`/`UPDATE`/`INTO`, columns after `alias.`, tables after `schema.`.
- Run a whole **script** (or the selected statements) with **▶▶ Script** / `Alt+X`: statements run in order, stopping at the first error; the result of the last one is shown.
- SQL formatter.
- Search and replace (`Cmd/Ctrl+F`, `Cmd/Ctrl+G`/`F3` for next), shared with the cell value viewer and the DDL view (replace is disabled for read-only text).
- Query tabs: drag to reorder, restored on restart, scroll/menu/arrows in the tab bar.
- Interrupt button with an elapsed-time counter.
- The editor takes the full height when there is no result below it.

### Results
- Grid with row numbers, automatic loading of 200 more rows at the end of the scroll, Grid and Record views.
- Server-side column sorting (`ORDER BY` on the database).
- Cell value viewer for long text/CLOB, with JSON formatting and `SDO_GEOMETRY` shown as WKT.
- Export of **all** rows to CSV or Excel (xlsx), streamed.
- DML/DDL/PL/SQL statements show an "N rows affected" message.

### Data editing
- Edit cells, add and delete rows directly in the grid (tables and simple `SELECT`s on a single table).
- Changes are staged (highlighted) and written only on **Save** (`Cmd/Ctrl+S`), all-or-nothing.
- Manual transaction mode with **Commit** / **Rollback**.

### Schema browser
- Connection → schema → categories (tables, views, materialized views, sequences, functions, procedures, packages, triggers, types), loaded lazily, with filter and an "only tables with records" toggle.
- Object tabs: Data, Columns, Constraints, Foreign keys, References, Triggers, Indexes, DDL (source for PL/SQL objects).
- Table structure editing (columns, constraints, FKs, indexes, triggers) with a **DDL preview** before execution.

### Connections and queries
- Nested folders for both connections and saved queries, drag & drop, multi-selection, undo of moves, sorted alphabetically.
- Deleting a non-empty folder asks for confirmation.
- Per-connection colour, delete with confirmation.
- Saved queries repository, including a default set of Oracle admin queries.

### Interface
- Light and dark themes in DBeaver style, persistent zoom (`Cmd/Ctrl` + `+` / `−`).
- About dialog (ℹ in the tab bar) with the version and a link to the repository.
- Multilingual UI: **Italian, English, French, Friulian, Venetian** (system language detected at first start, selectable from the 🌐 menu in the tab bar).

## Requirements

- [Rust](https://rustup.rs/) (edition 2024, a recent stable toolchain).
- Network access to an Oracle database. No client libraries needed.

## Download

Installers for macOS, Windows and Linux are published on the [Releases page](https://github.com/marccher/rust-sql-client/releases).

### macOS: install and first launch

1. Download the `.dmg` from the Releases page and open it.
2. Drag **Rust SQL Client** onto the **Applications** folder shown in the same window.
3. Eject the disk image.
4. Open **Applications**, **right-click** *Rust SQL Client* → **Open** → **Open**.

The app is signed ad hoc but not notarized by Apple (that requires a paid Apple Developer account), so macOS shows *"Apple cannot verify that it is free of malware"* the first time. Step 4 is needed only once. If you double-click instead and the app is blocked, either:

- go to **System Settings → Privacy & Security**, scroll down and click **Open Anyway**, or
- run in a terminal: `xattr -cr "/Applications/Rust SQL Client.app"`

### Windows

Run the `...-setup.exe` installer. If SmartScreen warns about an unknown publisher (the installer is not code-signed), click **More info → Run anyway**.

### Linux

```bash
sudo apt install ./rust-sql-client_<version>_linux-amd64.deb
```

## Build and run

```bash
git clone https://github.com/marccher/rust-sql-client.git
cd rust-sql-client
```

Always use release builds: the debug build uses a lot of memory (~550 MB).

```bash
cargo run --release     # build and start
cargo build --release   # build only
cargo test --release    # run the unit tests
```

### Installer

```bash
cargo install cargo-packager --locked   # once
scripts/package.sh
```

The script builds the installer for the system it runs on and writes it to `dist/`: `rust-sql-client_<version>_macos-<arch>.dmg` on macOS (signed ad hoc), `rust-sql-client_<version>_linux-amd64.deb` on Linux, `rust-sql-client_<version>_windows-x64-setup.exe` (NSIS) on Windows (run it from Git Bash). Name, identifier and icons are configured in `Cargo.toml` (`[package.metadata.packager]`). Release builds for all three systems are produced by the GitHub Action on every `v*` tag.

## Configuration

Settings are stored in:

| OS | Path |
|---|---|
| macOS | `~/Library/Application Support/rust-sql-client/` |
| Windows | `%APPDATA%\rust-sql-client\` |
| Linux | `~/.config/rust-sql-client/` |

| File | Content |
|---|---|
| `connections.json` | Connections (without passwords) |
| `credentials.json` + `credentials.key` | Passwords encrypted with AES-256-GCM (random key, file mode 0600) |
| `snippets.json` | Saved queries (folder tree) |
| `workspace.json` | Open tabs, active tab, theme, zoom, language |

Passwords are protected against casual reading, not against someone who has access to the whole folder (same approach as DBeaver). An OS keyring backend (macOS Keychain, Windows Credential Manager, Secret Service) is implemented in `connections.rs` and can be enabled by changing `BACKEND`.


## Project layout

| Path | Purpose |
|---|---|
| `src/main.rs`, `src/app.rs` | Entry point, main UI orchestration, tab bar, themes |
| `src/tab.rs` | Query/object tab state |
| `src/view.rs` | Themes, data grid, Record view, value viewer |
| `src/navigator.rs` | Connections/queries tree on the left |
| `src/conn_dialog.rs`, `src/connections.rs` | Connection dialog and persistence |
| `src/snippets.rs`, `src/tree.rs` | Saved queries and the generic folder tree |
| `src/find_bar.rs` | Reusable search/replace bar |
| `src/completion*.rs`, `src/sql_split.rs`, `src/object_sql.rs` | Autocompletion, statement splitting, SQL for metadata/DDL |
| `src/schema_edit.rs`, `src/edit.rs` | Table structure and data editing |
| `src/db/` | `DbConnection` trait, connection pool, Oracle driver glue, `SDO_GEOMETRY` → WKT |
| `locales/{it,en,fr,fur,vec}.yml` | Translations (`rust-i18n`, one file per language, identical keys) |
| `vendor/oracledb/` | Local, patched copy of the Oracle thin driver |

### Adding a language

1. Copy `locales/en.yml` to `locales/<code>.yml` and translate the values (keep the keys).
2. Add the `(code, name)` pair to the `LANGUAGES` constant in `src/app.rs`.

## Oracle driver

The pure-Rust [`oracledb`](https://crates.io/crates/oracledb) `26.0.0-beta.5` crate is vendored in `vendor/oracledb` with these changes (diff in `vendor/oracledb.patch`):

- Support for the **10G (`0x939`) and 11G (`0x1b25`) password verifiers** (previously only 12c): without it, valid passwords failed with `ORA-01017`.
- Unsupported Native Network Encryption now returns an error instead of panicking.
- An `InterruptHandle` to cancel running queries.

The vendored copy does not receive upstream updates. See `REVIEW.md` for a code review of the project.

## Known limitations

- **Native Network Encryption** (`SQLNET.ENCRYPTION_SERVER=REQUIRED`) is not supported; use TCPS or another client for those servers.
- The 11G verifier and query interruption have not been verified against a real server.
- The navigator shows only the schema of the connected user.
- `CHECK` constraint conditions are not shown; some metadata queries use `LISTAGG` (Oracle ≥ 11.2).
- Results are not persisted in the workspace; object tabs are not restored.
- If `Ctrl+Space` does nothing on macOS, it may be taken by the input-source shortcut.

## Contributing

Issues and pull requests are welcome. Please run `cargo test --release` before submitting, and never run tests against production databases.

## License

No license has been chosen yet: add a `LICENSE` file before publishing.
