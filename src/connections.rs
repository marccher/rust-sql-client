use crate::db::ConnectionConfig;
use serde::{Deserialize, Serialize};
use rust_i18n::t;
use crate::tree::{Dragged, Folder};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

#[allow(dead_code)]
const KEYCHAIN_SERVICE: &str = "rust-sql-client";

/// Connessione salvata su disco. La password NON sta qui: vedi `Backend`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SavedConnection {
    pub id: u64,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub service_name: String,
    pub username: String,
    /// Colore RGB opzionale per riconoscere la connessione (navigatore ed editor).
    #[serde(default)]
    pub color: Option<[u8; 3]>,
}

impl SavedConnection {
    pub fn egui_color(&self) -> Option<egui::Color32> {
        self.color.map(|[r, g, b]| egui::Color32::from_rgb(r, g, b))
    }

    pub fn config_with(&self, password: String) -> ConnectionConfig {
        ConnectionConfig {
            host: self.host.clone(),
            port: self.port,
            service_name: self.service_name.clone(),
            username: self.username.clone(),
            password,
        }
    }
}

#[derive(Serialize, Deserialize, Default)]
pub struct Store {
    pub next_id: u64,
    pub connections: Vec<SavedConnection>,
    /// Organizzazione in cartelle (per id di connessione).
    #[serde(default)]
    pub root: Folder<u64>,
    /// Stati precedenti agli spostamenti, per annullarli.
    #[serde(skip)]
    pub undo: Vec<Folder<u64>>,
}

fn store_path() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("rust-sql-client").join("connections.json"))
}

impl Store {
    /// Prima esecuzione (file assente): importa le variabili ORA_* se ci sono,
    /// così chi usava il .env non perde la connessione.
    pub fn load() -> Self {
        let mut store = Self::read();
        store.sync();
        store
    }

    fn read() -> Self {
        let path = store_path();
        if let Some(p) = &path
            && let Ok(text) = std::fs::read_to_string(p)
            && let Ok(store) = serde_json::from_str::<Store>(&text)
        {
            return store;
        }
        let mut store = Store {
            next_id: 1,
            ..Default::default()
        };
        if path.is_some_and(|p| !p.exists()) {
            store.import_env();
        }
        store
    }

    fn import_env(&mut self) {
        let Ok(host) = std::env::var("ORA_HOST") else {
            return;
        };
        let conn = SavedConnection {
            id: self.alloc_id(),
            name: format!("{host} (.env)"),
            host,
            port: std::env::var("ORA_PORT")
                .ok()
                .and_then(|p| p.parse().ok())
                .unwrap_or(1521),
            service_name: std::env::var("ORA_SERVICE").unwrap_or_default(),
            username: std::env::var("ORA_USER").unwrap_or_default(),
            color: None,
        };
        if let Ok(pw) = std::env::var("ORA_PASSWORD") {
            let _ = set_password(conn.id, &pw);
        }
        self.connections.push(conn);
        let _ = self.save();
    }

