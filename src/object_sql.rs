use crate::db::QueryResult;
use crate::tab::Section;

fn quote_ident(name: &str) -> String {
    name.replace('"', "\"\"")
}

fn lit(s: &str) -> String {
    s.replace('\'', "''")
}

/// Tabelle e viste hanno dati da sfogliare, gli altri oggetti solo sorgente/DDL.
pub fn has_data(object_type: &str) -> bool {
    matches!(object_type, "TABLE" | "VIEW" | "MATERIALIZED VIEW")
}

/// Sezioni mostrate nel tab di un oggetto.
pub fn sections(object_type: &str) -> &'static [Section] {
    use Section::*;
    match object_type {
        "TABLE" => &[Data, Columns, Constraints, ForeignKeys, References, Triggers, Indexes, Ddl],
        "VIEW" | "MATERIALIZED VIEW" => &[Data, Columns, Triggers, Ddl],
        _ => &[Ddl],
    }
}

/// SQL delle sezioni tabellari; `None` per Dati e DDL.
pub fn aux_sql(section: Section, name: &str) -> Option<String> {
    Some(match section {
        Section::Columns => columns_sql(name),
        Section::Constraints => constraints_sql(name),
        Section::ForeignKeys => foreign_keys_sql(name),
        Section::References => references_sql(name),
        Section::Triggers => triggers_sql(name),
        Section::Indexes => indexes_sql(name),
        Section::Data | Section::Ddl => return None,
    })
}

const SCHEMA: &str = "SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA')";

fn constraints_sql(name: &str) -> String {
    format!(
        "SELECT c.constraint_name AS \"Nome\", \
         DECODE(c.constraint_type, 'P', 'PRIMARY KEY', 'U', 'UNIQUE', 'C', 'CHECK', \
                'R', 'FOREIGN KEY', 'V', 'CHECK OPTION', 'O', 'READ ONLY', c.constraint_type) AS \"Tipo\", \
         (SELECT LISTAGG(cc.column_name, ', ') WITHIN GROUP (ORDER BY cc.position) \
            FROM all_cons_columns cc \
           WHERE cc.owner = c.owner AND cc.constraint_name = c.constraint_name) AS \"Colonne\", \
         c.status AS \"Stato\", c.validated AS \"Validato\", c.deferrable AS \"Differibile\" \
         FROM all_constraints c \
         WHERE c.owner = {SCHEMA} AND c.table_name = '{}' \
         ORDER BY DECODE(c.constraint_type, 'P', 0, 'U', 1, 'R', 2, 3), c.constraint_name",
        lit(name)
    )
}

fn foreign_keys_sql(name: &str) -> String {
    format!(
        "SELECT c.constraint_name AS \"Nome\", \
         (SELECT LISTAGG(cc.column_name, ', ') WITHIN GROUP (ORDER BY cc.position) \
            FROM all_cons_columns cc \
           WHERE cc.owner = c.owner AND cc.constraint_name = c.constraint_name) AS \"Colonne\", \
         r.owner || '.' || r.table_name AS \"Tabella riferita\", \
         (SELECT LISTAGG(rc.column_name, ', ') WITHIN GROUP (ORDER BY rc.position) \
            FROM all_cons_columns rc \
           WHERE rc.owner = r.owner AND rc.constraint_name = r.constraint_name) AS \"Colonne riferite\", \
         c.delete_rule AS \"On delete\", c.status AS \"Stato\" \
         FROM all_constraints c \
         JOIN all_constraints r ON r.owner = c.r_owner AND r.constraint_name = c.r_constraint_name \
         WHERE c.owner = {SCHEMA} AND c.table_name = '{}' AND c.constraint_type = 'R' \
         ORDER BY c.constraint_name",
        lit(name)
    )
}

fn references_sql(name: &str) -> String {
    format!(
        "SELECT c.owner || '.' || c.table_name AS \"Tabella\", c.constraint_name AS \"Nome\", \
         (SELECT LISTAGG(cc.column_name, ', ') WITHIN GROUP (ORDER BY cc.position) \
            FROM all_cons_columns cc \
           WHERE cc.owner = c.owner AND cc.constraint_name = c.constraint_name) AS \"Colonne\", \
         p.constraint_name AS \"Vincolo riferito\", c.delete_rule AS \"On delete\", c.status AS \"Stato\" \
         FROM all_constraints p \
         JOIN all_constraints c ON c.r_owner = p.owner AND c.r_constraint_name = p.constraint_name \
         WHERE p.owner = {SCHEMA} AND p.table_name = '{}' AND c.constraint_type = 'R' \
         ORDER BY c.owner, c.table_name, c.constraint_name",
        lit(name)
    )
}

fn triggers_sql(name: &str) -> String {
    format!(
        "SELECT trigger_name AS \"Nome\", trigger_type AS \"Tipo\", \
         triggering_event AS \"Evento\", status AS \"Stato\" \
         FROM all_triggers \
         WHERE table_owner = {SCHEMA} AND table_name = '{}' \
         ORDER BY trigger_name",
        lit(name)
    )
}

