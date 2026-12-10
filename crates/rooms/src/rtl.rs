//! Arabic lines that hold Latin words and numbers, written so that they are
//! drawn in the order they are read.
//!
//! In a right-to-left line, digits that follow Arabic letters are laid out
//! as an Arabic number, and what stands between two of them takes the line's
//! direction: "البند 3-2" is drawn "2-3", "01_plan.dwg" is drawn
//! "plan.dwg_01", and a list of room numbers comes out in another order.
//! Each such run is put between left-to-right marks and closed with a
//! right-to-left mark, so the run is read left to right and the line goes on
//! at its left. The marks have no width, and every Excel reads them.

/// The left-to-right and right-to-left marks.
const LRM: char = '\u{200E}';
const RLM: char = '\u{200F}';
/// Where a stretch that is read left to right, whatever it holds, starts
/// and ends: the left-to-right embedding and the pop that closes it.
const LRE: char = '\u{202A}';
const PDF: char = '\u{202C}';

/// `line` as it is written into a right-to-left cell: each run that reads
/// left to right is marked to be drawn so. A line of Arabic words and plain
/// numbers comes back as it is, and a marked line is not marked again.
pub(crate) fn rtl(line: &str) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len() + 12);
    let mut at = 0;
    while at < chars.len() {
        // A formula closed in by [`formula`] stays as it is.
        if chars[at] == LRE {
            let end = chars[at..].iter().position(|c| *c == PDF).map_or(chars.len() - 1, |n| at + n);
            out.extend(&chars[at..=end]);
            at = end + 1;
            continue;
        }
        if !starts(&chars, at) {
            out.push(chars[at]);
            at += 1;
            continue;
        }
        let last = ends(&chars, at);
        let run: String = chars[at..=last].iter().collect();
        if number(&run) || out.ends_with(LRM) {
            out.push_str(&run);
        } else {
            out.push(LRM);
            out.push_str(&run);
            out.extend([LRM, RLM]);
        }
        at = last + 1;
    }
    out
}

/// A formula as it was typed in a cell, to be put in a line. One with
/// Arabic in it, a sheet's name or a text, can't be marked run by run: it
/// is closed in so that all of it is read left to right, and the line goes
/// on at its left. A mark closes each Arabic name and each quoted piece
/// that ends in Arabic, or two with only signs between them ("نعم","لا")
/// would change places; inside its quotes a text stays as it was typed.
pub(crate) fn formula(typed: &str) -> String {
    if !typed.starts_with('=') || !typed.chars().any(arabic) {
        return typed.to_string();
    }
    let mut out = String::from(LRE);
    // The quote a text or a sheet's name is inside, and whether Arabic was
    // read since the last mark.
    let (mut quote, mut after_arabic) = (None, false);
    let mut chars = typed.chars().filter(|c| !matches!(*c, LRE | PDF)).peekable();
    while let Some(c) = chars.next() {
        match quote {
            // A doubled quote is one of the text's own.
            Some(q) if c == q && chars.peek() == Some(&q) => {
                out.extend([c, q]);
                chars.next();
            }
            Some(q) if c == q => {
                out.push(c);
                quote = None;
                if after_arabic {
                    out.push(LRM);
                }
                after_arabic = false;
            }
            Some(_) => {
                out.push(c);
                after_arabic |= arabic(c);
            }
            None => {
                if after_arabic && !arabic(c) {
                    out.push(LRM);
                    after_arabic = false;
                }
                if matches!(c, '"' | '\'') {
                    quote = Some(c);
                }
                after_arabic |= arabic(c);
                out.push(c);
            }
        }
    }
    out.extend([PDF, RLM]);
    out
}

/// A letter or digit that is read left to right.
fn core(c: char) -> bool {
    c.is_alphanumeric() && !arabic(c)
}

/// Whether a run starts at `chars[at]`: at a letter or digit, at the sign of
/// a number ("-3"), or at the "=" of a formula typed in a cell
/// ("=(52-4)*2.5"). A sign joined to the word before it is that word's:
/// "حمام-1" is a name, not a room and minus one.
fn starts(chars: &[char], at: usize) -> bool {
    if core(chars[at]) {
        return true;
    }
    if at > 0 && chars[at - 1].is_alphanumeric() {
        return false;
    }
    let rest = &chars[at + 1..];
    match chars[at] {
        '+' | '-' | '−' => rest.first().is_some_and(|next| core(*next)),
        // Up to where the line turns Arabic again, the formula has a
        // letter or digit to be read.
        '=' => {
            rest.first().is_some_and(|next| !next.is_whitespace())
                && rest.iter().take_while(|c| !breaks(**c)).any(|c| core(*c))
        }
        _ => false,
    }
}

