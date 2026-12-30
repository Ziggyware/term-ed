//! AV-77 — Incident Log Compressor.
//!
//! During an incident the log is ten thousand lines of the same three
//! messages. This core compresses raw lines into a minute-by-minute
//! timeline: leading timestamps (`HH:MM:SS`, ISO `…THH:MM…`, or a bare
//! minute counter) are parsed, digit runs in the message are normalised
//! to `#` so `timeout after 3000ms` and `timeout after 5000ms` merge,
//! and identical (minute, template) lines collapse into counted bursts.
//! Lines without timestamps inherit the previous minute (or 0).
//! The host renders the timeline; this core only compresses it.
//!
//! This is **not** the error translator (AV-51): that explains one
//! diagnostic; this compresses a whole incident log into a timeline.

use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimelineBurst {
    pub minute: u64,
    pub template: String,
    pub count: usize,
    pub first_line: String,
}

fn parse_clock(token: &str) -> Option<u64> {
    // HH:MM:SS or HH:MM
    let parts: Vec<&str> = token.split(':').collect();
    if (parts.len() == 2 || parts.len() == 3)
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
    {
        let hours: u64 = parts[0].parse().ok()?;
        let minutes: u64 = parts[1].parse().ok()?;
        return Some(hours.saturating_mul(60).saturating_add(minutes));
    }
    // ISO timestamps: take the clock after the 'T'.
    if let Some(clock) = token.split('T').nth(1) {
        return parse_clock(clock.trim_end_matches('Z'));
    }
    // Bare minute counter.
    if !token.is_empty() && token.chars().all(|c| c.is_ascii_digit()) {
        return token.parse().ok();
    }
    None
}

fn template_of(message: &str) -> String {
    let mut out = String::new();
    let mut in_digits = false;
    for c in message.chars() {
        if c.is_ascii_digit() {
            if !in_digits {
                out.push('#');
                in_digits = true;
            }
        } else {
            in_digits = false;
            out.push(c);
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Compress log `lines` into counted (minute, template) bursts, ordered
/// by minute, then count descending, then template.
pub fn compress(lines: &[&str]) -> Vec<TimelineBurst> {
    let mut groups: BTreeMap<(u64, String), TimelineBurst> = BTreeMap::new();
    let mut minute: u64 = 0;
    for line in lines {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut message = trimmed;
        if let Some((first, rest)) = trimmed.split_once(char::is_whitespace)
            && let Some(parsed) = parse_clock(first)
        {
            minute = parsed;
            message = rest.trim();
        }
        let template = template_of(message);
        let key = (minute, template.clone());
        let burst = groups.entry(key).or_insert_with(|| TimelineBurst {
            minute,
            template: template.clone(),
            count: 0,
            first_line: trimmed.to_string(),
        });
        burst.count += 1;
    }
    let mut bursts: Vec<TimelineBurst> = groups.into_values().collect();
    bursts.sort_by(|a, b| {
        a.minute
            .cmp(&b.minute)
            .then_with(|| b.count.cmp(&a.count))
            .then_with(|| a.template.cmp(&b.template))
    });
    bursts
}

/// The minute with the most log lines (earliest wins ties).
pub fn peak_minute(lines: &[&str]) -> Option<u64> {
    let bursts = compress(lines);
    bursts
        .iter()
        .fold(None::<(u64, usize)>, |best, burst| {
            let total = bursts
                .iter()
                .filter(|b| b.minute == burst.minute)
                .map(|b| b.count)
                .sum::<usize>();
            match best {
                Some((_, best_total)) if total <= best_total => best,
                _ => Some((burst.minute, total)),
            }
        })
        .map(|(minute, _)| minute)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_messages_collapse_into_counted_bursts() {
        let lines = [
            "12:00:05 connection timeout after 3000ms",
            "12:00:41 connection timeout after 5000ms",
            "12:01:02 retrying request 42",
            "12:01:20 retrying request 43",
            "12:01:59 recovered",
        ];
        let bursts = compress(&lines);
        assert_eq!(bursts.len(), 3);
        assert_eq!(bursts[0].minute, 720);
        assert_eq!(bursts[0].template, "connection timeout after #ms");
        assert_eq!(bursts[0].count, 2);
        assert_eq!(bursts[1].count, 2);
        assert_eq!(peak_minute(&lines), Some(721));
    }

    #[test]
    fn untimestamped_lines_inherit_the_previous_minute() {
        let lines = ["2026-01-01T09:30:00 boom 1", "stack line without clock"];
        let bursts = compress(&lines);
        assert_eq!(bursts.len(), 2);
        assert!(bursts.iter().all(|b| b.minute == 570));
    }

    #[test]
    fn bare_minute_counters_and_empty_input_are_safe() {
        assert!(compress(&[]).is_empty());
        assert_eq!(peak_minute(&[]), None);
        let bursts = compress(&["7 first", "8 second"]);
        assert_eq!(
            bursts.iter().map(|b| b.minute).collect::<Vec<_>>(),
            vec![7, 8]
        );
    }
}
