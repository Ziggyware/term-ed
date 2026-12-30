//! AV-51 — Error Translator (compiler output in plain language).
//!
//! Error messages are written for compiler authors. This module
//! translates the ones termed users actually hit — rustc error
//! codes, cargo failures, permission and connection problems,
//! test panics — into a plain summary, the probable cause, and one
//! concrete next action, with the diagnostic code and file:line
//! location extracted along the way. Rule-based and offline:
//! pattern families in priority order, first match wins, and the
//! honest default ("read the first error; later ones cascade") when
//! nothing matches. It explains; it does not fix (that is autofix's
//! job, and the agent's).
//!
//! This is **not** review/test feedback (in flight, agent loops):
//! the translator speaks to the human reading the terminal.

#[derive(Clone, Debug, PartialEq)]
pub struct Explanation {
    pub summary: String,
    pub hint: String,
    pub code: Option<String>,
    pub location: Option<String>,
}

struct Rule {
    needles: &'static [&'static str],
    summary: &'static str,
    hint: &'static str,
}

const RULES: &[Rule] = &[
    Rule {
        needles: &["E0308", "mismatched types", "expected type"],
        summary: "The compiler found a value of the wrong type here.",
        hint: "Check what type is expected against what is actually passed — look for an int where a float (or a String where a &str) belongs, and add an explicit conversion at the boundary.",
    },
    Rule {
        needles: &["E0425", "cannot find value", "cannot find function"],
        summary: "A name is used that the compiler cannot see.",
        hint: "Check the spelling, then whether it is imported or declared in this scope. Rust needs `use` imports and items defined before use in the same module tree.",
    },
    Rule {
        needles: &["E0599", "no method named", "no function or associated item"],
        summary: "That method or function does not exist on this type (in scope).",
        hint: "You may need a trait import (`use std::io::Write;` style), or the method may be named differently on this version. Search the docs for the type's method list.",
    },
    Rule {
        needles: &["E0382", "borrow of moved value", "value moved"],
        summary: "The value was moved away and then used again.",
        hint: "Clone it before the move (`.clone()`), borrow it (`&value`), or restructure so ownership flows to the last user.",
    },
    Rule {
        needles: &[
            "permission denied",
            "Permission denied",
            "Operation not permitted",
        ],
        summary: "The OS refused access to a file or port.",
        hint: "Check file ownership/permissions, whether a read-only filesystem or sandbox is in play, and whether another process already holds the port or file.",
    },
    Rule {
        needles: &["connection refused", "Connection refused"],
        summary: "Nothing is listening where the code tried to connect.",
        hint: "Start the service it expects (server, database, agent gateway), and check the host/port — a common cause is a stale port from a previous run.",
    },
    Rule {
        needles: &["404", "Not Found", "notfound"],
        summary: "Something asked for a resource that does not exist.",
        hint: "Check the URL or file path for typos, and confirm the server or directory actually contains that resource at that address.",
    },
    Rule {
        needles: &[
            "panicked at",
            "thread panicked",
            "SIGSEGV",
            "segmentation fault",
        ],
        summary: "The program crashed at runtime rather than failing to compile.",
        hint: "Read the backtrace top-down: the first frame in *your* code is where the bad state entered. Reproduce with the smallest input that crashes.",
    },
    Rule {
        needles: &["out of memory", "OutOfMemory", "OOM", "Killed"],
        summary: "The process ran out of memory and was stopped.",
        hint: "Look for accidental huge allocations (repeat counts, read-whole-file, unbounded caches) and lower batch sizes; add streaming where a whole dataset is loaded at once.",
    },
    Rule {
        needles: &[
            "No such file",
            "no such file",
            "file not found",
            "cannot find the file",
        ],
        summary: "A path the program needs does not exist.",
        hint: "Verify the working directory the tool runs from — relative paths resolve there, not beside your editor. Print the absolute path it tried.",
    },
    Rule {
        needles: &["error[E", "error[", "error:"],
        summary: "A compiler or tool diagnostic (unrecognised kind).",
        hint: "Read only the first error in full — later errors are usually cascades from it. The code in brackets (e.g. E0308) is searchable in the compiler docs.",
    },
];