    pub fn alloc_id(&mut self) -> u64 {
        self.next_id = self.next_id.max(1);
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn save(&self) -> Result<(), String> {
        let path = store_path().ok_or_else(|| t!("connections.no_config_dir").to_string())?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(path, json).map_err(|e| e.to_string())
    }

    pub fn get(&self, id: u64) -> Option<&SavedConnection> {
        self.connections.iter().find(|c| c.id == id)
    }

    pub fn upsert(&mut self, conn: SavedConnection) {
        match self.connections.iter_mut().find(|c| c.id == conn.id) {
            Some(existing) => *existing = conn,
            None => self.connections.push(conn),
        }
        self.sync();
    }

    pub fn remove(&mut self, id: u64) {
        self.connections.retain(|c| c.id != id);
        let _ = delete_password(id);
        self.sync();
    }

    /// Allinea l'albero alle connessioni (le nuove vanno in radice, le rimosse spariscono)
    /// e lo ordina in modo crescente.
    fn sync(&mut self) {
        fn prune(f: &mut Folder<u64>, ids: &HashSet<u64>, seen: &mut HashSet<u64>) {
            f.items.retain(|i| ids.contains(i) && seen.insert(*i));
            for s in &mut f.folders {
                prune(s, ids, seen);
            }
        }
        let ids: HashSet<u64> = self.connections.iter().map(|c| c.id).collect();
        let mut seen = HashSet::new();
        prune(&mut self.root, &ids, &mut seen);
        let orphans: Vec<u64> = ids.difference(&seen).copied().collect();
        self.root.items.extend(orphans);
        let names: HashMap<u64, String> = self.connections.iter().map(|c| (c.id, c.name.clone())).collect();
        self.root.sort(&|id| names.get(id).cloned().unwrap_or_default());
    }

    /// Sposta una connessione nella cartella indicata (percorso vuoto = radice).
    pub fn put_in_folder(&mut self, id: u64, path: &[usize]) {
        self.root.items.retain(|i| *i != id);
        if let Some(f) = self.root.at_mut(path) {
            f.items.push(id);
        } else {
            self.root.items.push(id);
        }
        self.sync();
    }

    /// Modifica le cartelle (nuova, rinomina, elimina: le connessioni contenute tornano in radice).
    pub fn edit_folders(&mut self, f: impl FnOnce(&mut Folder<u64>)) {
        f(&mut self.root);
        self.undo.clear();
        self.sync();
        let _ = self.save();
    }

    /// Sposta connessioni o una cartella in un'altra cartella.
    pub fn move_to(&mut self, what: &Dragged, to: &[usize]) {
        let before = self.root.clone();
        let moved = self.root.apply(what, to);
        if moved {
            self.undo.push(before);
            self.sync();
            let _ = self.save();
        }
    }

    pub fn undo(&mut self) {
        if let Some(root) = self.undo.pop() {
            self.root = root;
            self.sync();
            let _ = self.save();
        }
    }
}

/// Dove stanno le password. `File` non fa comparire richieste di sistema;
/// `Keyring` usa il portachiavi del sistema operativo (macOS Keychain,
/// Windows Credential Manager, Linux Secret Service) ed è tenuto pronto
/// ma non attivo.
#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq)]
enum Backend {
    File,
    Keyring,
}

const BACKEND: Backend = Backend::File;

pub fn get_password(id: u64) -> Result<String, String> {
    match BACKEND {
        Backend::File => file_get(id),
        Backend::Keyring => keyring_get(id),
    }
}

pub fn set_password(id: u64, password: &str) -> Result<(), String> {
    match BACKEND {
        Backend::File => file_set(id, password),
        Backend::Keyring => keyring_set(id, password),
    }
}

pub fn delete_password(id: u64) -> Result<(), String> {
    match BACKEND {
        Backend::File => file_delete(id),
        Backend::Keyring => keyring_delete(id),
    }
}

// Password cifrate (AES-256-GCM) in credentials.json, con una chiave casuale
// in credentials.key accanto al file (permessi 0600 su Unix). Come in DBeaver
// protegge da letture casuali o dalla copia del solo file, non da chi ha
// accesso all'intera cartella di configurazione dell'utente.

fn config_dir() -> Result<PathBuf, String> {
    let dir = dirs::config_dir()
        .ok_or_else(|| t!("connections.no_config_dir").to_string())?
        .join("rust-sql-client");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

fn write_private(path: &std::path::Path, data: &[u8]) -> Result<(), String> {
    std::fs::write(path, data).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn load_key() -> Result<[u8; 32], String> {
    let path = config_dir()?.join("credentials.key");
    if let Ok(bytes) = std::fs::read(&path)
        && let Ok(key) = <[u8; 32]>::try_from(bytes.as_slice())
    {
        return Ok(key);
    }
    let mut key = [0u8; 32];
    aes_gcm::aead::rand_core::RngCore::fill_bytes(&mut aes_gcm::aead::OsRng, &mut key);
    write_private(&path, &key)?;
    Ok(key)
}

fn hex_encode(data: &[u8]) -> String {
    data.iter().map(|b| format!("{b:02x}")).collect()
}

fn hex_decode(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

type Credentials = std::collections::BTreeMap<String, String>;

fn read_credentials() -> Credentials {
    config_dir()
        .ok()
        .and_then(|d| std::fs::read_to_string(d.join("credentials.json")).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn write_credentials(creds: &Credentials) -> Result<(), String> {
    let json = serde_json::to_string_pretty(creds).map_err(|e| e.to_string())?;
    write_private(&config_dir()?.join("credentials.json"), json.as_bytes())
}

fn file_get(id: u64) -> Result<String, String> {
    use aes_gcm::aead::{Aead, KeyInit};
    let Some(blob) = read_credentials().remove(&id.to_string()) else {
        return Ok(String::new());
    };
    let data = hex_decode(&blob).filter(|d| d.len() > 12).ok_or_else(|| t!("connections.invalid_credentials").to_string())?;
    let cipher = aes_gcm::Aes256Gcm::new((&load_key()?).into());
    let plain = cipher
        .decrypt(aes_gcm::Nonce::from_slice(&data[..12]), &data[12..])
        .map_err(|_| t!("connections.decrypt_failed").to_string())?;
    String::from_utf8(plain).map_err(|e| e.to_string())
}

fn file_set(id: u64, password: &str) -> Result<(), String> {
    use aes_gcm::aead::{Aead, AeadCore, KeyInit, OsRng};
    let cipher = aes_gcm::Aes256Gcm::new((&load_key()?).into());
    let nonce = aes_gcm::Aes256Gcm::generate_nonce(&mut OsRng);
    let mut data = nonce.to_vec();
    data.extend(
        cipher
            .encrypt(&nonce, password.as_bytes())
            .map_err(|_| t!("connections.encrypt_failed").to_string())?,
    );
    let mut creds = read_credentials();
    creds.insert(id.to_string(), hex_encode(&data));
    write_credentials(&creds)
}

fn file_delete(id: u64) -> Result<(), String> {
    let mut creds = read_credentials();
    if creds.remove(&id.to_string()).is_some() {
        write_credentials(&creds)?;
    }
    Ok(())
}

fn entry(id: u64) -> Result<keyring::Entry, String> {
    keyring::Entry::new(KEYCHAIN_SERVICE, &format!("connection-{id}")).map_err(|e| e.to_string())
}

fn keyring_get(id: u64) -> Result<String, String> {
    match entry(id)?.get_password() {
        Ok(p) => Ok(p),
        Err(keyring::Error::NoEntry) => Ok(String::new()),
        Err(e) => Err(t!("connections.keychain", err = e).to_string()),
    }
}

fn keyring_set(id: u64, password: &str) -> Result<(), String> {
    entry(id)?
        .set_password(password)
        .map_err(|e| t!("connections.keychain", err = e).to_string())
}

fn keyring_delete(id: u64) -> Result<(), String> {
    match entry(id)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(t!("connections.keychain", err = e).to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_backend_round_trip() {
        let home = std::env::temp_dir().join(format!("rsc-test-{}", std::process::id()));
        unsafe { std::env::set_var("HOME", &home) };
        assert_eq!(file_get(7).unwrap(), "");
        file_set(7, "pässword#1").unwrap();
        assert_eq!(file_get(7).unwrap(), "pässword#1");
        file_delete(7).unwrap();
        assert_eq!(file_get(7).unwrap(), "");
        let _ = std::fs::remove_dir_all(home);
    }
}
