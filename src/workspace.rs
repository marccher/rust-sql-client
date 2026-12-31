use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use rust_i18n::t;

#[derive(Serialize, Deserialize, Clone, PartialEq)]
pub struct SavedTab {
    pub conn: Option<u64>,
    pub sql: String,
}

/// Tab di query aperti e relativo testo, ripristinati all'avvio.
#[derive(Serialize, Deserialize, Default, Clone, PartialEq)]
pub struct Workspace {
    pub tabs: Vec<SavedTab>,
    pub active: usize,
    #[serde(default)]
    pub dark: bool,
    /// Lingua dell'interfaccia ("it", "en"); vuoto = da scegliere dalla lingua di sistema.
    #[serde(default)]
    pub lang: String,
    /// Zoom dell'interfaccia (Cmd/Ctrl + e -); 0 = non salvato.
    #[serde(default)]
    pub zoom: f32,
    /// Layout del navigatore: sezioni chiuse e quota della sezione Query (0 = default).
    #[serde(default)]
    pub nav_query_closed: bool,
    #[serde(default)]
    pub nav_conn_closed: bool,
    #[serde(default)]
    pub nav_split: f32,
}

fn path() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("rust-sql-client").join("workspace.json"))
}

impl Workspace {
    pub fn load() -> Self {
        path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), String> {
        let path = path().ok_or_else(|| t!("workspace.no_config_dir").to_string())?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let json = serde_json::to_string(self).map_err(|e| e.to_string())?;
        // Scrittura in un file temporaneo e rename: un crash a metà non
        // lascia il file troncato.
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, json).map_err(|e| e.to_string())?;
        std::fs::rename(tmp, path).map_err(|e| e.to_string())
    }
}