/// Extract a rustc-style code like `E0308` from `error[E0308]: …`.
/// Scans every bracket group, so a leading `[INFO]` tag cannot hide
/// the real diagnostic code.
fn extract_code(message: &str) -> Option<String> {
    let mut search_from = 0usize;
    while let Some(rel) = message[search_from..].find('[') {
        let start = search_from + rel;
        let rest = &message[start + 1..];
        let code: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric())
            .collect();
        let valid = code.len() >= 2
            && code.starts_with('E')
            && code[1..].chars().all(|c| c.is_ascii_digit());
        if valid {
            return Some(code);
        }
        search_from = start + 1;
    }
    None
}

/// Extract a `file.rs:line` location, if pattern-shaped text appears.
fn extract_location(message: &str) -> Option<String> {
    let marker = ".rs:";
    let start = message.find(marker)?;
    let digits_start = start + marker.len();
    let digits_end = message[digits_start..]
        .find(|c: char| !c.is_ascii_digit())
        .map(|offset| digits_start + offset)
        .unwrap_or(message.len());
    if digits_end == digits_start {
        return None;
    }
    let line = &message[digits_start..digits_end];
    let mut file_start = start;
    while file_start > 0 {
        let prev = message[..file_start].chars().last().unwrap();
        if prev.is_whitespace() || prev == '\'' || prev == '"' {
            break;
        }
        file_start -= prev.len_utf8();
    }
    // Include the ".rs" itself: file_start..start is the stem chain;
    // rebuild as stem + ".rs:<line>".
    let stem = &message[file_start..start];
    let file = stem.rsplit('/').next().unwrap_or(stem);
    Some(format!("{file}.rs:{line}"))
}

/// Translate one diagnostic message into plain language.
pub fn explain(message: &str) -> Explanation {
    let code = extract_code(message);
    let location = extract_location(message);
    for rule in RULES {
        if rule.needles.iter().any(|needle| message.contains(needle)) {
            return Explanation {
                summary: rule.summary.to_string(),
                hint: rule.hint.to_string(),
                code,
                location,
            };
        }
    }
    let first_line = message.lines().next().unwrap_or("").trim();
    Explanation {
        summary: format!("Unrecognised diagnostic: {first_line}"),
        hint: "Read the first error in full and fix that one first — the rest usually cascade from it. If it keeps recurring, copy the exact message into the agent to investigate.".to_string(),
        code,
        location,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rustc_type_errors_translate_with_code_and_location() {
        let message =
            "error[E0308]: mismatched types\n  --> src/main.rs:42:5\n   | expected integer";
        let explained = explain(message);
        assert_eq!(explained.code.as_deref(), Some("E0308"));
        assert_eq!(explained.location.as_deref(), Some("main.rs:42"));
        assert!(explained.summary.contains("wrong type"));
        assert!(explained.hint.contains("conversion"));
    }

    #[test]
    fn environment_errors_get_actionable_hints() {
        let denied = explain("cp: cannot open 'x': Permission denied");
        assert!(denied.summary.contains("refused access"));
        assert!(denied.hint.contains("ownership"));

        let refused = explain("curl: Connection refused by peer");
        assert!(refused.summary.contains("Nothing is listening"));
        assert!(refused.hint.contains("Start the service"));
    }

    #[test]
    fn crashes_and_missing_files_are_recognised() {
        assert!(
            explain("thread panicked at src/lib.rs:9")
                .summary
                .contains("crashed")
        );
        assert!(
            explain("open failed: No such file or directory")
                .summary
                .contains("does not exist")
        );
        assert!(
            explain("the process was OOM Killed")
                .summary
                .contains("memory")
        );
    }

    #[test]
    fn unknown_diagnostics_still_get_a_strategy() {
        let explained = explain("weird-widget exploded mysteriously");
        assert!(explained.summary.contains("Unrecognised"));
        assert!(explained.hint.contains("first error"));
        assert_eq!(explained.code, None);
    }
}
