//! Numbers as the interface shows them (docs/DESIGN.md §4.4, §9).

/// `v` with `decimals` places and comma grouping; the minus sign is U+2212.
pub(crate) fn number(v: f64, decimals: usize) -> String {
    if !v.is_finite() {
        return "—".into();
    }
    let s = format!("{:.*}", decimals, v.abs());
    let (int, frac) = s.split_once('.').map(|(i, f)| (i, Some(f))).unwrap_or((&s, None));
    let mut out = String::with_capacity(s.len() + int.len() / 3 + 1);
    // Rounding can turn -0.004 into "0.00": no sign then.
    if v < 0.0 && s.chars().any(|c| c.is_ascii_digit() && c != '0') {
        out.push('\u{2212}');
    }
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if let Some(f) = frac {
        out.push('.');
        out.push_str(f);
    }
    out
}

pub(crate) fn count(n: usize) -> String {
    number(n as f64, 0)
}

/// DWG `INSUNITS` code → (label, decimals for coordinates).
pub(crate) fn units(code: i16) -> (&'static str, usize) {
    match code {
        1 => ("in", 2),
        2 => ("ft", 3),
        4 => ("mm", 0),
        5 => ("cm", 1),
        6 => ("m", 3),
        7 => ("km", 4),
        14 => ("dm", 2),
        _ => ("Unitless", 2),
    }
}

/// "1 sheet" / "3 sheets".
pub(crate) fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{} {}", count(n), if n == 1 { one } else { many })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_group_thousands_and_use_a_real_minus() {
        assert_eq!(number(12345.678, 2), "12,345.68");
        assert_eq!(number(-1234567.0, 0), "\u{2212}1,234,567");
        assert_eq!(number(999.0, 0), "999");
        assert_eq!(number(-0.004, 2), "0.00");
        assert_eq!(number(f64::NAN, 2), "—");
        assert_eq!(count(1000), "1,000");
    }
}
