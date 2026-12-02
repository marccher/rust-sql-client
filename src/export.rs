//! Esportazione dei risultati in CSV ed Excel (xlsx). La query viene
//! rieseguita a pagine e scritta subito su file: la memoria resta costante
//! (anche per l'xlsx grazie alla modalità `constant_memory` della libreria).

use crate::db::pool::ConnectionPool;
use crate::db::{CellValue, DbConnection};
use rust_xlsxwriter::{Format, Workbook, Worksheet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

const EXPORT_PAGE: usize = 1000;
const XLSX_MAX_ROWS: usize = 1_048_576;
const XLSX_MAX_CHARS: usize = 32_767;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ExportFormat {
    Csv,
    Xlsx,
}

impl ExportFormat {
    pub fn extension(self) -> &'static str {
        match self {
            ExportFormat::Csv => "csv",
            ExportFormat::Xlsx => "xlsx",
        }
    }
}

pub struct Job {
    pub path: PathBuf,
    pub progress: Arc<AtomicUsize>,
    pub cancel: Arc<AtomicBool>,
    pub rx: std::sync::mpsc::Receiver<Result<usize, String>>,
}

/// Campo CSV (RFC 4180): apici solo se servono.
fn csv_field(s: &str) -> String {
    if s.contains([',', ';', '"', '\n', '\r']) || s.starts_with(' ') || s.ends_with(' ') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

fn csv_line(cells: impl Iterator<Item = String>) -> String {
    let mut line = cells.collect::<Vec<_>>().join(";");
    line.push_str("\r\n");
    line
}

enum Sink {
    Csv(std::io::BufWriter<std::fs::File>),
    Xlsx { wb: Workbook, ws_row: u32 },
}

impl Sink {
    fn open(fmt: ExportFormat, path: &Path) -> Result<Sink, String> {
        match fmt {
            ExportFormat::Csv => {
                let f = std::fs::File::create(path).map_err(|e| e.to_string())?;
                Ok(Sink::Csv(std::io::BufWriter::new(f)))
            }
            ExportFormat::Xlsx => {
                let mut wb = Workbook::new();
                wb.add_worksheet_with_constant_memory()
                    .map_err(|e| e.to_string())?;
                Ok(Sink::Xlsx { wb, ws_row: 0 })
            }
        }
    }

    fn sheet(wb: &mut Workbook) -> Result<&mut Worksheet, String> {
        wb.worksheet_from_index(0).map_err(|e| e.to_string())
    }

    fn header(&mut self, columns: &[String]) -> Result<(), String> {
        match self {
            Sink::Csv(w) => w
                .write_all(csv_line(columns.iter().map(|c| csv_field(c))).as_bytes())
                .map_err(|e| e.to_string()),
            Sink::Xlsx { wb, ws_row } => {
                let bold = Format::new().set_bold();
                let ws = Sink::sheet(wb)?;
                for (c, name) in columns.iter().enumerate() {
                    ws.write_string_with_format(0, c as u16, name, &bold)
                        .map_err(|e| e.to_string())?;
                }
                *ws_row = 1;
                Ok(())
            }
        }
    }

    fn row(&mut self, row: &[CellValue]) -> Result<(), String> {
        match self {
            Sink::Csv(w) => {
                let line = csv_line(row.iter().map(|c| match c {
                    CellValue::Null => String::new(),
                    CellValue::Text(s) | CellValue::Number(s) => csv_field(s),
                }));
                w.write_all(line.as_bytes()).map_err(|e| e.to_string())
            }
            Sink::Xlsx { wb, ws_row } => {
                if *ws_row as usize >= XLSX_MAX_ROWS {
                    return Err(format!(
                        "Excel supporta al massimo {XLSX_MAX_ROWS} righe: usa il formato CSV"
                    ));
                }
                let r = *ws_row;
                let ws = Sink::sheet(wb)?;
                for (c, cell) in row.iter().enumerate() {
                    let c = c as u16;
                    match cell {
                        CellValue::Null => {}
                        CellValue::Number(s) => match s.parse::<f64>() {
                            Ok(n) if n.is_finite() => {
                                ws.write_number(r, c, n).map_err(|e| e.to_string())?;
                            }
                            _ => {
                                ws.write_string(r, c, s).map_err(|e| e.to_string())?;
                            }
                        },
                        CellValue::Text(s) => {
                            let t: String = s.chars().take(XLSX_MAX_CHARS).collect();
                            ws.write_string(r, c, &t).map_err(|e| e.to_string())?;
                        }
                    }
                }
                *ws_row += 1;
                Ok(())
            }
        }
    }

    fn finish(self, path: &Path) -> Result<(), String> {
        match self {
            Sink::Csv(mut w) => w.flush().map_err(|e| e.to_string()),
            Sink::Xlsx { mut wb, .. } => wb.save(path).map_err(|e| e.to_string()),
        }
    }
}

fn run(
    conn: &mut dyn DbConnection,
    sql: &str,
    fmt: ExportFormat,
    path: &Path,
    progress: &AtomicUsize,
    cancel: &AtomicBool,
) -> Result<usize, String> {
    let mut sink = Sink::open(fmt, path)?;
    let mut offset = 0;
    let mut header_done = false;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err("Esportazione annullata".into());
        }
        let page = conn
            .execute_query(sql, offset, EXPORT_PAGE)
            .map_err(|e| e.to_string())?;
        if page.message.is_some() {
            return Err("La query non restituisce righe da esportare".into());
        }
        if !header_done {
            sink.header(&page.columns)?;
            header_done = true;
        }
        for row in &page.rows {
            sink.row(row)?;
        }
        offset += page.rows.len();
        progress.store(offset, Ordering::Relaxed);
        if !page.has_more || page.rows.is_empty() {
            break;
        }
    }
    sink.finish(path)?;
    Ok(offset)
}