/// Where the run that starts at `chars[at]` ends.
fn ends(chars: &[char], at: usize) -> usize {
    // At its last letter or digit before the line turns Arabic again. A
    // formula's quotes are its own: =COUNTIF(H5:H9,">0").
    let formula = chars[at] == '=';
    let end = chars[at..].iter().position(|c| breaks(*c) && !(formula && *c == '"')).map_or(chars.len(), |n| at + n);
    let mut last = (at..end).rev().find(|&i| core(chars[i])).unwrap_or(at);
    // "plan (2)", "ROOM (TYP.)", "=3*(2+(1*2))": the brackets that close
    // the run's own, with what stands before them. A pair with one bracket
    // inside the marks and one outside would be drawn apart.
    let mut open = Vec::new();
    for &c in &chars[at..=last] {
        match c {
            '(' => open.push(')'),
            '[' => open.push(']'),
            '{' => open.push('}'),
            c if open.last() == Some(&c) => drop(open.pop()),
            _ => {}
        }
    }
    for (i, &c) in chars.iter().enumerate().take(end).skip(last + 1) {
        match open.last() {
            None => break,
            Some(&closer) if c == closer => {
                open.pop();
                last = i;
            }
            Some(_) => {}
        }
    }
    // A formula's per cent sign: "=52*2.5%".
    if formula && chars.get(last + 1) == Some(&'%') {
        last += 1;
    }
    // An abbreviation's full stop, where the line goes on: "ELEC.، MECH.".
    // A stop that ends the line is the sentence's.
    let goes_on = |c: &char| matches!(c, '،' | '»' | ')' | ']' | '”' | '"');
    if chars[last].is_alphabetic() && chars.get(last + 1) == Some(&'.') && chars.get(last + 2).is_some_and(goes_on) {
        last += 1;
    }
    last
}

/// What ends a run: Arabic writing, with its comma, and quotes, so a quoted
/// name stays inside its quotes.
fn breaks(c: char) -> bool {
    arabic(c) || matches!(c, '«' | '»' | '"' | '“' | '”' | '\n' | LRM | RLM | LRE | PDF)
}

fn arabic(c: char) -> bool {
    matches!(c, '\u{0600}'..='\u{06FF}' | '\u{0750}'..='\u{077F}' | '\u{08A0}'..='\u{08FF}' | '\u{FB50}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}')
}

