use super::*;

/// Tool-loop guard (Michael, 2026-12-31): reading many DIFFERENT files
/// in a row is normal work and must never trip this. It trips only when
/// the SAME file is read repeatedly in a row AND the read ranges
/// overlap — the same data read over and over. Non-overlapping reads of
/// the same file (different sections) reset the streak, as does reading
/// any different file. A whole-file read overlaps every range.
#[derive(Default)]
pub(super) struct ReadLoopGuard {
    file: Option<String>,
    start: u64,
    end: u64,
    streak: u32,
}

const READ_LOOP_LIMIT: u32 = 5;

impl ReadLoopGuard {
    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }

    /// Record one read target; returns Some(reason) when the streak of
    /// consecutive overlapping re-reads of the same file hits the limit.
    pub(super) fn record(&mut self, file: &str, start: u64, end: u64) -> Option<String> {
        let overlaps = self.file.as_deref() == Some(file)
            && start <= self.end
            && self.start <= end;
        if overlaps {
            self.streak += 1;
            self.start = self.start.min(start);
            self.end = self.end.max(end);
        } else {
            self.file = Some(file.to_string());
            self.start = start;
            self.end = end;
            self.streak = 1;
        }
        if self.streak >= READ_LOOP_LIMIT {
            let range = if self.start <= 1 && self.end == u64::MAX {
                "the whole file".to_string()
            } else if self.end == u64::MAX {
                format!("lines {}-end", self.start)
            } else {
                format!("lines {}-{}", self.start, self.end)
            };
            Some(format!(
                "the model read the same file ({file}, {range}) {} times in a row with overlapping ranges",
                self.streak
            ))
        } else {
            None
        }
    }
}

/// Read targets of a read-only tool call: (file, start_line, end_line).
/// Whole-file/directory reads use 1..=u64::MAX so they overlap any range
/// of the same target. Non-file read-only tools use their exact call as
/// the target, so only identical consecutive calls can ever streak.
pub(super) fn read_targets(name: &str, args: &Value) -> Vec<(String, u64, u64)> {
    let start = args.get("start_line").and_then(Value::as_u64).unwrap_or(1).max(1);
    let end = args.get("end_line").and_then(Value::as_u64).unwrap_or(u64::MAX);
    match name {
        "read_file" => vec![(
            args.get("path").and_then(Value::as_str).unwrap_or_default().to_string(),
            start,
            end,
        )],
        "read_files" => args
            .get("paths")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(|path| (path.to_string(), start, end))
                    .collect()
            })
            .unwrap_or_default(),
        "list_files" => vec![(
            format!(
                "dir:{}",
                args.get("path").and_then(Value::as_str).unwrap_or(".")
            ),
            1,
            u64::MAX,
        )],
        _ => vec![(format!("{name}:{args}"), 1, u64::MAX)],
    }
}
