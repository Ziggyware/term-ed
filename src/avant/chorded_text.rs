//! AV-79 — Chorded Text Engine.
//!
//! On a phone keyboard or a one-handed pad, pressing keys *together*
//! can type what taps cannot: a chord of simultaneous keys maps to a
//! character or command. This core owns the chord logic — layout lookup
//! over sorted key sets, batch decoding of simultaneous presses, and a
//! live decoder that accumulates keys pressed since the last release
//! and emits when the whole chord lifts. Unmapped chords are reported,
//! never silently swallowed, so a host can teach or flash them.
//!
//! This is **not** the gesture pad (AV-43): strokes draw shapes; chords
//! hold keys. And not the keymap planner (AV-42), which plans named
//! editor commands — this types text.

use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Default)]
pub struct ChordLayout {
    map: BTreeMap<Vec<String>, String>,
}

fn normalize(keys: &[&str]) -> Vec<String> {
    let mut set: BTreeSet<String> = keys.iter().map(|k| k.to_string()).collect();
    set.remove("");
    set.into_iter().collect()
}

impl ChordLayout {
    /// Build from `(keys, output)` pairs. Key order and duplicates in a
    /// chord are normalised away; empty chords are ignored.
    pub fn new(entries: Vec<(Vec<&str>, &str)>) -> Self {
        let mut map = BTreeMap::new();
        for (keys, output) in entries {
            let key = normalize(&keys);
            if !key.is_empty() && !output.is_empty() {
                map.entry(key).or_insert_with(|| output.to_string());
            }
        }
        Self { map }
    }

    pub fn lookup(&self, keys: &[&str]) -> Option<&str> {
        let key = normalize(keys);
        self.map.get(&key).map(|s| s.as_str())
    }

    /// First chord (in sorted-key order) producing `output`.
    pub fn chord_for(&self, output: &str) -> Option<Vec<String>> {
        self.map
            .iter()
            .find(|(_, value)| value.as_str() == output)
            .map(|(keys, _)| keys.clone())
    }
}

/// Decode simultaneous presses: `(typed_text, unmapped_chords)`.
pub fn decode_presses(layout: &ChordLayout, presses: &[Vec<&str>]) -> (String, Vec<Vec<String>>) {
    let mut text = String::new();
    let mut unmapped = Vec::new();
    for press in presses {
        match layout.lookup(press) {
            Some(output) => text.push_str(output),
            None => unmapped.push(normalize(press)),
        }
    }
    (text, unmapped)
}

/// Live decoder: feed key down/up events; emits the chord's output when
/// the last held key lifts.
#[derive(Clone, Debug)]
pub struct ChordDecoder {
    layout: ChordLayout,
    held: BTreeSet<String>,
    pressed: BTreeSet<String>,
    pub output: String,
    pub unmapped: Vec<Vec<String>>,
}

impl ChordDecoder {
    pub fn new(layout: ChordLayout) -> Self {
        Self {
            layout,
            held: BTreeSet::new(),
            pressed: BTreeSet::new(),
            output: String::new(),
            unmapped: Vec::new(),
        }
    }

    /// Returns the emitted text when a chord completes on this event.
    pub fn press(&mut self, key: &str, down: bool) -> Option<String> {
        if key.is_empty() {
            return None;
        }
        if down {
            self.held.insert(key.to_string());
            self.pressed.insert(key.to_string());
            return None;
        }
        self.held.remove(key);
        if !self.held.is_empty() || self.pressed.is_empty() {
            return None;
        }
        // BTreeSet has no `drain`; take + into_iter keeps sorted order.
        let chord: Vec<String> = std::mem::take(&mut self.pressed).into_iter().collect();
        let refs: Vec<&str> = chord.iter().map(|s| s.as_str()).collect();
        match self.layout.lookup(&refs) {
            Some(output) => {
                let output = output.to_string();
                self.output.push_str(&output);
                Some(output)
            }
            None => {
                self.unmapped.push(chord);
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout() -> ChordLayout {
        ChordLayout::new(vec![
            (vec!["a"], "a"),
            (vec!["b"], "b"),
            (vec!["a", "b"], "ab"),
            (vec!["a", "b", "c"], " "),
        ])
    }

    #[test]
    fn simultaneous_presses_decode_and_report_misses() {
        let (text, unmapped) = decode_presses(
            &layout(),
            &[vec!["a"], vec!["b", "a"], vec!["x"], vec!["c", "b", "a"]],
        );
        assert_eq!(text, "aab ");
        assert_eq!(unmapped, vec![vec!["x".to_string()]]);
    }

    #[test]
    fn lookup_is_order_insensitive_and_reverse_lookup_works() {
        let layout = layout();
        assert_eq!(layout.lookup(&["b", "a"]), Some("ab"));
        assert_eq!(layout.chord_for(" ").unwrap(), vec!["a", "b", "c"]);
        assert_eq!(layout.chord_for("?"), None);
    }

    #[test]
    fn live_decoder_emits_when_the_chord_lifts() {
        let mut decoder = ChordDecoder::new(layout());
        assert_eq!(decoder.press("a", true), None);
        assert_eq!(decoder.press("b", true), None);
        assert_eq!(decoder.press("a", false), None);
        assert_eq!(decoder.press("b", false), Some("ab".to_string()));
        assert_eq!(decoder.output, "ab");
        // A chord with no mapping is reported, not dropped.
        decoder.press("z", true);
        assert_eq!(decoder.press("z", false), None);
        assert_eq!(decoder.unmapped, vec![vec!["z".to_string()]]);
    }
}
