//! Which multi-line text a drawn line of text came from.
//!
//! acadrust 0.6.9 draws multi-line text (MTEXT) one line at a time and loses
//! the text's handle on the way, so every such line would sit on layer 0 and
//! belong to no entity: switching its layer off would not hide it, and room
//! tags could not be told from other text. acadrust's main branch keeps the
//! handle; until that is released, each line is given back to the multi-line
//! text that has its words, the nearest one when there are several.

use std::collections::{HashMap, HashSet};

use acadrust::CadDocument;
use acadrust::entities::EntityType;
use acadrust::entities::mtext_format::parse_mtext;
use acadrust::types::Handle;

pub(crate) struct Owners {
    by_word: HashMap<String, Vec<u32>>,
    /// Handle, words without spaces, insertion point, drawn in model space.
    texts: Vec<(Handle, String, [f64; 2], bool)>,
}

fn squash(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

impl Owners {
    pub fn new(doc: &CadDocument) -> Owners {
        let top: HashSet<Handle> = doc.model_space_entities().map(|e| e.common().handle).collect();
        let mut owners = Owners { by_word: HashMap::new(), texts: Vec::new() };
        for e in doc.entities() {
            let EntityType::MText(m) = e else { continue };
            let parsed = parse_mtext(&m.value, true);
            let plain: Vec<String> = parsed.paragraphs.iter().map(|p| p.to_plain_text()).collect();
            let i = owners.texts.len() as u32;
            let mut words: Vec<&str> = plain.iter().flat_map(|p| p.split_whitespace()).collect();
            words.sort_unstable();
            words.dedup();
            for w in words {
                owners.by_word.entry(w.to_string()).or_default().push(i);
            }
            let at = [m.insertion_point.x, m.insertion_point.y];
            owners.texts.push((m.common.handle, squash(&plain.join("")), at, top.contains(&m.common.handle)));
        }
        owners
    }

    /// The multi-line text that has `line`, drawn at `at`; `in_block` when
    /// the line was drawn through a block insert.
    pub fn owner(&self, line: &str, at: [f64; 2], in_block: bool) -> Option<Handle> {
        let word = line.split_whitespace().max_by_key(|w| w.len())?;
        let squashed = squash(line);
        let candidates = self.by_word.get(word)?;
        let has = |&&i: &&u32| self.texts[i as usize].1.contains(&squashed);
        let pick = |prefer_top: bool| {
            candidates.iter().filter(has).filter(|&&i| self.texts[i as usize].3 == prefer_top).min_by(|&&a, &&b| {
                let d = |i: u32| {
                    let p = self.texts[i as usize].2;
                    (p[0] - at[0]).hypot(p[1] - at[1])
                };
                d(a).total_cmp(&d(b))
            })
        };
        // Outside blocks the nearest text outside blocks; in a block, a text
        // from a block (its position there is in block units, so any will do).
        pick(!in_block).or_else(|| pick(in_block)).map(|&i| self.texts[i as usize].0)
    }
}
