//! AV-17 — Sonification of Structure (eyes-free code navigation).
//!
//! Code has a shape, and shape can be heard. Indentation depth maps
//! onto a pentatonic pitch ladder (deeper = higher), bracket opens
//! and closes get signature motifs, and diagnostic severity becomes
//! timbre and length. A blind or eyes-free (phone-in-pocket) user
//! navigating by ear can *hear* nesting, block boundaries and trouble
//! — the same information sighted users get from indent guides.
//!
//! Pure mapping grammar only: hosts feed these cues to any audio
//! backend (terminal bell pitches aside, WebAudio via AG-UI, speech
//! synths). Nothing here plays a sound itself.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Timbre {
    Tone,
    Pulse,
    Chime,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cue {
    /// MIDI note number, 0..=127.
    pub midi: u8,
    pub timbre: Timbre,
    pub duration_ms: u32,
}

const PENTATONIC: [u8; 5] = [0, 2, 4, 7, 9];

/// Pitch for a nesting depth: climbs the pentatonic ladder, so every
/// octave up lands on a consonant scale tone.
pub fn cue_for_depth(depth: usize) -> Cue {
    let octave = (depth / 5) as u8;
    let step = PENTATONIC[depth % 5];
    Cue {
        midi: 60u8
            .saturating_add(octave.saturating_mul(12))
            .saturating_add(step),
        timbre: Timbre::Tone,
        duration_ms: 90,
    }
}

/// Bracket motifs: opens rise a fifth and chime; closes fall and pulse.
pub fn bracket_cue(open: bool) -> Cue {
    if open {
        Cue {
            midi: 67,
            timbre: Timbre::Chime,
            duration_ms: 70,
        }
    } else {
        Cue {
            midi: 55,
            timbre: Timbre::Pulse,
            duration_ms: 70,
        }
    }
}

/// Severity ladder: 0 = info, 1 = warning, >= 2 = error.
pub fn diagnostic_cue(severity: u32) -> Cue {
    match severity {
        0 => Cue {
            midi: 72,
            timbre: Timbre::Tone,
            duration_ms: 120,
        },
        1 => Cue {
            midi: 69,
            timbre: Timbre::Pulse,
            duration_ms: 200,
        },
        _ => Cue {
            midi: 64,
            timbre: Timbre::Chime,
            duration_ms: 320,
        },
    }
}

/// Shift a cue by semitones, clamped to the MIDI range.
pub fn transpose(cue: Cue, semitones: i32) -> Cue {
    Cue {
        midi: (cue.midi as i32 + semitones).clamp(0, 127) as u8,
        ..cue
    }
}

fn indent_depth(line: &str) -> usize {
    let mut tabs = 0usize;
    let mut spaces = 0usize;
    for ch in line.chars() {
        match ch {
            '\t' => tabs += 1,
            ' ' => spaces += 1,
            _ => break,
        }
    }
    tabs + spaces / 4
}

/// One depth cue per non-blank line: the audible skeleton of a buffer,
/// playable top-to-bottom as a structural melody.
pub fn sonify(lines: &[&str]) -> Vec<Cue> {
    lines
        .iter()
        .filter(|line| !line.trim().is_empty())
        .map(|line| cue_for_depth(indent_depth(line)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn depth_climbs_a_pentatonic_ladder() {
        let notes: Vec<u8> = (0..10).map(|d| cue_for_depth(d).midi).collect();
        assert_eq!(notes, vec![60, 62, 64, 67, 69, 72, 74, 76, 79, 81]);
        for pair in notes.windows(2) {
            assert!(pair[1] > pair[0]);
        }
    }

    #[test]
    fn sonify_skips_blank_lines_and_tracks_indent() {
        let cues = sonify(&["fn main() {", "    let x = 1;", "", "\t\tdeep();"]);
        assert_eq!(cues.len(), 3);
        assert_eq!(cues[0].midi, 60);
        assert_eq!(cues[1].midi, 62); // depth 1 (4 spaces)
        assert_eq!(cues[2].midi, 64); // depth 2 (2 tabs)
    }

    #[test]
    fn brackets_and_diagnostics_have_distinct_shapes() {
        assert_ne!(bracket_cue(true).midi, bracket_cue(false).midi);
        assert!(diagnostic_cue(2).duration_ms > diagnostic_cue(1).duration_ms);
        assert!(diagnostic_cue(1).duration_ms > diagnostic_cue(0).duration_ms);
    }

    #[test]
    fn transpose_clamps_to_midi_range() {
        assert_eq!(transpose(cue_for_depth(0), 500).midi, 127);
        assert_eq!(transpose(cue_for_depth(0), -500).midi, 0);
        assert_eq!(transpose(cue_for_depth(0), 12).midi, 72);
    }
}
