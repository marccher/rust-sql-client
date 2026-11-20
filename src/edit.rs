//! Modifica diretta dei risultati (stile DBeaver): le modifiche si accumulano
//! in memoria e `build_statements` le traduce in INSERT/UPDATE/DELETE
//! identificando le righe per ROWID.

use crate::db::QueryResult;
use std::collections::{BTreeSet, HashMap};

pub const ROWID_ALIAS: &str = "__ROWID__";

#[derive(Default)]
pub struct Edits {
    /// (riga, colonna) -> nuovo valore; stringa vuota = NULL.
    pub updated: HashMap<(usize, usize), String>,
    pub deleted: BTreeSet<usize>,
    pub inserted: Vec<Vec<String>>,
}

impl Edits {
    pub fn count(&self) -> usize {
        self.updated.len() + self.deleted.len() + self.inserted.len()
    }
}

/// Cella in modifica nella griglia.
pub struct EditCell {
    pub row: usize,
    pub col: usize,
    pub text: String,
    pub focused: bool,
}

/// Stato mutabile della griglia modificabile.
pub struct GridEdit<'a> {
    pub edits: &'a mut Edits,
    pub editing: &'a mut Option<EditCell>,
    /// Cella selezionata (cursore della griglia).
    pub sel: &'a mut Option<(usize, usize)>,
}

/// Modificabilità di una colonna: "READONLY" mai, "NEWONLY" solo nelle righe
/// nuove (marcatori usati dalle sezioni di struttura della tabella).
pub fn col_editable(result: &QueryResult, col: usize, inserted: bool) -> bool {
    match result.col_types.get(col).map(String::as_str) {
        Some("READONLY") => false,
        Some("NEWONLY") => inserted,
        Some(t) => editable_col(t),
        None => true,
    }
}

pub fn current_text(result: &QueryResult, edits: &Edits, row: usize, col: usize) -> String {
    let n_rows = result.rows.len();
    if row >= n_rows {
        return edits.inserted[row - n_rows].get(col).cloned().unwrap_or_default();
    }
    edits
        .updated
        .get(&(row, col))
        .cloned()
        .unwrap_or_else(|| crate::view::cell_text(&result.rows[row][col]))
}

/// BLOB/RAW non si possono riscrivere come testo.
pub fn editable_col(col_type: &str) -> bool {
    let t = col_type.to_uppercase();
    !(t.contains("RAW") || t.contains("BLOB") || t.contains("BFILE"))
}

fn is_ident_part(s: &str) -> bool {
    if let Some(q) = s.strip_prefix('"') {
        return q.len() > 1 && q.ends_with('"') && !q[..q.len() - 1].contains('"');
    }
    !s.is_empty() && s.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '$' | '#'))
}

fn is_qualified_ident(s: &str, allow_star: bool) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    if parts.is_empty() || parts.len() > 3 {
        return false;
    }
    let last = parts.len() - 1;
    parts
        .iter()
        .enumerate()
        .all(|(i, p)| is_ident_part(p) || (allow_star && i == last && *p == "*"))
}

