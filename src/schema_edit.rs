//! Modifica della struttura di una tabella dalle sezioni Colonne, Vincoli,
//! Foreign keys, Indici e Trigger: le modifiche alla griglia diventano DDL.

use crate::db::QueryResult;
use crate::edit::{Edits, current_text};
use crate::tab::Section;

fn q(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Sezioni la cui griglia si può modificare.
pub fn is_editable(section: Section) -> bool {
    matches!(
        section,
        Section::Columns
            | Section::Constraints
            | Section::ForeignKeys
            | Section::Indexes
            | Section::Triggers
    )
}

/// Si possono aggiungere righe (non ai trigger: serve scrivere il corpo).
pub fn insertable(section: Section) -> bool {
    section != Section::Triggers
}

/// Marca le colonne: "READONLY" mai modificabile, "NEWONLY" solo per righe nuove.
pub fn mark_columns(section: Section, result: &mut QueryResult) {
    const R: &str = "READONLY";
    const N: &str = "NEWONLY";
    const E: &str = "VARCHAR2";
    let types: &[&str] = match section {
        Section::Columns => &[R, E, E, E, E],
        Section::Constraints => &[E, N, N, E, R, R],
        Section::ForeignKeys => &[E, N, N, N, N, E],
        Section::Indexes => &[E, R, N, N, R],
        Section::Triggers => &[R, R, R, E],
        _ => &[],
    };
    result.col_types = (0..result.columns.len())
        .map(|i| types.get(i).copied().unwrap_or(R).to_string())
        .collect();
}

fn state_stmt(text: &str, enable: String, disable: String) -> Result<String, String> {
    let t = text.trim().to_uppercase();
    if t.starts_with("ENABLE") {
        Ok(enable)
    } else if t.starts_with("DISABLE") {
        Ok(disable)
    } else {
        Err(format!("Stato non valido «{text}»: usa ENABLED o DISABLED"))
    }
}

/// Traduce le modifiche in istruzioni DDL, nell'ordine di esecuzione.
pub fn build(
    section: Section,
    table: &str,
    result: &QueryResult,
    edits: &Edits,
) -> Result<Vec<String>, String> {
    let t = q(table);
    let n_rows = result.rows.len();
    let cur = |r: usize, c: usize| current_text(result, edits, r, c);
    let orig = |r: usize, c: usize| crate::view::cell_text(&result.rows[r][c]);
    let changed = |r: usize, c: usize| edits.updated.contains_key(&(r, c));

    let mut renames = Vec::new();
    let mut alters = Vec::new();
    let mut drops = Vec::new();
    let mut adds = Vec::new();

    let mut rows: Vec<usize> = edits.updated.keys().map(|k| k.0).collect();
    rows.sort_unstable();
    rows.dedup();
    rows.retain(|r| !edits.deleted.contains(r));

    for &r in &rows {
        match section {
            Section::Columns => {
                let old = orig(r, 1);
                let name = if changed(r, 1) { cur(r, 1) } else { old.clone() };
                if name.trim().is_empty() {
                    return Err("Il nome della colonna non può essere vuoto".into());
                }
                if changed(r, 1) {
                    renames.push(format!("ALTER TABLE {t} RENAME COLUMN {} TO {}", q(&old), q(&name)));
                }
                if changed(r, 2) {
                    alters.push(format!("ALTER TABLE {t} MODIFY ({} {})", q(&name), cur(r, 2).trim()));
                }
                if changed(r, 3) {
                    let nn = match cur(r, 3).trim().to_uppercase().as_str() {
                        "N" | "NO" => "NOT NULL",
                        "Y" | "YES" | "" => "NULL",
                        v => return Err(format!("Nullable non valido «{v}»: usa Y o N")),
                    };
                    alters.push(format!("ALTER TABLE {t} MODIFY ({} {nn})", q(&name)));
                }
                if changed(r, 4) {
                    alters.push(format!(
                        "COMMENT ON COLUMN {t}.{} IS '{}'",
                        q(&name),
                        cur(r, 4).replace('\'', "''")
                    ));
                }
            }
            Section::Constraints | Section::ForeignKeys => {
                let old = orig(r, 0);
                let name = if changed(r, 0) { cur(r, 0) } else { old.clone() };
                if name.trim().is_empty() {
                    return Err("Il nome del vincolo non può essere vuoto".into());
                }
                if changed(r, 0) {
                    renames.push(format!(
                        "ALTER TABLE {t} RENAME CONSTRAINT {} TO {}",
                        q(&old),
                        q(&name)
                    ));
                }
                let state_col = if section == Section::Constraints { 3 } else { 5 };
                if changed(r, state_col) {
                    alters.push(state_stmt(
                        &cur(r, state_col),
                        format!("ALTER TABLE {t} ENABLE CONSTRAINT {}", q(&name)),
                        format!("ALTER TABLE {t} DISABLE CONSTRAINT {}", q(&name)),
                    )?);
                }
            }
            Section::Indexes => {
                if changed(r, 0) {
                    let name = cur(r, 0);
                    if name.trim().is_empty() {
                        return Err("Il nome dell'indice non può essere vuoto".into());
                    }
                    renames.push(format!("ALTER INDEX {} RENAME TO {}", q(&orig(r, 0)), q(&name)));
                }
            }
            Section::Triggers => {
                let name = orig(r, 0);
                if changed(r, 3) {
                    alters.push(state_stmt(
                        &cur(r, 3),
                        format!("ALTER TRIGGER {} ENABLE", q(&name)),
                        format!("ALTER TRIGGER {} DISABLE", q(&name)),
                    )?);
                }
            }
            _ => {}
        }
    }

    for &r in &edits.deleted {
        if r >= n_rows {
            continue;
        }
        drops.push(match section {
            Section::Columns => format!("ALTER TABLE {t} DROP COLUMN {}", q(&orig(r, 1))),
            Section::Constraints | Section::ForeignKeys => {
                format!("ALTER TABLE {t} DROP CONSTRAINT {}", q(&orig(r, 0)))
            }
            Section::Indexes => format!("DROP INDEX {}", q(&orig(r, 0))),
            Section::Triggers => format!("DROP TRIGGER {}", q(&orig(r, 0))),
            _ => continue,
        });
    }

    for i in 0..edits.inserted.len() {
        let r = n_rows + i;
        let v = |c: usize| cur(r, c).trim().to_string();
        let named = |name: String| {
            if name.is_empty() { String::new() } else { format!(" CONSTRAINT {}", q(&name)) }
        };
        match section {
            Section::Columns => {
                if v(1).is_empty() || v(2).is_empty() {
                    return Err("Nuova colonna: nome e tipo sono obbligatori".into());
                }
                let nn = if matches!(v(3).to_uppercase().as_str(), "N" | "NO") { " NOT NULL" } else { "" };
                adds.push(format!("ALTER TABLE {t} ADD ({} {}{nn})", q(&v(1)), v(2)));
                if !v(4).is_empty() {
                    adds.push(format!(
                        "COMMENT ON COLUMN {t}.{} IS '{}'",
                        q(&v(1)),
                        v(4).replace('\'', "''")
                    ));
                }
            }
            Section::Constraints => {
                let ty = v(1).to_uppercase();
                if v(2).is_empty() {
                    return Err("Nuovo vincolo: indica le colonne (o la condizione per CHECK)".into());
                }
                match ty.as_str() {
                    "PRIMARY KEY" | "UNIQUE" | "CHECK" => {
                        adds.push(format!("ALTER TABLE {t} ADD{} {ty} ({})", named(v(0)), v(2)));
                    }
                    _ => return Err("Nuovo vincolo: Tipo deve essere PRIMARY KEY, UNIQUE o CHECK".into()),
                }
            }
            Section::ForeignKeys => {
                if v(1).is_empty() || v(2).is_empty() {
                    return Err("Nuova foreign key: servono colonne e tabella riferita".into());
                }
                let refcols = if v(3).is_empty() { String::new() } else { format!(" ({})", v(3)) };
                let rule = match v(4).to_uppercase().as_str() {
                    "CASCADE" => " ON DELETE CASCADE",
                    "SET NULL" => " ON DELETE SET NULL",
                    _ => "",
                };
                adds.push(format!(
                    "ALTER TABLE {t} ADD{} FOREIGN KEY ({}) REFERENCES {}{refcols}{rule}",
                    named(v(0)),
                    v(1),
                    v(2)
                ));
            }
            Section::Indexes => {
                if v(0).is_empty() || v(3).is_empty() {
                    return Err("Nuovo indice: servono nome e colonne".into());
                }
                let uniq = if v(2).to_uppercase().starts_with("UNIQUE") { "UNIQUE " } else { "" };
                adds.push(format!("CREATE {uniq}INDEX {} ON {t} ({})", q(&v(0)), v(3)));
            }
            _ => {}
        }
    }

    // Prima le rimozioni (liberano nomi e dipendenze), poi rinomine, modifiche, aggiunte.
    let mut out = drops;
    out.extend(renames);
    out.extend(alters);
    out.extend(adds);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::CellValue;

    fn res(rows: Vec<Vec<&str>>, cols: usize) -> QueryResult {
        QueryResult {
            columns: (0..cols).map(|i| format!("c{i}")).collect(),
            rows: rows
                .into_iter()
                .map(|r| r.into_iter().map(|s| CellValue::Text(s.into())).collect())
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn colonne() {
        let r = res(vec![vec!["1", "A", "NUMBER(5)", "Y", ""]], 5);
        let mut e = Edits::default();
        e.updated.insert((0, 1), "B".into());
        e.updated.insert((0, 3), "N".into());
        e.inserted.push(vec!["".into(), "C".into(), "VARCHAR2(10)".into(), "N".into(), "".into()]);
        let s = build(Section::Columns, "T", &r, &e).unwrap();
        assert_eq!(s[0], "ALTER TABLE \"T\" RENAME COLUMN \"A\" TO \"B\"");
        assert_eq!(s[1], "ALTER TABLE \"T\" MODIFY (\"B\" NOT NULL)");
        assert_eq!(s[2], "ALTER TABLE \"T\" ADD (\"C\" VARCHAR2(10) NOT NULL)");
    }

    #[test]
    fn indici() {
        let r = res(vec![vec!["I1", "NORMAL", "UNIQUE", "A", "VALID"]], 5);
        let mut e = Edits::default();
        e.deleted.insert(0);
        e.inserted.push(vec!["I2".into(), "".into(), "UNIQUE".into(), "A, B".into(), "".into()]);
        let s = build(Section::Indexes, "T", &r, &e).unwrap();
        assert_eq!(s[0], "DROP INDEX \"I1\"");
        assert_eq!(s[1], "CREATE UNIQUE INDEX \"I2\" ON \"T\" (A, B)");
    }
}
