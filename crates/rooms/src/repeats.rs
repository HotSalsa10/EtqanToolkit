//! Room numbers that appear more than once in one detection. Two copies of
//! one floor in view do this: a take-off sheet can draw a floor several
//! times side by side, and each copy's rooms would be counted again.

use std::collections::HashMap;

use crate::boq::Tag;
use crate::{Found, Label, dist, is_room_number};

/// A room number found more than once, and how many times.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Repeat {
    pub number: String,
    pub times: usize,
}

/// The room numbers found more than once among the rooms and the tags not
/// measured, in natural order ("F-2" before "F-10"). A number written twice
/// in one space, or a tag drawn twice on one spot, counts once; rooms
/// without a number are left out. `labels` are the plan's tags, which
/// `found.open_tags` points into; `tags` are the engineer's
/// ([`crate::boq::Setup::tags`]). Each of theirs stands for the drawing's
/// tag for the space it names, written outside it: the nearest tag not
/// measured with its number doesn't count.
pub fn repeated_numbers(found: &Found, labels: &[Label], tags: &[Tag]) -> Vec<Repeat> {
    let mut times: HashMap<&str, usize> = HashMap::new();
    for room in &found.rooms {
        let mut numbers: Vec<&str> = room.number.split(" + ").map(str::trim).filter(|n| !n.is_empty()).collect();
        numbers.sort_unstable();
        numbers.dedup();
        for n in numbers {
            *times.entry(n).or_default() += 1;
        }
    }
    // A tag not measured counts when it reads as a room number. As inside
    // one room, a bare "40" is part of a name (a capacity) when numbers like
    // "G-2" are about.
    let lettered = |t: &str| is_room_number(t) && t.starts_with(|c: char| c.is_ascii_alphabetic());
    // The engineer's tags in this detection: `Setup::apply` adds those in
    // the area to the labels as they are. Each takes the place of the
    // nearest of the drawing's tags not measured with its number.
    let theirs: Vec<usize> = (0..labels.len())
        .filter(|&i| tags.iter().any(|t| t.at == labels[i].at && t.number == labels[i].text))
        .collect();
    let mut open: Vec<usize> = found.open_tags.iter().copied().filter(|&i| i < labels.len()).collect();
    for &e in &theirs {
        let (number, at) = (labels[e].text.trim(), labels[e].at);
        let nearest = (0..open.len())
            .filter(|&k| !theirs.contains(&open[k]) && labels[open[k]].text.trim() == number)
            .min_by(|&a, &b| dist(labels[open[a]].at, at).total_cmp(&dist(labels[open[b]].at, at)));
        if let Some(k) = nearest {
            open.remove(k);
        }
    }
    let open: Vec<&Label> = open.into_iter().map(|i| &labels[i]).collect();
    let any_lettered = times.keys().any(|n| lettered(n)) || open.iter().any(|l| lettered(l.text.trim()));
    let mut counted: Vec<&Label> = Vec::new();
    for l in open {
        let t = l.text.trim();
        let number = if any_lettered { lettered(t) } else { is_room_number(t) };
        let drawn_twice = counted.iter().any(|c| c.text.trim() == t && dist(c.at, l.at) <= c.height.max(l.height));
        if number && !drawn_twice {
            counted.push(l);
            *times.entry(t).or_default() += 1;
        }
    }
    let mut repeats: Vec<Repeat> = times
        .into_iter()
        .filter(|&(_, n)| n > 1)
        .map(|(number, times)| Repeat { number: number.to_string(), times })
        .collect();
    repeats.sort_by_cached_key(|r| (crate::boq::natural(&r.number), r.number.clone()));
    repeats
}

/// "F-01 to F-13 appear twice", "G-4 appears more than once": `repeats` in
/// a sentence, for the interface and the command line.
pub fn repeats_text(repeats: &[Repeat]) -> String {
    let numbers: Vec<&str> = repeats.iter().map(|r| r.number.as_str()).collect();
    let verb = if repeats.len() == 1 { "appears" } else { "appear" };
    let times = if repeats.iter().all(|r| r.times == 2) { "twice" } else { "more than once" };
    format!("{} {verb} {times}", number_list(&numbers, " to ", ", ", " and "))
}