/// Parole a livello zero (fuori da stringhe, identificatori quotati e parentesi).
fn top_words(s: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let (mut depth, mut in_str, mut in_quote) = (0i32, false, false);
    for c in s.chars() {
        if in_str {
            in_str = c != '\'';
            continue;
        }
        if in_quote {
            in_quote = c != '"';
            continue;
        }
        match c {
            '\'' => in_str = true,
            '"' => in_quote = true,
            '(' => depth += 1,
            ')' => depth -= 1,
            c if depth == 0 && (c.is_alphanumeric() || c == '_') => {
                cur.push(c.to_ascii_uppercase());
                continue;
            }
            _ => {}
        }
        if !cur.is_empty() {
            words.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    words
}

/// Se `sql` è un SELECT semplice su una sola tabella (colonne semplici o `*`,
/// niente alias, join, raggruppamenti), restituisce la tabella e la query
/// riscritta con il ROWID in prima colonna.
pub fn rewrite_for_edit(sql: &str) -> Option<(String, String)> {
    let sql = sql.trim().trim_end_matches(';').trim_end();
    if !sql.get(..6)?.eq_ignore_ascii_case("select") || !sql[6..].starts_with(char::is_whitespace) {
        return None;
    }
    let rest = &sql[6..];

    // Posizione della prima parola FROM fuori da stringhe/virgolette/parentesi.
    let bytes = rest.as_bytes();
    let (mut in_str, mut in_quote) = (false, false);
    let mut from_at = None;
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            _ if in_str => in_str = b != b'\'',
            _ if in_quote => in_quote = b != b'"',
            b'\'' => in_str = true,
            b'"' => in_quote = true,
            b'(' => return None, // funzioni/subquery nella lista: non modificabile
            c if c.is_ascii_whitespace()
                && bytes.len() >= i + 6
                && rest[i + 1..i + 5].eq_ignore_ascii_case("from")
                && bytes[i + 5].is_ascii_whitespace() =>
            {
                from_at = Some(i);
                break;
            }
            _ => {}
        }
    }
    let from_at = from_at?;
    let list = rest[..from_at].trim();
    let after = rest[from_at + 6..].trim_start();

    let items: Vec<&str> = list.split(',').map(str::trim).collect();
    if items.iter().any(|i| !is_qualified_ident(i, true)) {
        return None;
    }

    let end = after
        .find(|c: char| c.is_whitespace() || c == ',')
        .unwrap_or(after.len());
    let table = &after[..end];
    if !is_qualified_ident(table, false) {
        return None;
    }
    let tail = after[end..].trim_start();
    if !tail.is_empty() {
        let words = top_words(tail);
        let first = words.first().map(String::as_str);
        if !matches!(first, Some("WHERE" | "ORDER")) {
            return None;
        }
        const BAD: [&str; 9] = [
            "GROUP", "HAVING", "UNION", "MINUS", "INTERSECT", "CONNECT", "JOIN", "FETCH", "FOR",
        ];
        if words.iter().any(|w| BAD.contains(&w.as_str())) {
            return None;
        }
    }

    let new_list = if list == "*" { format!("{table}.*") } else { list.to_string() };
    let rewritten = format!(
        "SELECT ROWID AS \"{ROWID_ALIAS}\", {new_list} FROM {table}{}{tail}",
        if tail.is_empty() { "" } else { " " }
    );
    Some((table.to_string(), rewritten))
}

/// Sposta la prima colonna (il ROWID) in `rowids` e marca il risultato come modificabile.
pub fn extract_rowids(page: &mut QueryResult, table: String) {
    if page.columns.first().map(String::as_str) != Some(ROWID_ALIAS) {
        return;
    }
    page.columns.remove(0);
    if !page.col_types.is_empty() {
        page.col_types.remove(0);
    }
    page.rowids = page
        .rows
        .iter_mut()
        .map(|r| crate::view::cell_text(&r.remove(0)))
        .collect();
    page.source_table = Some(table);
}

