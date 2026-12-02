//! Ricerca nel testo e formattazione SQL dell'editor.

fn fold(c: char, match_case: bool) -> char {
    if match_case { c } else { c.to_lowercase().next().unwrap_or(c) }
}

/// Tutte le occorrenze (indici in caratteri, `[inizio, fine)`), anche sovrapposte.
pub fn find_all(text: &str, needle: &str, match_case: bool) -> Vec<(usize, usize)> {
    let hay: Vec<char> = text.chars().map(|c| fold(c, match_case)).collect();
    let pat: Vec<char> = needle.chars().map(|c| fold(c, match_case)).collect();
    if pat.is_empty() || pat.len() > hay.len() {
        return Vec::new();
    }
    (0..=hay.len() - pat.len())
        .filter(|&i| hay[i..i + pat.len()] == pat[..])
        .map(|i| (i, i + pat.len()))
        .collect()
}

/// Prossima occorrenza (indici in caratteri) a partire da `from`, con wrap.
/// Con `backward` cerca l'ultima che termina prima di `from`.
pub fn find(text: &str, needle: &str, from: usize, backward: bool, match_case: bool) -> Option<(usize, usize)> {
    let hits = find_all(text, needle, match_case);
    let pick = if backward {
        hits.iter().rev().find(|h| h.1 <= from).or(hits.last())
    } else {
        hits.iter().find(|h| h.0 >= from).or(hits.first())
    };
    pick.copied()
}

pub fn format_sql(sql: &str) -> String {
    use sqlformat::{FormatOptions, Indent, QueryParams};
    let opts = FormatOptions { indent: Indent::Spaces(2), uppercase: Some(true), ..Default::default() };
    sqlformat::format(sql, &QueryParams::None, &opts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_wraps_and_ignores_case() {
        assert_eq!(find("select a from A", "a", 0, false, false), Some((7, 8)));
        assert_eq!(find("select a from A", "a", 15, false, false), Some((7, 8)));
        assert_eq!(find("select a from A", "A", 0, false, true), Some((14, 15)));
        assert_eq!(find("select a from A", "a", 8, true, false), Some((7, 8)));
        assert_eq!(find("x", "zz", 0, false, false), None);
    }

    #[test]
    fn find_all_counts() {
        assert_eq!(find_all("AWORID_LBUS,x,awORID_lbus", "aworid_lbus", false), vec![(0, 11), (14, 25)]);
        assert_eq!(find_all("AWORID_LBUS,x,awORID_lbus", "aworid_lbus", true), vec![]);
    }

    #[test]
    fn formats() {
        assert!(format_sql("select a,b from t where x=1").contains('\n'));
    }
}
