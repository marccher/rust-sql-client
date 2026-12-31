use rust_i18n::t;
use crate::schema::Schema;
use crate::sql_split;
use std::collections::BTreeSet;

const MAX_ITEMS: usize = 200;

#[derive(Debug, Clone, PartialEq)]
pub struct TableRef {
    pub schema: Option<String>,
    pub name: String,
    pub alias: Option<String>,
    /// Posizione (in caratteri) del nome della tabella nel testo.
    pub span: (usize, usize),
}

impl TableRef {
    fn label(&self) -> &str {
        self.alias.as_deref().unwrap_or(&self.name)
    }
}

#[derive(Debug, PartialEq)]
pub enum Target {
    /// Dopo FROM / JOIN / UPDATE / INTO: nomi di tabella.
    Tables,
    /// `qualifier.` non risolvibile con alias o tabelle dello statement:
    /// è una tabella o uno schema, si decide con i metadati.
    Qualified(String),
    /// `alias.` o `schema.tabella.`: colonne di quella tabella.
    Columns(TableRef),
    /// Colonne delle tabelle dello statement, tabelle e parole chiave.
    Mixed(Vec<TableRef>),
}

#[derive(Debug)]
pub struct Analysis {
    /// Inizio (in caratteri) della parola sotto il cursore.
    pub word_start: usize,
    pub prefix: String,
    pub target: Target,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Table,
    Column,
    Keyword,
}

pub struct Item {
    pub label: String,
    pub insert: String,
    pub kind: Kind,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Word(String),
    Dot,
    Comma,
    Other,
}

#[derive(Debug, Clone)]
struct T {
    tok: Tok,
    start: usize,
    end: usize,
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$' | '#')
}

fn tokenize(c: &[char], offset: usize) -> Vec<T> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        let start = i;
        let tok = match c[i] {
            '-' if c.get(i + 1) == Some(&'-') => {
                while i < c.len() && c[i] != '\n' {
                    i += 1;
                }
                continue;
            }
            '/' if c.get(i + 1) == Some(&'*') => {
                i += 2;
                while i + 1 < c.len() && !(c[i] == '*' && c[i + 1] == '/') {
                    i += 1;
                }
                i += 2;
                continue;
            }
            '\'' => {
                i += 1;
                while i < c.len() {
                    if c[i] == '\'' {
                        if c.get(i + 1) == Some(&'\'') {
                            i += 1;
                        } else {
                            break;
                        }
                    }
                    i += 1;
                }
                i += 1;
                Tok::Other
            }
            '"' => {
                i += 1;
                let from = i;
                while i < c.len() && c[i] != '"' {
                    i += 1;
                }
                let w: String = c[from..i.min(c.len())].iter().collect();
                i += 1;
                Tok::Word(w)
            }
            '.' => {
                i += 1;
                Tok::Dot
            }
            ',' => {
                i += 1;
                Tok::Comma
            }
            ch if is_word_char(ch) => {
                while i < c.len() && is_word_char(c[i]) {
                    i += 1;
                }
                Tok::Word(c[start..i].iter().collect())
            }
            ch if ch.is_whitespace() => {
                i += 1;
                continue;
            }
            _ => {
                i += 1;
                Tok::Other
            }
        };
        out.push(T {
            tok,
            start: offset + start,
            end: offset + i.min(c.len()),
        });
    }
    out
}

const RESERVED: &[&str] = &[
    "WHERE", "JOIN", "INNER", "LEFT", "RIGHT", "FULL", "CROSS", "OUTER", "ON", "GROUP", "ORDER",
    "HAVING", "UNION", "SET", "VALUES", "SELECT", "USING", "FETCH", "OFFSET", "CONNECT", "START",
    "AND", "OR", "NATURAL", "MINUS", "INTERSECT", "FOR", "FROM", "INTO", "UPDATE", "WHEN",
    "THEN", "ELSE", "END", "LIMIT",
];

fn is_reserved(w: &str) -> bool {
    RESERVED.contains(&w.to_uppercase().as_str())
}

fn word(t: Option<&T>) -> Option<&str> {
    match t.map(|t| &t.tok) {
        Some(Tok::Word(w)) => Some(w),
        _ => None,
    }
}

fn parse_ref(toks: &[T], j: usize) -> Option<(TableRef, usize)> {
    let a = word(toks.get(j))?;
    if is_reserved(a) {
        return None;
    }
    let mut k = j + 1;
    let (mut schema, mut name) = (None, a.to_string());
    let mut span = (toks[j].start, toks[j].end);
    if matches!(toks.get(k).map(|t| &t.tok), Some(Tok::Dot)) {
        // `schema.` ancora incompleto: non è (ancora) una tabella.
        let b = word(toks.get(k + 1))?;
        schema = Some(name);
        name = b.to_string();
        span = (toks[k + 1].start, toks[k + 1].end);
        k += 2;
    }
    if word(toks.get(k)).is_some_and(|w| w.eq_ignore_ascii_case("AS")) {
        k += 1;
    }
    let mut alias = None;
    if let Some(x) = word(toks.get(k))
        && !is_reserved(x)
    {
        alias = Some(x.to_string());
        k += 1;
    }
    Some((TableRef { schema, name, alias, span }, k))
}