fn quote(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn is_ts(s: &str) -> bool {
    let b = s.as_bytes();
    let digits = |r: std::ops::Range<usize>| b.get(r).is_some_and(|x| x.iter().all(u8::is_ascii_digit));
    b.len() >= 10
        && digits(0..4)
        && b[4] == b'-'
        && digits(5..7)
        && b[7] == b'-'
        && digits(8..10)
}

/// Letterale SQL per `value` in base al tipo della colonna.
pub fn literal(value: &str, col_type: &str) -> String {
    if value.is_empty() {
        return "NULL".into();
    }
    let t = col_type.to_uppercase();
    if (t.starts_with("DATE") || t.starts_with("TIMESTAMP")) && is_ts(value) {
        let v = value.trim_end_matches('Z').replacen('T', " ", 1);
        return if v.len() == 10 {
            format!("DATE '{v}'")
        } else {
            format!("TIMESTAMP '{v}'")
        };
    }
    if (t.starts_with("NUMBER") || t.starts_with("FLOAT") || t.starts_with("BINARY_"))
        && value.parse::<f64>().is_ok()
    {
        return value.to_string();
    }
    format!("'{}'", value.replace('\'', "''"))
}

fn col_type(result: &QueryResult, c: usize) -> &str {
    result.col_types.get(c).map_or("", String::as_str)
}

pub fn build_statements(result: &QueryResult, table: &str, edits: &Edits) -> Vec<String> {
    let mut out = Vec::new();

    let mut by_row: std::collections::BTreeMap<usize, Vec<usize>> = Default::default();
    for &(r, c) in edits.updated.keys() {
        if !edits.deleted.contains(&r) {
            by_row.entry(r).or_default().push(c);
        }
    }
    for (r, mut cols) in by_row {
        let Some(rid) = result.rowids.get(r) else { continue };
        cols.sort_unstable();
        let sets: Vec<String> = cols
            .iter()
            .map(|&c| {
                format!(
                    "{} = {}",
                    quote(&result.columns[c]),
                    literal(&edits.updated[&(r, c)], col_type(result, c))
                )
            })
            .collect();
        out.push(format!(
            "UPDATE {table} SET {} WHERE ROWID = '{}'",
            sets.join(", "),
            rid.replace('\'', "''")
        ));
    }

    for &r in &edits.deleted {
        if let Some(rid) = result.rowids.get(r) {
            out.push(format!(
                "DELETE FROM {table} WHERE ROWID = '{}'",
                rid.replace('\'', "''")
            ));
        }
    }

    for row in &edits.inserted {
        let cols: Vec<usize> = (0..row.len()).filter(|&c| !row[c].is_empty()).collect();
        if cols.is_empty() {
            out.push(format!("INSERT INTO {table} VALUES (DEFAULT)"));
            continue;
        }
        let names: Vec<String> = cols.iter().map(|&c| quote(&result.columns[c])).collect();
        let vals: Vec<String> = cols.iter().map(|&c| literal(&row[c], col_type(result, c))).collect();
        out.push(format!(
            "INSERT INTO {table} ({}) VALUES ({})",
            names.join(", "),
            vals.join(", ")
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn riscrittura() {
        let (t, s) = rewrite_for_edit("SELECT * FROM \"EMP\"").unwrap();
        assert_eq!(t, "\"EMP\"");
        assert_eq!(s, "SELECT ROWID AS \"__ROWID__\", \"EMP\".* FROM \"EMP\"");
        let (t, s) = rewrite_for_edit("select a, b from hr.emp where x = 'a from b' order by 1;").unwrap();
        assert_eq!(t, "hr.emp");
        assert!(s.ends_with("FROM hr.emp where x = 'a from b' order by 1"));
        assert!(rewrite_for_edit("SELECT a FROM t JOIN u ON 1=1").is_none());
        assert!(rewrite_for_edit("SELECT a FROM t, u").is_none());
        assert!(rewrite_for_edit("SELECT COUNT(*) FROM t").is_none());
        assert!(rewrite_for_edit("SELECT a x FROM t").is_none());
        assert!(rewrite_for_edit("SELECT a FROM t GROUP BY a").is_none());
        assert!(rewrite_for_edit("SELECT a FROM t t2").is_none());
    }

    #[test]
    fn letterali() {
        assert_eq!(literal("", "VARCHAR2(5)"), "NULL");
        assert_eq!(literal("o'k", "VARCHAR2(5)"), "'o''k'");
        assert_eq!(literal("12.5", "NUMBER"), "12.5");
        assert_eq!(literal("abc", "NUMBER"), "'abc'");
        assert_eq!(
            literal("2024-01-02T10:00:00.000000000", "TIMESTAMP(6)"),
            "TIMESTAMP '2024-01-02 10:00:00.000000000'"
        );
        assert_eq!(literal("2024-01-02", "DATE"), "DATE '2024-01-02'");
    }
}