/// `numbers`, in natural order, as a list in a sentence: three or more
/// numbers in a row as one range ("F-01 to F-13"), the others one by one.
/// `to`, `comma` and `and` are the words that join them.
pub fn number_list(numbers: &[&str], to: &str, comma: &str, and: &str) -> String {
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for i in 0..numbers.len() {
        match runs.last_mut() {
            Some((_, end)) if follows(numbers[*end], numbers[i]) => *end = i,
            _ => runs.push((i, i)),
        }
    }
    let mut items: Vec<String> = Vec::new();
    for (first, last) in runs {
        if last - first >= 2 {
            items.push(format!("{}{to}{}", numbers[first], numbers[last]));
        } else {
            items.extend(numbers[first..=last].iter().map(|n| n.to_string()));
        }
    }
    match items.split_last() {
        None => String::new(),
        Some((only, [])) => only.clone(),
        Some((last, rest)) => format!("{}{and}{last}", rest.join(comma)),
    }
}

/// Whether `b` is the number after `a`: "F-09" then "F-10".
fn follows(a: &str, b: &str) -> bool {
    match (split_number(a), split_number(b)) {
        (Some((pa, va, sa)), Some((pb, vb, sb))) => pa == pb && sa == sb && va.checked_add(1) == Some(vb),
        _ => false,
    }
}

