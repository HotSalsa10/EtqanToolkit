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

/// Text from the drawing or the engineer, for a left-to-right label: with
/// Arabic in it, a left-to-right mark first. The interface reads left to
/// right, so "4-1 بلاط" shows its number on the left, as on Windows; and on
/// Linux, cosmic-text 0.19 drops a number that starts a right-to-left line.
pub(crate) fn ltr(text: &str) -> gpui_kit::SharedString {
    if text.chars().any(is_rtl) { format!("\u{200E}{text}").into() } else { text.to_string().into() }
}

/// Whether `c` is written right to left: Hebrew, Arabic and their
/// presentation forms.
fn is_rtl(c: char) -> bool {
    matches!(c, '\u{0590}'..='\u{08FF}' | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}')
}

/// `text` with "…" after it: a description shown cut short. After Arabic
/// words a right-to-left mark follows the ellipsis, so it stays at their
/// end (on their left) whichever way the line reads; without the mark it
/// jumps to the right of a left-to-right line, beside the first word.
pub(crate) fn cut_short(text: &str) -> String {
    match text.chars().rev().find(|c| c.is_alphanumeric()) {
        Some(last) if is_rtl(last) => format!("{text}…\u{200F}"),
        _ => format!("{text}…"),
    }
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

/// When a drawing was last opened (DESIGN §6.5): relative under a week
/// ("5 minutes ago", "Yesterday", "3 days ago"), then the date ("28 Nov 2026").
/// Times are Unix seconds; `offset` is the local time zone.
pub(crate) fn when(opened: i64, now: i64, offset: chrono::FixedOffset) -> String {
    let local = |t: i64| chrono::DateTime::from_timestamp(t, 0).map(|d| d.with_timezone(&offset));
    let (Some(then), Some(today)) = (local(opened), local(now)) else { return String::new() };
    let ago = now - opened;
    let days = (today.date_naive() - then.date_naive()).num_days();
    match days {
        _ if ago < 60 => "Just now".into(),
        0 if ago < 3600 => plural((ago / 60) as usize, "minute ago", "minutes ago"),
        0 => plural((ago / 3600) as usize, "hour ago", "hours ago"),
        1 => "Yesterday".into(),
        2..=6 => format!("{days} days ago"),
        _ => then.format("%-d %b %Y").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cut_description_keeps_its_ellipsis_at_its_end() {
        // After Arabic words the mark keeps "…" on their side of the line.
        assert_eq!(cut_short("توريد وتركيب بلاط"), "توريد وتركيب بلاط…\u{200F}");
        assert_eq!(cut_short("بلاط (كريم مارفل)"), "بلاط (كريم مارفل)…\u{200F}");
        // After Latin words or a number it needs none.
        assert_eq!(cut_short("Gypsum boards"), "Gypsum boards…");
        assert_eq!(cut_short("ألواح Gypsum"), "ألواح Gypsum…");
        assert_eq!(cut_short("بلاط مقاس 60"), "بلاط مقاس 60…");
    }

    #[test]
    fn arabic_labels_read_left_to_right() {
        assert_eq!(ltr("4-1 بلاط").as_ref(), "\u{200E}4-1 بلاط");
        assert_eq!(ltr("غرفة").as_ref(), "\u{200E}غرفة");
        // Latin text is left as it is.
        assert_eq!(ltr("G-2 Store").as_ref(), "G-2 Store");
        assert_eq!(ltr("").as_ref(), "");
    }

    #[test]
    fn numbers_group_thousands_and_use_a_real_minus() {
        assert_eq!(number(12345.678, 2), "12,345.68");
        assert_eq!(number(-1234567.0, 0), "\u{2212}1,234,567");
        assert_eq!(number(999.0, 0), "999");
        assert_eq!(number(-0.004, 2), "0.00");
        assert_eq!(number(f64::NAN, 2), "—");
        assert_eq!(count(1000), "1,000");
    }

    #[test]
    fn last_opened_is_relative_for_a_week_then_a_date() {
        let riyadh = chrono::FixedOffset::east_opt(3 * 3600).unwrap();
        // 6 Dec 2026, 15:00 in Riyadh.
        let now =
            chrono::NaiveDate::from_ymd_opt(2026, 12, 6).unwrap().and_hms_opt(12, 0, 0).unwrap().and_utc().timestamp();
        assert_eq!(when(now - 20, now, riyadh), "Just now");
        assert_eq!(when(now - 60, now, riyadh), "1 minute ago");
        assert_eq!(when(now - 5 * 60, now, riyadh), "5 minutes ago");
        assert_eq!(when(now - 3 * 3600, now, riyadh), "3 hours ago");
        assert_eq!(when(now - 16 * 3600, now, riyadh), "Yesterday");
        assert_eq!(when(now - 3 * 86400, now, riyadh), "3 days ago");
        assert_eq!(when(now - 8 * 86400, now, riyadh), "28 Nov 2026");
        assert_eq!(when(now + 30, now, riyadh), "Just now");
    }
}