/// Avvia l'esportazione in un thread di lavoro con una connessione propria
/// del pool (non vede quindi le modifiche non confermate di una transazione
/// manuale).
pub fn start(
    pool: Arc<ConnectionPool>,
    sql: String,
    fmt: ExportFormat,
    path: PathBuf,
    ctx: egui::Context,
) -> Job {
    let progress = Arc::new(AtomicUsize::new(0));
    let cancel = Arc::new(AtomicBool::new(false));
    let (tx, rx) = std::sync::mpsc::channel();
    let (p, c, file) = (Arc::clone(&progress), Arc::clone(&cancel), path.clone());
    std::thread::spawn(move || {
        let res = pool
            .acquire(Duration::from_secs(10))
            .map_err(|e| e.to_string())
            .and_then(|mut conn| run(&mut *conn, &sql, fmt, &file, &p, &c));
        if res.is_err() {
            let _ = std::fs::remove_file(&file);
        }
        let _ = tx.send(res);
        ctx.request_repaint();
    });
    Job {
        path,
        progress,
        cancel,
        rx,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_quoting() {
        assert_eq!(csv_field("abc"), "abc");
        assert_eq!(csv_field("a,b"), "\"a,b\"");
        assert_eq!(csv_field("di\"cono"), "\"di\"\"cono\"");
        assert_eq!(csv_field("a\nb"), "\"a\nb\"");
    }

    #[test]
    fn xlsx_and_csv_files() {
        let dir = std::env::temp_dir();
        for fmt in [ExportFormat::Csv, ExportFormat::Xlsx] {
            let path = dir.join(format!("export_test.{}", fmt.extension()));
            let mut sink = Sink::open(fmt, &path).unwrap();
            sink.header(&["A".into(), "B".into()]).unwrap();
            sink.row(&[CellValue::Number("1.5".into()), CellValue::Text("x,y".into())]).unwrap();
            sink.row(&[CellValue::Null, CellValue::Text("z".into())]).unwrap();
            sink.finish(&path).unwrap();
            assert!(std::fs::metadata(&path).unwrap().len() > 0);
            std::fs::remove_file(&path).unwrap();
        }
    }

    #[test]
    fn csv_row() {
        let l = csv_line(["x".to_string(), String::new(), csv_field("a;b")].into_iter());
        assert_eq!(l, "x;;\"a;b\"\r\n");
    }
}