/// "F-12a" as ("F-", 12, "a"): the text before its last digits, their
/// value, and the text after.
fn split_number(n: &str) -> Option<(&str, u64, &str)> {
    let end = n.rfind(|c: char| c.is_ascii_digit())? + 1;
    let start = n[..end].char_indices().rev().find(|(_, c)| !c.is_ascii_digit()).map_or(0, |(i, c)| i + c.len_utf8());
    Some((&n[..start], n[start..end].parse().ok()?, &n[end..]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Room;

    fn room(number: &str) -> Room {
        Room {
            number: number.into(),
            name: String::new(),
            outline: vec![],
            area_m2: 10.0,
            perimeter_m: 14.0,
            wall_m: 14.0,
            labels: vec![],
        }
    }

    fn tag(text: &str, at: [f64; 2]) -> Label {
        Label { text: text.into(), at, height: 0.3 }
    }

    fn numbers(repeats: &[Repeat]) -> Vec<(&str, usize)> {
        repeats.iter().map(|r| (r.number.as_str(), r.times)).collect()
    }

    #[test]
    fn two_copies_of_a_floor_repeat_every_number() {
        let rooms = ["F-10", "F-2", "F-1", "F-10", "F-2", "F-1", "F-3"].map(room).to_vec();
        let found = Found { rooms, ..Found::default() };
        assert_eq!(numbers(&repeated_numbers(&found, &[], &[])), [("F-1", 2), ("F-2", 2), ("F-10", 2)]);
    }

    #[test]
    fn a_number_twice_in_one_space_or_on_one_spot_counts_once() {
        let rooms = vec![room("F-1 + F-1"), room("F-2 + F-3"), room("F-3")];
        let labels = vec![tag("F-9", [0.0, 0.0]), tag("F-9", [0.1, 0.0]), tag("F-8", [0.0, 0.0])];
        let found = Found { rooms, open_tags: vec![0, 1, 2], ..Found::default() };
        assert_eq!(numbers(&repeated_numbers(&found, &labels, &[])), [("F-3", 2)]);
    }

    #[test]
    fn tags_not_measured_count_when_they_read_as_numbers() {
        // A copy whose walls are out of view: its tags beside the rooms
        // measured on the other copy.
        let rooms = vec![room("F-1"), room("F-2"), room(""), room("")];
        let labels =
            vec![tag("F-1", [50.0, 0.0]), tag("مستودع", [60.0, 0.0]), tag("40", [70.0, 0.0]), tag("40", [90.0, 0.0])];
        let found = Found { rooms, open_tags: vec![0, 1, 2, 3], ..Found::default() };
        // Rooms without a number are left out, and so are names; a bare 40
        // beside lettered numbers is a capacity.
        assert_eq!(numbers(&repeated_numbers(&found, &labels, &[])), [("F-1", 2)]);
        // With only bare numbers about, they are the numbers.
        let found = Found { rooms: vec![room("101")], open_tags: vec![2, 3], ..Found::default() };
        let labels = vec![tag("x", [0.0, 0.0]), tag("y", [0.0, 0.0]), tag("101", [70.0, 0.0]), tag("101", [90.0, 0.0])];
        assert_eq!(numbers(&repeated_numbers(&found, &labels, &[])), [("101", 3)]);
    }

    #[test]
    fn the_engineers_tag_stands_for_the_drawings_tag_beside_the_space() {
        use crate::boq::Tag;
        // The drawing tags a store S-5 beside it, outside every closed
        // outline; the engineer tags the store itself S-5 (Add room tag).
        // Their tag is among the labels as `Setup::apply` adds it.
        let labels = vec![tag("S-5", [12.0, 1.5]), tag("S-5", [5.75, 1.5])];
        let found = Found { rooms: vec![room("G-1"), room("S-5")], open_tags: vec![0], ..Found::default() };
        let mine = [Tag { number: "S-5".into(), name: String::new(), at: [5.75, 1.5] }];
        assert!(repeated_numbers(&found, &labels, &mine).is_empty());
        // A tag of theirs outside the area measured stands for nothing here.
        let elsewhere = Tag { at: [105.75, 1.5], ..mine[0].clone() };
        assert_eq!(numbers(&repeated_numbers(&found, &labels, &[elsewhere])), [("S-5", 2)]);
        // Rooms count as ever: another copy's store, closed and tagged by
        // the drawing, is the same store again.
        let twice = Found { rooms: vec![room("S-5"), room("S-5")], ..found };
        assert_eq!(numbers(&repeated_numbers(&twice, &labels, &mine)), [("S-5", 2)]);
        // With another copy in view, theirs stands for the drawing's tag
        // nearest it; the other copy's tag still counts.
        let copies = vec![tag("S-5", [12.0, 1.5]), tag("S-5", [5.75, 1.5]), tag("S-5", [32.0, 1.5])];
        let found = Found { rooms: vec![room("S-5")], open_tags: vec![0, 2], ..Found::default() };
        assert_eq!(numbers(&repeated_numbers(&found, &copies, &mine)), [("S-5", 2)]);
        // A store still open: their tag and the drawing's, both not
        // measured, are one store.
        let found = Found { open_tags: vec![0, 1], ..Found::default() };
        assert!(repeated_numbers(&found, &labels, &mine).is_empty());
        // Their tag not measured, and another copy's store measured with
        // the drawing's own tag: two.
        let beside = vec![tag("S-5", [5.75, 1.5]), tag("S-5", [25.75, 1.5])];
        let found = Found { rooms: vec![room("S-5")], open_tags: vec![0], ..Found::default() };
        assert_eq!(numbers(&repeated_numbers(&found, &beside, &mine)), [("S-5", 2)]);
    }

    #[test]
    fn repeats_read_as_ranges_in_a_sentence() {
        let list = |n: &[&str]| number_list(n, " to ", ", ", " and ");
        let f: Vec<String> = (1..=13).map(|i| format!("F-{i:02}")).collect();
        let f: Vec<&str> = f.iter().map(String::as_str).collect();
        assert_eq!(list(&f), "F-01 to F-13");
        assert_eq!(list(&["F-02", "F-06", "F-07"]), "F-02, F-06 and F-07");
        assert_eq!(list(&["F-09", "F-10", "F-11", "G-4", "G-5", "G-6", "G-8"]), "F-09 to F-11, G-4 to G-6 and G-8");
        assert_eq!(list(&["1", "2", "3", "560"]), "1 to 3 and 560");
        assert_eq!(list(&["B1a", "B2a", "B3b"]), "B1a, B2a and B3b");
        assert_eq!(list(&["F-1"]), "F-1");
        assert_eq!(list(&[]), "");
        assert_eq!(number_list(&f[..3], " إلى ", "، ", "، "), "F-01 إلى F-03");

        let repeat = |number: &str, times| Repeat { number: number.into(), times };
        assert_eq!(repeats_text(&[repeat("F-02", 2)]), "F-02 appears twice");
        assert_eq!(repeats_text(&[repeat("F-02", 2), repeat("F-06", 3)]), "F-02 and F-06 appear more than once");
    }
}