/// A plain number, which a right-to-left line already draws whole: "8",
/// "68.52", "1,307.59", and the "²" of "م²".
fn number(run: &str) -> bool {
    let digit = |c: char| c.is_ascii_digit() || matches!(c, '²' | '³');
    // A run starts and ends at a letter or digit, so one of only these
    // starts and ends at a digit.
    run.chars().all(|c| digit(c) || matches!(c, '.' | ',')) && !run.contains("..") && !run.contains(",,")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How a right-to-left cell draws `line`, from left to right, without
    /// the marks: the Unicode bidirectional algorithm, as Excel applies it.
    fn drawn(line: &str) -> String {
        let info = unicode_bidi::BidiInfo::new(line, Some(unicode_bidi::Level::rtl()));
        let paragraph = &info.paragraphs[0];
        let line = info.reorder_line(paragraph, paragraph.range.clone());
        line.chars().filter(|c| !matches!(*c, LRM | RLM | LRE | PDF)).collect()
    }

    /// `line` as a reader takes it in: the drawn characters from the right,
    /// except each of `runs`, read from its left. A line drawn in order
    /// reads as it was written.
    fn read(line: &str, runs: &[&str]) -> String {
        let mut text: String = drawn(line).chars().rev().collect();
        for run in runs {
            let backwards: String = run.chars().rev().collect();
            text = text.replacen(&backwards, run, 1);
        }
        text
    }

    /// The lines the app writes, each with the runs in it that read left to
    /// right, numbers included.
    const LINES: [(&str, &[&str]); 19] = [
        (
            "كُتب البند 4-1 بأكثر من صيغة في أنواع الغرف («4-1 بلاط»، «4-1 بلاط تيرازو 60x60») فجُمعت كمياته في سطر واحد.",
            &["4-1", "4-1", "4-1", "60x60"],
        ),
        (
            "تنبيه: ظهرت أرقام الغرف G-1، G-3، G-5 إلى G-8، G-10، G-11 مرتين عند القياس، فقد تكون بعض الغرف محسوبة مرتين.",
            &["G-1", "G-3", "G-5", "G-8", "G-10", "G-11"],
        ),
        ("تنبيه: ظهرت أرقام الغرف 1-01 إلى 1-13، 1-20 مرتين عند القياس.", &["1-01", "1-13", "1-20"]),
        (
            "المصدر: 01_plan.dwg، الدور: الأرضي، قائمة البنود «D01 bill.xlsx»، Etqan Toolkit 0.2.0، 2026-12-09 14:30.",
            &["01_plan.dwg", "D01 bill.xlsx", "Etqan Toolkit 0.2.0", "2026-12-09 14:30"],
        ),
        (
            "المصدر: مخطط 01.dwg، الدور: GF، قائمة البنود «قائمة 2.xlsx»، Etqan Toolkit 0.2.0.",
            &["01.dwg", "GF", "2.xlsx", "Etqan Toolkit 0.2.0"],
        ),
        (
            "المساحة داخل الجدران حتى خطوطها، ولا تُخصم الأعمدة داخل الغرفة. المصدر: 01_plan (2).dwg (Etqan Toolkit)",
            &["01_plan (2).dwg (Etqan Toolkit)"],
        ),
        ("بنود مقاسة ليست في قائمة البنود، كُتبت في آخر أقسامها: 10-5، 4-11، وزرة.", &["10-5", "4-11"]),
        (
            "البند 10-1 في القائمة بوحدة م2، وقيس طولًا في نوع الغرفة «بهو» (12.40 م.ط)، فكُتب تحت «بنود مقاسة خارج قائمة البنود».",
            &["10-1", "2", "12.40"],
        ),
        ("الرقم 7-1-1 عنوان فرعي في قائمة البنود وليس بندًا.", &["7-1-1"]),
        ("أُعيدت معادلة الكمية في البند 4-6، وكانت مكتوبة يدويًا: =52*2.5.", &["4-6", "=52*2.5"]),
        ("لم يُحدَّد نوع هذه الغرف فلم تدخل في أي بند: Z-1 + G-22، مستودع، 4، plan (2)", &["Z-1 + G-22", "4", "plan (2)"]),
        (
            "مساحات مغلقة بلا رقم ولا اسم لم تدخل في أي بند: عددها 8 ومجموعها 1,068.52 م² (ورقة «مساحات بلا اسم»).",
            &["8", "1,068.52", "²"],
        ),
        // A sign joined to an Arabic name is the name's, and a bracket that
        // closes one of the run's own is the run's, whatever is before it.
        (
            "لم يُحدَّد نوع هذه الغرف فلم تدخل في أي بند: حمام-1، غرفة+WC، ROOM (TYP.)، Bedroom [A]، مطبخ",
            &["1", "WC", "ROOM (TYP.)", "Bedroom [A]"],
        ),
        ("لم تُقَس هذه الغرف لأن حدودها غير مغلقة: ELEC.، «MAID RM.» (W.C.)، G-5", &["ELEC.", "MAID RM.", "W.C.", "G-5"]),
        ("المصدر: مبنى-GF.dwg، الدور: بدروم-1، Etqan Toolkit 0.2.0.", &["GF.dwg", "1", "Etqan Toolkit 0.2.0"]),
        // Formulas as they were typed, whatever they open with.
        ("أُعيدت معادلة الكمية في البند 4-6، وكانت مكتوبة يدويًا: =(52-4)*2.5-3.", &["4-6", "=(52-4)*2.5-3"]),
        ("أُعيدت معادلة الكمية في البند 4-6، وكانت مكتوبة يدويًا: =INT(SUM(H5:H9)).", &["4-6", "=INT(SUM(H5:H9))"]),
        ("أُعيدت معادلة الكمية في البند 4-6، وكانت مكتوبة يدويًا: =-$C$5*2.5%.", &["4-6", "=-$C$5*2.5%"]),
        ("أُعيدت معادلة الكمية في البند 4-6، وكانت مكتوبة يدويًا: =3*(2.8+(1.2*2)).", &["4-6", "=3*(2.8+(1.2*2))"]),
    ];

    #[test]
    fn lines_are_drawn_in_the_order_they_are_read() {
        for (line, runs) in LINES {
            let marked = rtl(line);
            assert_eq!(read(&marked, runs), line, "drawn: {}", drawn(&marked));
            // Only marks are added, and once.
            assert_eq!(marked.replace([LRM, RLM], ""), line);
            assert_eq!(rtl(&marked), marked);
        }
        // Unmarked, most of them are not: an item's number is drawn turned
        // round, and a name starts at its end.
        assert!(drawn("البند 3-2 في القائمة").contains(" 2-3 "));
        assert!(drawn(&rtl("البند 3-2 في القائمة")).contains(" 3-2 "));
        assert!(drawn("المصدر: 01_plan.dwg، الدور").contains("plan.dwg_01"));
        let wrong = LINES.iter().filter(|(line, runs)| read(line, runs) != *line).count();
        assert_eq!(wrong, 14, "of {}", LINES.len());
    }

    #[test]
    fn only_runs_that_need_them_are_marked() {
        assert_eq!(rtl("البند 4-1 في القائمة"), "البند \u{200E}4-1\u{200E}\u{200F} في القائمة");
        assert_eq!(rtl("(«4-1 بلاط»)"), "(«\u{200E}4-1\u{200E}\u{200F} بلاط»)");
        assert_eq!(rtl("المصدر: D01.dwg."), "المصدر: \u{200E}D01.dwg\u{200E}\u{200F}.");
        // Arabic words and plain numbers are drawn in order as they are.
        for plain in [
            "",
            "لم تُقَس هذه الغرف لأن حدودها غير مغلقة: مستودع",
            "عددها 2 ومجموعها 3.75 م² (ورقة «مساحات بلا اسم»).",
            "عدد البنود التي لم يقسها البرنامج: 69، وتُكتب كمياتها يدويًا.",
            "تكسية الجدران برخام بارتفاع 1.3",
            "غرفة - 2",
        ] {
            assert_eq!(rtl(plain), plain);
        }
        // A sign belongs to its number; a dash between words does not, nor
        // one joined to the word before it.
        assert_eq!(rtl("الفرق -3.5 م"), "الفرق \u{200E}-3.5\u{200E}\u{200F} م");
        for plain in ["حمام-1، حمام-2", "غرفة ٣-1", "الكمية=5", "الكمية = 5", "نسبة 15%", "القيمة: =«نعم»"]
        {
            assert_eq!(rtl(plain), plain);
        }
        // An "=" before Arabic is no formula, whatever comes later.
        assert_eq!(rtl("القيمة: =ورقة A"), "القيمة: =ورقة \u{200E}A\u{200E}\u{200F}");
        assert_eq!(rtl("غرفة+WC"), "غرفة+\u{200E}WC\u{200E}\u{200F}");
        // A quoted name stays inside its quotes, and a bracket that isn't
        // the run's own outside it.
        assert_eq!(rtl("ورقة «D01» G-1"), "ورقة «\u{200E}D01\u{200E}\u{200F}» \u{200E}G-1\u{200E}\u{200F}");
        assert_eq!(rtl("(الغرفة G-1)"), "(الغرفة \u{200E}G-1\u{200E}\u{200F})");
        assert_eq!(rtl("الغرف: ROOM (TYP.)، مطبخ"), "الغرف: \u{200E}ROOM (TYP.)\u{200E}\u{200F}، مطبخ");
        assert_eq!(rtl("A (B مطبخ)"), "\u{200E}A (B\u{200E}\u{200F} مطبخ)");
        assert_eq!(rtl("(الغرفة A (1) B) مطبخ"), "(الغرفة \u{200E}A (1) B\u{200E}\u{200F}) مطبخ");
        // A mark already in the text ends a run where it was typed.
        assert_eq!(rtl("A\u{200F}B"), "\u{200E}A\u{200E}\u{200F}\u{200F}\u{200E}B\u{200E}\u{200F}");
        // An abbreviation keeps its stop where the line goes on; the stop
        // that ends the line is the sentence's.
        assert_eq!(rtl("ELEC.، MECH."), "\u{200E}ELEC.\u{200E}\u{200F}، \u{200E}MECH\u{200E}\u{200F}.");
        assert_eq!(rtl("غرفة 2.، مطبخ"), "غرفة 2.، مطبخ");
        assert_eq!(rtl("G-2.، مطبخ"), "\u{200E}G-2\u{200E}\u{200F}.، مطبخ");
        // A formula is one run from its "=", with its last bracket and its
        // per cent sign.
        assert_eq!(rtl("يدويًا: =(52-4)*2.5."), "يدويًا: \u{200E}=(52-4)*2.5\u{200E}\u{200F}.");
        assert_eq!(rtl("=52*2.5%"), "\u{200E}=52*2.5%\u{200E}\u{200F}");
        assert_eq!(rtl("=2*(3+(4))"), "\u{200E}=2*(3+(4))\u{200E}\u{200F}");
        assert_eq!(rtl("= ورقة"), "= ورقة");
        assert_eq!(rtl("=COUNTIF(H5:H9,\">0\")."), "\u{200E}=COUNTIF(H5:H9,\">0\")\u{200E}\u{200F}.");
        assert_eq!(rtl("الملف \"A\" B"), "الملف \"\u{200E}A\u{200E}\u{200F}\" \u{200E}B\u{200E}\u{200F}");
    }

    #[test]
    fn a_formula_with_arabic_in_it_is_drawn_as_the_formula_bar_shows_it() {
        // Without Arabic it is a run like any other.
        assert_eq!(formula("=52*2.5"), "=52*2.5");
        assert_eq!(formula("حمام 2"), "حمام 2");
        let typed = "=ROUND('حصر الكميات'!$I$5,2)*1.05";
        let closed = formula(typed);
        assert_eq!(closed, "\u{202A}=ROUND('حصر الكميات'\u{200E}!$I$5,2)*1.05\u{202C}\u{200F}");
        // The whole formula left to right, the sheet's name inside it right
        // to left, and the line going on at its left: the full stop, then
        // nothing of the formula after it.
        let line = format!("أُعيدت معادلة الكمية في البند 4-6، وكانت مكتوبة يدويًا: {closed}، 12.");
        let marked = rtl(&line);
        assert_eq!(marked, line.replace("4-6", "\u{200E}4-6\u{200E}\u{200F}"), "the formula is left as it is");
        assert_eq!(rtl(&marked), marked);
        let name: String = "حصر الكميات".chars().rev().collect();
        let shown = format!(".12 ،=ROUND('{name}'!$I$5,2)*1.05 :");
        assert!(drawn(&marked).starts_with(&shown), "{}", drawn(&marked));
        // Marked run by run it would be drawn in pieces.
        assert!(!drawn(&rtl(&line.replace([LRE, PDF], ""))).contains(shown.trim_start_matches(".12 ،")));
        // Two texts stay in the order they were typed in.
        let (yes, no): (String, String) = ("نعم".chars().rev().collect(), "لا".chars().rev().collect());
        let line = format!("يدويًا: {}.", formula("=IF(C5>0,\"نعم\",\"لا\")"));
        assert!(drawn(&rtl(&line)).starts_with(&format!(".=IF(C5>0,\"{yes}\",\"{no}\") :")), "{}", drawn(&rtl(&line)));
        assert_eq!(
            formula("=IF(C5>0,\"نعم\",\"لا\")"),
            "\u{202A}=IF(C5>0,\"نعم\"\u{200E},\"لا\"\u{200E})\u{202C}\u{200F}"
        );
        // Only what ends in Arabic is closed with a mark.
        assert_eq!(formula("=IF(A1=\"x\",\"نعم\")"), "\u{202A}=IF(A1=\"x\",\"نعم\"\u{200E})\u{202C}\u{200F}");
        // Inside its quotes a text is left as it was typed, doubled quotes
        // and all, and is drawn as Arabic is: from the right.
        let text = "=\"قال \"\"نعم\"\", لا\"&A1";
        let (open, close) = ("\u{202A}", "\u{200E}&A1\u{202C}\u{200F}");
        assert_eq!(formula(text), format!("{open}{}{close}", &text[..text.len() - 3]));
        let said: String = "نعم, لا".chars().rev().collect();
        assert!(drawn(&formula("=\"نعم, لا\"&A1")).contains(&format!("=\"{said}\"&A1")));
        // A name in Arabic keeps the signs after it on its right.
        let name: String = "الكمية".chars().rev().collect();
        assert_eq!(formula("=الكمية*2"), "\u{202A}=الكمية\u{200E}*2\u{202C}\u{200F}");
        assert_eq!(drawn(&formula("=الكمية*2")), format!("={name}*2"));
        assert_eq!(drawn(&formula("=الكمية*2").replace(LRM, "")), format!("=2*{name}"), "without the mark");
        // An embedding typed in the formula can't end ours early, and one
        // left open ends with the line.
        assert_eq!(formula("=\u{202C}\"نعم\""), "\u{202A}=\"نعم\"\u{200E}\u{202C}\u{200F}");
        assert_eq!(rtl("\u{202A}=A1 نعم"), "\u{202A}=A1 نعم");
    }
}
