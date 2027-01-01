/// Restituisce lo statement che contiene il cursore (indice in caratteri).
/// Gli statement sono separati da `;` (fuori da stringhe e commenti) oppure
/// da una riga vuota, come in DBeaver. Il `;` finale viene tolto: Oracle lo
/// rifiuta (ORA-00933).
pub fn statement_at(text: &str, cursor: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    let ranges = split_ranges(&chars);
    let cursor = cursor.min(chars.len());

    // Il cursore subito dopo il `;` o sulla riga vuota appartiene allo
    // statement precedente più vicino.
    let pick = ranges
        .iter()
        .find(|(s, e)| cursor >= *s && cursor <= *e)
        .or_else(|| ranges.iter().rev().find(|(_, e)| *e <= cursor))
        .or_else(|| ranges.first());

    pick.map(|&(s, e)| clean(&chars[s..e])).unwrap_or_default()
}

/// Intervallo (in caratteri) dello statement che contiene il cursore, se c'è.
pub fn statement_range_at(text: &str, cursor: usize) -> Option<(usize, usize)> {
    let chars: Vec<char> = text.chars().collect();
    split_ranges(&chars)
        .into_iter()
        .find(|(s, e)| cursor >= *s && cursor <= *e)
}

/// Tutti gli statement del testo, già ripuliti (per eseguire uno script).
pub fn statements(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    split_ranges(&chars)
        .into_iter()
        .map(|(s, e)| clean(&chars[s..e]))
        .filter(|s| !s.is_empty())
        .collect()
}

pub fn clean_selection(text: &str) -> String {
    clean(&text.chars().collect::<Vec<_>>())
}

fn clean(chars: &[char]) -> String {
    let s: String = chars.iter().collect();
    let s = s.trim();
    // Nei blocchi PL/SQL il `;` finale fa parte della sintassi.
    if is_plsql(s) {
        s.to_string()
    } else {
        s.trim_end_matches(';').trim().to_string()
    }
}

pub fn first_word(s: &str) -> String {
    leading_words(s, 1).into_iter().next().unwrap_or_default()
}

/// Primo token dopo spazi e commenti iniziali.
fn leading_words(s: &str, n: usize) -> Vec<String> {
    let mut rest = s;
    loop {
        rest = rest.trim_start();
        if let Some(r) = rest.strip_prefix("--") {
            rest = r.split_once('\n').map_or("", |(_, r)| r);
        } else if let Some(r) = rest.strip_prefix("/*") {
            rest = r.split_once("*/").map_or("", |(_, r)| r);
        } else {
            break;
        }
    }
    rest.split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|w| !w.is_empty())
        .take(n)
        .map(|w| w.to_uppercase())
        .collect()
}

/// Blocchi anonimi e oggetti PL/SQL: il `;` interno non separa gli statement.
pub fn is_plsql(s: &str) -> bool {
    let w = leading_words(s, 5);
    let w: Vec<&str> = w.iter().map(String::as_str).collect();
    match w.as_slice() {
        ["BEGIN" | "DECLARE", ..] => true,
        ["CREATE", rest @ ..] => {
            let rest: Vec<&str> = rest
                .iter()
                .copied()
                .filter(|x| !matches!(*x, "OR" | "REPLACE" | "EDITIONABLE" | "NONEDITIONABLE"))
                .collect();
            matches!(
                rest.first(),
                Some(&"PROCEDURE" | &"FUNCTION" | &"TRIGGER" | &"PACKAGE" | &"TYPE")
            )
        }
        _ => false,
    }
}