fn collect_refs(toks: &[T]) -> Vec<TableRef> {
    let mut refs = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        let kw = word(toks.get(i)).map(str::to_uppercase);
        if matches!(kw.as_deref(), Some("FROM" | "JOIN" | "UPDATE" | "INTO")) {
            let is_from = kw.as_deref() == Some("FROM");
            let mut j = i + 1;
            while let Some((r, next)) = parse_ref(toks, j) {
                refs.push(r);
                j = next;
                if is_from && matches!(toks.get(j).map(|t| &t.tok), Some(Tok::Comma)) {
                    j += 1;
                } else {
                    break;
                }
            }
            i = j.max(i + 1);
        } else {
            i += 1;
        }
    }
    refs
}

/// Tabelle referenziate (FROM / JOIN / UPDATE / INTO) in tutto il testo.
pub fn table_refs(text: &str) -> Vec<TableRef> {
    let chars: Vec<char> = text.chars().collect();
    collect_refs(&tokenize(&chars, 0))
}

/// Posizioni (in caratteri) delle parole uguali a `name`, ignorando maiuscole,
/// commenti e stringhe.
pub fn word_spans(text: &str, name: &str) -> Vec<(usize, usize)> {
    let chars: Vec<char> = text.chars().collect();
    tokenize(&chars, 0)
        .into_iter()
        .filter(|t| matches!(&t.tok, Tok::Word(w) if w.eq_ignore_ascii_case(name)))
        .map(|t| (t.start, t.end))
        .collect()
}

pub fn analyze(text: &str, cursor: usize) -> Analysis {
    let chars: Vec<char> = text.chars().collect();
    let cursor = cursor.min(chars.len());
    let mut word_start = cursor;
    while word_start > 0 && is_word_char(chars[word_start - 1]) {
        word_start -= 1;
    }
    let prefix: String = chars[word_start..cursor].iter().collect();

    let (s, e) = sql_split::statement_range_at(text, cursor).unwrap_or((cursor, cursor));
    let e = e.min(chars.len());
    let toks = tokenize(&chars[s..e], s);
    let refs = collect_refs(&toks);
    let before: Vec<&T> = toks.iter().filter(|t| t.start < word_start).collect();

    let target = 't: {
        let n = before.len();
        if n >= 2
            && before[n - 1].tok == Tok::Dot
            && before[n - 1].end == word_start
            && let Tok::Word(q) = &before[n - 2].tok
        {
            if n >= 4
                && before[n - 3].tok == Tok::Dot
                && let Tok::Word(schema) = &before[n - 4].tok
            {
                break 't Target::Columns(TableRef {
                    schema: Some(schema.clone()),
                    name: q.clone(),
                    alias: None,
                    span: (0, 0),
                });
            }
            let found = refs.iter().find(|r| {
                r.alias.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(q))
                    || (r.alias.is_none() && r.name.eq_ignore_ascii_case(q))
            });
            break 't match found {
                Some(r) => Target::Columns(r.clone()),
                None => Target::Qualified(q.clone()),
            };
        }

        let table_kw = |w: &str| {
            matches!(
                w.to_uppercase().as_str(),
                "FROM" | "JOIN" | "UPDATE" | "INTO" | "TABLE"
            )
        };
        match before.last().map(|t| &t.tok) {
            Some(Tok::Word(w)) if table_kw(w) => break 't Target::Tables,
            Some(Tok::Comma) => {
                let clause = before.iter().rev().find_map(|t| match &t.tok {
                    Tok::Word(w)
                        if matches!(
                            w.to_uppercase().as_str(),
                            "SELECT" | "FROM" | "WHERE" | "ON" | "GROUP" | "ORDER" | "HAVING"
                                | "SET" | "VALUES" | "USING"
                        ) =>
                    {
                        Some(w.to_uppercase())
                    }
                    _ => None,
                });
                if clause.as_deref() == Some("FROM") {
                    break 't Target::Tables;
                }
            }
            _ => {}
        }
        Target::Mixed(refs)
    };

    Analysis {
        word_start,
        prefix,
        target,
    }
}

fn needs_quotes(name: &str) -> bool {
    let mut ch = name.chars();
    !(ch.next().is_some_and(|c| c.is_ascii_uppercase())
        && name
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || matches!(c, '_' | '$' | '#')))
}

