//! AV-22 — Constrained-Decoding Mask Compiler.
//!
//! termed's default local model is a 0.5B coder: its free-form output
//! routinely breaks the structured formats the agent depends on
//! (AEP patch lines, tool-call JSON). Rather than sampling and
//! hoping, this compiler turns a grammar into a DFA and, per state,
//! the set of characters (or token ids) that may legally come next —
//! the mask a guided-decoding runtime applies at every step. The
//! host feeds `vocab_mask` outputs to its sampler; the model then
//! *cannot* emit an unparseable line, however small it is.
//!
//! This is **not** adaptive sampling (in flight): sampling chooses
//! among legal continuations; masks define legality itself.

use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Matcher {
    Any,
    Digit,
    Lower,
    Upper,
    AlphaNum,
    Whitespace,
    OneOf(char),
    AnyOf(&'static str),
}

impl Matcher {
    pub fn matches(&self, c: char) -> bool {
        match self {
            Matcher::Any => true,
            Matcher::Digit => c.is_ascii_digit(),
            Matcher::Lower => c.is_ascii_lowercase(),
            Matcher::Upper => c.is_ascii_uppercase(),
            Matcher::AlphaNum => c.is_ascii_alphanumeric(),
            Matcher::Whitespace => c.is_whitespace(),
            Matcher::OneOf(want) => c == *want,
            Matcher::AnyOf(set) => set.contains(c),
        }
    }

    /// Inclusive character ranges this matcher accepts, sorted.
    pub fn ranges(&self) -> Vec<(char, char)> {
        match self {
            Matcher::Any => vec![('\0', '\u{10FFFF}')],
            Matcher::Digit => vec![('0', '9')],
            Matcher::Lower => vec![('a', 'z')],
            Matcher::Upper => vec![('A', 'Z')],
            Matcher::AlphaNum => vec![('A', 'Z'), ('a', 'z'), ('0', '9')],
            Matcher::Whitespace => vec![('\t', '\t'), ('\n', '\n'), (' ', ' ')],
            Matcher::OneOf(c) => vec![(*c, *c)],
            Matcher::AnyOf(set) => {
                let mut ranges: Vec<(char, char)> =
                    set.chars().map(|c| (c, c)).collect();
                ranges.sort();
                ranges.dedup();
                ranges
            }
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct DfaBuilder {
    transitions: Vec<(usize, Matcher, usize)>,
    num_states: usize,
    accepting: BTreeSet<usize>,
}

impl DfaBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn new_state(&mut self) -> usize {
        let id = self.num_states;
        self.num_states += 1;
        id
    }

    /// Add a transition. Matchers out of one state must not overlap
    /// (the DFA is deterministic; first sorted match wins).
    pub fn on(&mut self, from: usize, matcher: Matcher, to: usize) {
        self.transitions.push((from, matcher, to));
    }

    pub fn accept(&mut self, state: usize) {
        self.accepting.insert(state);
    }

    pub fn build(self, start: usize) -> Dfa {
        let mut transitions = self.transitions;
        transitions.sort();
        // Keep the first matcher per (from, matcher) pair only.
        transitions.dedup_by(|a, b| a.0 == b.0 && a.1 == b.1);
        Dfa {
            transitions: transitions
                .into_iter()
                .map(|(from, matcher, to)| ((from, matcher), to))
                .collect(),
            start,
            accepting: self.accepting,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Dfa {
    transitions: BTreeMap<(usize, Matcher), usize>,
    start: usize,
    accepting: BTreeSet<usize>,
}

impl Dfa {
    pub fn start(&self) -> usize {
        self.start
    }

    pub fn is_accepting(&self, state: usize) -> bool {
        self.accepting.contains(&state)
    }

    /// Next state after consuming `c`, if legal from `state`.
    pub fn step(&self, state: usize, c: char) -> Option<usize> {
        self.transitions
            .iter()
            .filter(|((from, _), _)| *from == state)
            .find(|((_, matcher), _)| matcher.matches(c))
            .map(|(_, to)| *to)
    }

    /// Legal next characters from `state` as merged ranges.
    pub fn allowed_ranges(&self, state: usize) -> Vec<(char, char)> {
        let mut ranges: Vec<(char, char)> = Vec::new();
        for ((from, matcher), _) in &self.transitions {
            if *from == state {
                ranges.extend(matcher.ranges());
            }
        }
        ranges.sort();
        ranges.dedup();
        ranges
    }

    /// The guided-decoding mask: ids from `vocab` (token id,
    /// representative first char) whose emission is legal next.
    pub fn vocab_mask(&self, state: usize, vocab: &[(u32, char)]) -> Vec<u32> {
        vocab
            .iter()
            .filter(|(_, rep)| self.step(state, *rep).is_some())
            .map(|(id, _)| *id)
            .collect()
    }

    /// Run a whole string; true iff every char is legal and the
    /// final state accepts.
    pub fn accepts(&self, text: &str) -> bool {
        let mut state = self.start;
        for c in text.chars() {
            match self.step(state, c) {
                Some(next) => state = next,
                None => return false,
            }
        }
        self.is_accepting(state)
    }
}

/// DFA for termed AEP patch header lines:
/// `<op> <path>:<line>` where op ∈ `+ - !`, path is lowercase /
/// digit / `/ . _ -`, and line is one or more digits.
pub fn aep_header_dfa() -> Dfa {
    let mut b = DfaBuilder::new();
    let s0 = b.new_state();
    let s1 = b.new_state();
    let s2 = b.new_state();
    let s3 = b.new_state();
    let s4 = b.new_state();
    for op in ['+', '-', '!'] {
        b.on(s0, Matcher::OneOf(op), s1);
    }
    b.on(s1, Matcher::Whitespace, s2);
    for matcher in [
        Matcher::Lower,
        Matcher::Digit,
        Matcher::OneOf('/'),
        Matcher::OneOf('.'),
        Matcher::OneOf('_'),
        Matcher::OneOf('-'),
    ] {
        b.on(s2, matcher, s2);
    }
    b.on(s2, Matcher::OneOf(':'), s3);
    b.on(s3, Matcher::Digit, s4);
    b.on(s4, Matcher::Digit, s4);
    b.accept(s4);
    b.build(s0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aep_headers_accept_and_reject_precisely() {
        let dfa = aep_header_dfa();
        assert!(dfa.accepts("+ src/main.rs:420"));
        assert!(dfa.accepts("! a/b_c-d.rs:7"));
        assert!(!dfa.accepts("src/main.rs:420")); // missing op
        assert!(!dfa.accepts("+ src/main.rs:")); // no line number
        assert!(!dfa.accepts("+ SRC/main.rs:420")); // uppercase path
        assert!(!dfa.accepts("+ src/main.rs:42x")); // trailing junk
    }

    #[test]
    fn vocab_mask_only_offers_legal_tokens() {
        let dfa = aep_header_dfa();
        let vocab = [(1, '+'), (2, 'a'), (3, '-'), (4, ' ')]; 
        // At the start only ops are legal.
        assert_eq!(dfa.vocab_mask(dfa.start(), &vocab), vec![1, 3]);
    }

    #[test]
    fn allowed_ranges_cover_digit_states() {
        let dfa = aep_header_dfa();
        let mut state = dfa.start();
        for c in "+ a.rs:".chars() {
            state = dfa.step(state, c).unwrap();
        }
        assert!(dfa.allowed_ranges(state).contains(&('0', '9')));
    }
}