/// Intervalli [inizio, fine) degli statement non vuoti.
fn split_ranges(c: &[char]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut i = 0;
    let mut has_content = false;

    let flush = |start: usize, end: usize, has: &mut bool, out: &mut Vec<(usize, usize)>| {
        if *has {
            out.push((start, end));
        }
        *has = false;
    };

    while i < c.len() {
        match c[i] {
            '\'' => {
                has_content = true;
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
            }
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
                i += 1;
            }
            ';' => {
                flush(start, i + 1, &mut has_content, &mut out);
                start = i + 1;
            }
            '\n' => {
                // Riga vuota (solo spazi) = separatore.
                let mut j = i + 1;
                while j < c.len() && c[j] != '\n' && c[j].is_whitespace() {
                    j += 1;
                }
                if j < c.len() && c[j] == '\n' {
                    flush(start, i, &mut has_content, &mut out);
                    start = j;
                }
            }
            ch if !ch.is_whitespace() => {
                if !has_content {
                    let head: String = c[i..].iter().take(200).collect();
                    if is_plsql(&head) {
                        // Il blocco finisce alla riga con la sola `/` (o a fine testo).
                        let (end, next) = plsql_end(c, i);
                        out.push((start, end));
                        start = next;
                        i = next;
                        continue;
                    }
                }
                has_content = true;
            }
            _ => {}
        }
        i += 1;
    }
    flush(start, c.len(), &mut has_content, &mut out);
    out
}

/// (fine del blocco, inizio del testo successivo) a partire da `from`.
fn plsql_end(c: &[char], from: usize) -> (usize, usize) {
    let mut line_start = from;
    while line_start < c.len() {
        let line_end = c[line_start..]
            .iter()
            .position(|&x| x == '\n')
            .map_or(c.len(), |p| line_start + p);
        let line: String = c[line_start..line_end].iter().collect();
        if line.trim() == "/" {
            return (line_start, (line_end + 1).min(c.len()));
        }
        line_start = line_end + 1;
    }
    (c.len(), c.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statements_of_script() {
        let t = "select 1 from dual;\nupdate t set a = 'x;y';\nbegin\n  null;\nend;\n/\nselect 2 from dual";
        assert_eq!(
            statements(t),
            ["select 1 from dual", "update t set a = 'x;y'", "begin\n  null;\nend;", "select 2 from dual"]
        );
    }

    #[test]
    fn sceglie_lo_statement_sotto_il_cursore() {
        let t = "select 1 from dual;\nselect 2\nfrom dual;\n";
        assert_eq!(statement_at(t, 3), "select 1 from dual");
        assert_eq!(statement_at(t, 25), "select 2\nfrom dual");
    }

    #[test]
    fn punto_e_virgola_in_stringa_non_separa() {
        let t = "select 'a;b' from dual;";
        assert_eq!(statement_at(t, 5), "select 'a;b' from dual");
    }

    #[test]
    fn riga_vuota_separa() {
        let t = "select 1 from dual\n\nselect 2 from dual";
        assert_eq!(statement_at(t, 0), "select 1 from dual");
        assert_eq!(statement_at(t, t.chars().count()), "select 2 from dual");
    }

    #[test]
    fn cursore_dopo_ultimo_statement() {
        let t = "select 1 from dual;\n\n";
        assert_eq!(statement_at(t, t.chars().count()), "select 1 from dual");
    }

    #[test]
    fn blocco_plsql_non_viene_spezzato() {
        let t = "select 1 from dual;\n\nBEGIN\n  x := 1;\n\n  y := 2;\nEND;\n/\nselect 2 from dual;";
        assert_eq!(
            statement_at(t, 40),
            "BEGIN\n  x := 1;\n\n  y := 2;\nEND;"
        );
        assert_eq!(statement_at(t, t.chars().count()), "select 2 from dual");
    }

    #[test]
    fn riconosce_plsql() {
        assert!(is_plsql("begin null; end;"));
        assert!(is_plsql("-- c\nCREATE OR REPLACE PROCEDURE p AS BEGIN NULL; END;"));
        assert!(!is_plsql("CREATE TABLE t (a NUMBER)"));
        assert!(!is_plsql("UPDATE t SET a = 1"));
    }

    #[test]
    fn testo_vuoto() {
        assert_eq!(statement_at("  \n", 1), "");
    }
}