/// Candidati per l'analisi data, più un flag "sto ancora caricando metadati".
pub fn candidates(
    a: &Analysis,
    schema: &Schema,
    ctx: &egui::Context,
    keywords: &BTreeSet<&'static str>,
) -> (Vec<Item>, bool) {
    let prefix_up = a.prefix.to_uppercase();
    // Se hai scritto in minuscolo, l'inserimento resta in minuscolo.
    let lower = !a.prefix.is_empty() && !a.prefix.chars().any(char::is_uppercase);
    let matches = |s: &str| s.to_uppercase().starts_with(&prefix_up);
    let ident = |name: &str| {
        if needs_quotes(name) {
            format!("\"{name}\"")
        } else if lower {
            name.to_lowercase()
        } else {
            name.to_string()
        }
    };

    let mut items = Vec::new();
    let mut loading = false;

    let add_tables = |items: &mut Vec<Item>, names: &[String], detail: &str| {
        for n in names.iter().filter(|n| matches(n)) {
            items.push(Item {
                label: n.clone(),
                insert: ident(n),
                kind: Kind::Table,
                detail: detail.into(),
            });
        }
    };

    let add_columns = |items: &mut Vec<Item>, r: &TableRef, with_table: bool, loading: &mut bool| {
        match schema.columns(ctx, r.schema.as_deref(), &r.name) {
            Some(cols) => {
                for c in cols.iter().filter(|c| matches(&c.name)) {
                    let detail = if with_table {
                        format!("{} · {}", r.label(), c.data_type)
                    } else {
                        c.data_type.clone()
                    };
                    items.push(Item {
                        label: c.name.clone(),
                        insert: ident(&c.name),
                        kind: Kind::Column,
                        detail,
                    });
                }
            }
            None => *loading = true,
        }
    };

    match &a.target {
        Target::Tables => match schema.tables(ctx) {
            Some(t) => add_tables(&mut items, &t, &t!("completion.table")),
            None => loading = true,
        },
        Target::Columns(r) => add_columns(&mut items, r, false, &mut loading),
        Target::Qualified(q) => match schema.tables(ctx) {
            Some(t) if t.iter().any(|n| n.eq_ignore_ascii_case(q)) => {
                let r = TableRef {
                    schema: None,
                    name: q.clone(),
                    alias: None,
                    span: (0, 0),
                };
                add_columns(&mut items, &r, false, &mut loading);
            }
            Some(_) => match schema.owner_tables(ctx, q) {
                Some(t) => add_tables(&mut items, &t, q),
                None => loading = true,
            },
            None => loading = true,
        },
        Target::Mixed(refs) => {
            for r in refs {
                add_columns(&mut items, r, refs.len() > 1, &mut loading);
            }
            match schema.tables(ctx) {
                Some(t) => add_tables(&mut items, &t, &t!("completion.table")),
                None => loading = true,
            }
            if !a.prefix.is_empty() {
                for k in keywords.iter().filter(|k| matches(k)) {
                    items.push(Item {
                        label: (*k).to_string(),
                        insert: if lower { k.to_lowercase() } else { (*k).to_string() },
                        kind: Kind::Keyword,
                        detail: String::new(),
                    });
                }
            }
        }
    }

    items.truncate(MAX_ITEMS);
    (items, loading)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at_end(t: &str) -> Analysis {
        analyze(t, t.chars().count())
    }

    #[test]
    fn dopo_from_si_suggeriscono_tabelle() {
        assert_eq!(at_end("select * from ").target, Target::Tables);
        assert_eq!(at_end("select * from em").target, Target::Tables);
        assert_eq!(at_end("select * from em").prefix, "em");
        assert_eq!(at_end("select * from a, ").target, Target::Tables);
        assert_eq!(at_end("select * from a join ").target, Target::Tables);
    }

    #[test]
    fn alias_risolto() {
        let a = at_end("select e. from emp e join dept d on e.id = d.id");
        assert!(matches!(a.target, Target::Columns(ref r) if r.name == "dept"));
        let a2 = analyze("select e. from emp e", 9);
        assert!(matches!(a2.target, Target::Columns(ref r) if r.name == "emp"));
    }

    #[test]
    fn nome_tabella_senza_alias() {
        let a = analyze("select emp. from emp", 11);
        assert!(matches!(a.target, Target::Columns(ref r) if r.name == "emp"));
    }

    #[test]
    fn qualificatore_sconosciuto() {
        let a = analyze("select * from hr.", 17);
        assert_eq!(a.target, Target::Qualified("hr".into()));
    }

    #[test]
    fn colonne_delle_tabelle_dello_statement() {
        let t = "select  from emp e, dept";
        let a = analyze(t, 7);
        match a.target {
            Target::Mixed(refs) => {
                assert_eq!(refs.len(), 2);
                assert_eq!(refs[0].alias.as_deref(), Some("e"));
                assert_eq!(refs[1].name, "dept");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn virgola_nella_select_non_e_tabella() {
        let a = at_end("select a, ");
        assert!(matches!(a.target, Target::Mixed(_)));
    }

    #[test]
    fn schema_e_tabella_qualificati() {
        let a = analyze("select * from hr.emp x where x.a = 1 and hr.emp.", 48);
        assert!(matches!(a.target, Target::Columns(ref r) if r.name == "emp" && r.schema.as_deref() == Some("hr")));
    }

    #[test]
    fn identificatori_da_quotare() {
        assert!(!needs_quotes("EMP_ID"));
        assert!(needs_quotes("emp"));
        assert!(needs_quotes("MY COL"));
    }
}