fn indexes_sql(name: &str) -> String {
    format!(
        "SELECT i.index_name AS \"Nome\", i.index_type AS \"Tipo\", i.uniqueness AS \"Unicità\", \
         (SELECT LISTAGG(ic.column_name || DECODE(ic.descend, 'DESC', ' DESC'), ', ') \
                 WITHIN GROUP (ORDER BY ic.column_position) \
            FROM all_ind_columns ic \
           WHERE ic.index_owner = i.owner AND ic.index_name = i.index_name) AS \"Colonne\", \
         i.status AS \"Stato\" \
         FROM all_indexes i \
         WHERE i.table_owner = {SCHEMA} AND i.table_name = '{}' \
         ORDER BY i.index_name",
        lit(name)
    )
}

pub fn data_sql(name: &str) -> String {
    format!("SELECT * FROM \"{}\"", quote_ident(name))
}

pub fn columns_sql(name: &str) -> String {
    format!(
        "SELECT c.column_id AS \"#\", c.column_name AS \"Colonna\", \
         c.data_type || CASE \
           WHEN c.data_type IN ('VARCHAR2', 'NVARCHAR2', 'CHAR', 'NCHAR') \
             THEN '(' || c.char_length || ')' \
           WHEN c.data_type = 'NUMBER' AND c.data_precision IS NOT NULL \
             THEN '(' || c.data_precision || CASE WHEN c.data_scale > 0 THEN ',' || c.data_scale END || ')' \
         END AS \"Tipo\", \
         c.nullable AS \"Nullable\", m.comments AS \"Commento\" \
         FROM all_tab_columns c \
         LEFT JOIN all_col_comments m \
           ON m.owner = c.owner AND m.table_name = c.table_name AND m.column_name = c.column_name \
         WHERE c.owner = SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA') AND c.table_name = '{}' \
         ORDER BY c.column_id",
        lit(name)
    )
}

/// DDL (tabelle, viste, sequenze) o sorgente (codice PL/SQL).
pub fn ddl_sql(object_type: &str, name: &str) -> String {
    let name = lit(name);
    let source_types = match object_type {
        "PACKAGE" => Some("'PACKAGE', 'PACKAGE BODY'"),
        "TYPE" => Some("'TYPE', 'TYPE BODY'"),
        "FUNCTION" | "PROCEDURE" | "TRIGGER" => Some(match object_type {
            "FUNCTION" => "'FUNCTION'",
            "PROCEDURE" => "'PROCEDURE'",
            _ => "'TRIGGER'",
        }),
        _ => None,
    };
    match source_types {
        Some(types) => format!(
            "SELECT type, text FROM user_source WHERE name = '{name}' \
             AND type IN ({types}) ORDER BY type, line"
        ),
        None => format!(
            "SELECT DBMS_METADATA.GET_DDL('{}', '{name}') AS ddl FROM dual",
            object_type.replace(' ', "_")
        ),
    }
}

/// Imposta la formattazione dei DDL generati da DBMS_METADATA nella sessione.
/// Le foreign key le aggiungiamo a parte (REF_CONSTRAINT), per questo sono
/// escluse dal DDL della tabella.
pub const DDL_SETUP_SQL: &str = "BEGIN \
    DBMS_METADATA.SET_TRANSFORM_PARAM(DBMS_METADATA.SESSION_TRANSFORM, 'SQLTERMINATOR', TRUE); \
    DBMS_METADATA.SET_TRANSFORM_PARAM(DBMS_METADATA.SESSION_TRANSFORM, 'PRETTY', TRUE); \
    DBMS_METADATA.SET_TRANSFORM_PARAM(DBMS_METADATA.SESSION_TRANSFORM, 'REF_CONSTRAINTS', FALSE); \
  END;";

/// Tipi di DDL dipendente da accodare al DDL dell'oggetto (indici, foreign
/// key, trigger, commenti, grant).
pub fn dependent_kinds(object_type: &str) -> &'static [&'static str] {
    match object_type {
        "TABLE" => &["INDEX", "REF_CONSTRAINT", "TRIGGER", "COMMENT", "OBJECT_GRANT"],
        "VIEW" => &["TRIGGER", "COMMENT", "OBJECT_GRANT"],
        "MATERIALIZED VIEW" => &["INDEX", "COMMENT", "OBJECT_GRANT"],
        _ => &[],
    }
}

pub fn dependent_ddl_sql(kind: &str, name: &str) -> String {
    format!(
        "SELECT DBMS_METADATA.GET_DEPENDENT_DDL('{kind}', '{}') AS ddl FROM dual",
        lit(name)
    )
}

/// Ricompone il testo dal risultato di `ddl_sql`.
pub fn ddl_text(result: &QueryResult) -> String {
    let cell = |c: &crate::db::CellValue| match c {
        crate::db::CellValue::Null => String::new(),
        crate::db::CellValue::Text(s) | crate::db::CellValue::Number(s) => s.clone(),
    };
    if result.columns.len() == 2 {
        let mut out = String::new();
        let mut last_type: Option<String> = None;
        for row in &result.rows {
            let ty = cell(&row[0]);
            if last_type.as_deref() != Some(ty.as_str()) {
                if last_type.is_some() {
                    out.push_str("\n/\n\n");
                }
                out.push_str("CREATE OR REPLACE ");
                last_type = Some(ty);
            }
            out.push_str(&cell(&row[1]));
        }
        if last_type.is_some() {
            out.push_str("\n/\n");
        }
        out
    } else {
        result
            .rows
            .first()
            .and_then(|r| r.first())
            .map(|c| cell(c).trim().to_string())
            .unwrap_or_default()
    }
}
