//! Conversione di SDO_GEOMETRY in WKT, leggibile nella griglia.

/// `gtype`, `srid`, punto singolo, `elem_info` e `ordinates` -> `SRID=n;WKT`.
pub fn to_wkt(
    gtype: usize,
    srid: Option<i64>,
    point: Option<Vec<f64>>,
    elem_info: &[usize],
    ordinates: &[f64],
) -> String {
    let dim = (gtype / 1000).max(2);
    let wkt = if let Some(p) = point.filter(|_| elem_info.is_empty()) {
        format!("POINT({})", coords(&p))
    } else {
        elements_wkt(gtype % 10, dim, elem_info, ordinates)
    };
    match srid {
        Some(s) => format!("SRID={s};{wkt}"),
        None => wkt,
    }
}

fn coords(c: &[f64]) -> String {
    c.iter().map(f64::to_string).collect::<Vec<_>>().join(" ")
}

fn seq(ords: &[f64], dim: usize) -> String {
    ords.chunks(dim).map(coords).collect::<Vec<_>>().join(", ")
}

/// Anello a rettangolo (interpretazione 3): due angoli -> 5 vertici (XY).
fn rectangle(o: &[f64], dim: usize) -> Vec<f64> {
    if o.len() < 2 * dim {
        return o.to_vec();
    }
    let (x1, y1, x2, y2) = (o[0], o[1], o[dim], o[dim + 1]);
    vec![x1, y1, x2, y1, x2, y2, x1, y2, x1, y1]
}

fn elements_wkt(kind: usize, dim: usize, info: &[usize], ords: &[f64]) -> String {
    // (etype, interpretation, ordinate)
    let mut elems: Vec<(usize, usize, &[f64])> = Vec::new();
    for (i, t) in info.chunks_exact(3).enumerate() {
        let start = t[0].saturating_sub(1).min(ords.len());
        let end = info
            .get((i + 1) * 3)
            .map_or(ords.len(), |&n| n.saturating_sub(1).clamp(start, ords.len()));
        elems.push((t[1], t[2], &ords[start..end]));
    }

    let mut points = Vec::new();
    let mut lines = Vec::new();
    let mut polys: Vec<Vec<String>> = Vec::new();
    for (etype, interp, o) in elems {
        match etype {
            1 => points.push(format!("({})", seq(o, dim))),
            2 => lines.push(format!("({})", seq(o, dim))),
            1003 | 2003 => {
                let ring = if interp == 3 {
                    format!("({})", seq(&rectangle(o, dim), 2))
                } else {
                    format!("({})", seq(o, dim))
                };
                match (etype, polys.last_mut()) {
                    (2003, Some(p)) => p.push(ring),
                    _ => polys.push(vec![ring]),
                }
            }
            _ => {}
        }
    }
    let polys: Vec<String> = polys.iter().map(|p| format!("({})", p.join(", "))).collect();

    match (kind, points.len(), lines.len(), polys.len()) {
        (1, 1, 0, 0) => format!("POINT{}", points[0]),
        (2, 0, 1, 0) => format!("LINESTRING{}", lines[0]),
        (3, 0, 0, 1) => format!("POLYGON{}", polys[0]),
        (5, _, 0, 0) => format!("MULTIPOINT({})", points.join(", ")),
        (6, 0, _, 0) => format!("MULTILINESTRING({})", lines.join(", ")),
        (7, 0, 0, _) => format!("MULTIPOLYGON({})", polys.join(", ")),
        _ => {
            let mut parts: Vec<String> = Vec::new();
            parts.extend(points.iter().map(|p| format!("POINT{p}")));
            parts.extend(lines.iter().map(|l| format!("LINESTRING{l}")));
            parts.extend(polys.iter().map(|p| format!("POLYGON{p}")));
            format!("GEOMETRYCOLLECTION({})", parts.join(", "))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn point_and_polygon() {
        assert_eq!(to_wkt(2001, Some(4326), Some(vec![1.0, 2.5]), &[], &[]), "SRID=4326;POINT(1 2.5)");
        let o = [0.0, 0.0, 4.0, 0.0, 4.0, 4.0, 0.0, 0.0];
        assert_eq!(to_wkt(2003, None, None, &[1, 1003, 1], &o), "POLYGON((0 0, 4 0, 4 4, 0 0))");
        assert_eq!(
            to_wkt(2003, None, None, &[1, 1003, 3], &[0.0, 0.0, 2.0, 1.0]),
            "POLYGON((0 0, 2 0, 2 1, 0 1, 0 0))"
        );
    }
}
