//! Data table view: delimited-text and JSONL parsing plus tabular
//! operations (sort, filter, column statistics, aligned rendering).
//!
//! Shared-core subsystem: both the TUI and the desktop surface consume
//! [`Table`] and its view-model helpers; neither surface re-implements
//! parsing or statistics. std-only apart from `serde_json` for JSONL.

use std::cmp::Ordering;
use std::collections::HashSet;

/// A rectangular table of string cells with a header row.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Table {
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

/// Summary statistics for one column.
#[derive(Debug, Clone, PartialEq)]
pub struct ColumnStats {
    pub count: usize,
    pub empty: usize,
    pub numeric: usize,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub mean: Option<f64>,
    pub distinct: usize,
}

impl ColumnStats {
    /// One-line human summary, e.g.
    /// `price: 12 rows, 1 empty, 11 numeric, min 2.50, max 99.00, mean 40.25, 9 distinct`.
    pub fn summary(&self, header: &str) -> String {
        let mut out = format!(
            "{}: {} rows, {} empty, {} numeric",
            header, self.count, self.empty, self.numeric
        );
        if let (Some(min), Some(max), Some(mean)) = (self.min, self.max, self.mean) {
            out.push_str(&format!(", min {min:.2}, max {max:.2}, mean {mean:.2}"));
        }
        out.push_str(&format!(", {} distinct", self.distinct));
        out
    }
}

/// Candidate delimiters, in preference order for ties.
const DELIMITERS: [char; 4] = [',', '\t', ';', '|'];

/// Pick the most consistent delimiter among `, \t ; |` across the first
/// few non-empty lines. Consistency means: present in (nearly) every line
/// with a stable per-line count; more fields wins ties. Defaults to `,`.
pub fn infer_delimiter(text: &str) -> char {
    let lines: Vec<&str> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .take(10)
        .collect();
    if lines.is_empty() {
        return ',';
    }
    let mut best: Option<(char, i64)> = None;
    for &delim in &DELIMITERS {
        let counts: Vec<i64> = lines
            .iter()
            .map(|l| count_unquoted(l, delim) as i64)
            .collect();
        let total: i64 = counts.iter().sum();
        if total == 0 {
            continue;
        }
        let present = counts.iter().filter(|&&c| c > 0).count() as i64;
        let min = *counts.iter().min().unwrap_or(&0);
        let max = *counts.iter().max().unwrap_or(&0);
        // Score: presence across lines dominates, then a high stable floor
        // count, then total fields; variance is penalized.
        let score = present * 1000 + min * 100 + total - (max - min) * 10;
        if best.map_or(true, |(_, s)| score > s) {
            best = Some((delim, score));
        }
    }
    best.map(|(d, _)| d).unwrap_or(',')
}

/// Count delimiter occurrences outside double-quoted fields on one line.
fn count_unquoted(line: &str, delim: char) -> usize {
    let mut count = 0;
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                if in_quotes && chars.peek() == Some(&'"') {
                    chars.next();
                } else {
                    in_quotes = !in_quotes;
                }
            }
            c if c == delim && !in_quotes => count += 1,
            _ => {}
        }
    }
    count
}

/// Parse delimited text (CSV/TSV/…) with proper quoted fields:
/// `""` escapes a quote inside a quoted field, and quoted fields may
/// embed the delimiter and newlines. The first row is always the header
/// row. Ragged rows are padded with empty strings or truncated to the
/// header width. Empty input yields an empty table.
pub fn parse_delimited(text: &str, delim: char) -> Table {
    let records = parse_records(text, delim);
    let mut iter = records.into_iter();
    let headers = match iter.next() {
        Some(h) => h,
        None => return Table::default(),
    };
    let width = headers.len();
    let rows = iter
        .map(|mut row| {
            row.truncate(width);
            row.resize(width, String::new());
            row
        })
        .collect();
    Table { headers, rows }
}

/// Split delimited text into records of fields, honouring quotes.
/// Blank lines (a single empty field from an empty line) are skipped,
/// except that a trailing newline never produces a phantom record.
fn parse_records(text: &str, delim: char) -> Vec<Vec<String>> {
    let mut records: Vec<Vec<String>> = Vec::new();
    let mut field = String::new();
    let mut record: Vec<String> = Vec::new();
    let mut in_quotes = false;
    let mut field_quoted = false;
    let mut chars = text.chars().peekable();
    // Whether the current record has seen any input at all.
    let mut record_started = false;

    let finish_record = |records: &mut Vec<Vec<String>>,
                         record: &mut Vec<String>,
                         field: &mut String,
                         started: &mut bool| {
        record.push(std::mem::take(field));
        let blank = record.len() == 1 && record[0].is_empty();
        if !blank {
            records.push(std::mem::take(record));
        } else {
            record.clear();
        }
        *started = false;
    };

    while let Some(c) = chars.next() {
        if in_quotes {
            match c {
                '"' => {
                    if chars.peek() == Some(&'"') {
                        chars.next();
                        field.push('"');
                    } else {
                        in_quotes = false;
                    }
                }
                _ => field.push(c),
            }
            continue;
        }
        match c {
            '"' if field.is_empty() && !field_quoted => {
                in_quotes = true;
                field_quoted = true;
                record_started = true;
            }
            c if c == delim => {
                record.push(std::mem::take(&mut field));
                field_quoted = false;
                record_started = true;
            }
            '\n' => {
                finish_record(&mut records, &mut record, &mut field, &mut record_started);
                field_quoted = false;
            }
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                finish_record(&mut records, &mut record, &mut field, &mut record_started);
                field_quoted = false;
            }
            _ => {
                field.push(c);
                record_started = true;
            }
        }
    }
    if record_started || !field.is_empty() || !record.is_empty() {
        finish_record(&mut records, &mut record, &mut field, &mut record_started);
    }
    records
}

/// Parse JSON Lines: each non-empty line must be a JSON object. Headers
/// are the union of keys in first-seen order; missing keys become empty
/// cells. String values are used raw, all other values are stringified
/// as compact JSON. A non-object (or unparsable) line is an error naming
/// the 1-based line number.
pub fn parse_jsonl(text: &str) -> Result<Table, String> {
    let mut headers: Vec<String> = Vec::new();
    let mut objects: Vec<serde_json::Map<String, serde_json::Value>> = Vec::new();
    for (idx, line) in text.lines().enumerate() {
        let line_no = idx + 1;
        if line.trim().is_empty() {
            continue;
        }
        let value: serde_json::Value =
            serde_json::from_str(line).map_err(|e| format!("line {line_no}: invalid JSON: {e}"))?;
        let obj = match value {
            serde_json::Value::Object(map) => map,
            _ => return Err(format!("line {line_no}: expected a JSON object")),
        };
        for key in obj.keys() {
            if !headers.contains(key) {
                headers.push(key.clone());
            }
        }
        objects.push(obj);
    }
    let rows = objects
        .iter()
        .map(|obj| {
            headers
                .iter()
                .map(|h| match obj.get(h) {
                    None => String::new(),
                    Some(serde_json::Value::String(s)) => s.clone(),
                    Some(other) => other.to_string(),
                })
                .collect()
        })
        .collect();
    Ok(Table { headers, rows })
}

impl Table {
    /// `(rows, cols)` — data rows (excluding headers) by column count.
    pub fn shape(&self) -> (usize, usize) {
        (self.rows.len(), self.headers.len())
    }

    /// Stable sort by a column. When both cells parse as `f64` the
    /// comparison is numeric, otherwise case-insensitive lexicographic.
    /// Out-of-range columns are a no-op.
    pub fn sort_by(&mut self, col: usize, descending: bool) {
        if col >= self.headers.len() {
            return;
        }
        self.rows.sort_by(|a, b| {
            let ord = compare_cells(cell(a, col), cell(b, col));
            if descending { ord.reverse() } else { ord }
        });
    }

    /// Rows where any cell contains `query` (case-insensitive).
    /// An empty query returns a clone of the whole table.
    pub fn filter(&self, query: &str) -> Table {
        if query.is_empty() {
            return self.clone();
        }
        let needle = query.to_lowercase();
        let rows = self
            .rows
            .iter()
            .filter(|row| row.iter().any(|c| c.to_lowercase().contains(&needle)))
            .cloned()
            .collect();
        Table {
            headers: self.headers.clone(),
            rows,
        }
    }

    /// Statistics for one column. Out-of-range columns yield zeroed stats.
    pub fn column_stats(&self, col: usize) -> ColumnStats {
        let mut stats = ColumnStats {
            count: 0,
            empty: 0,
            numeric: 0,
            min: None,
            max: None,
            mean: None,
            distinct: 0,
        };
        if col >= self.headers.len() {
            return stats;
        }
        let mut seen: HashSet<&str> = HashSet::new();
        let mut sum = 0.0f64;
        for row in &self.rows {
            let value = cell(row, col);
            stats.count += 1;
            seen.insert(value);
            if value.trim().is_empty() {
                stats.empty += 1;
                continue;
            }
            if let Ok(n) = value.trim().parse::<f64>() {
                if n.is_finite() {
                    stats.numeric += 1;
                    sum += n;
                    stats.min = Some(stats.min.map_or(n, |m: f64| m.min(n)));
                    stats.max = Some(stats.max.map_or(n, |m: f64| m.max(n)));
                }
            }
        }
        stats.distinct = seen.len();
        if stats.numeric > 0 {
            stats.mean = Some(sum / stats.numeric as f64);
        }
        stats
    }

    /// Aligned plain-text table: header row, `-` separator row, then up
    /// to `max_rows` data rows. Cells are capped at 32 characters with
    /// an ellipsis. When rows are truncated a `+N more rows` footer is
    /// appended. Newlines inside cells render as spaces.
    pub fn render(&self, max_rows: usize) -> String {
        if self.headers.is_empty() {
            return String::new();
        }
        let shown = self.rows.len().min(max_rows);
        let display: Vec<Vec<String>> = std::iter::once(&self.headers)
            .chain(self.rows[..shown].iter())
            .map(|row| {
                (0..self.headers.len())
                    .map(|c| cap_cell(cell(row, c)))
                    .collect()
            })
            .collect();
        let widths: Vec<usize> = (0..self.headers.len())
            .map(|c| {
                display
                    .iter()
                    .map(|row| row[c].chars().count())
                    .max()
                    .unwrap_or(0)
            })
            .collect();
        let format_row = |row: &[String]| -> String {
            row.iter()
                .enumerate()
                .map(|(c, v)| format!("{v:<width$}", width = widths[c]))
                .collect::<Vec<_>>()
                .join(" | ")
                .trim_end()
                .to_string()
        };
        let mut lines: Vec<String> = Vec::new();
        lines.push(format_row(&display[0]));
        lines.push(
            widths
                .iter()
                .map(|w| "-".repeat(*w))
                .collect::<Vec<_>>()
                .join("-+-"),
        );
        for row in &display[1..] {
            lines.push(format_row(row));
        }
        if self.rows.len() > shown {
            lines.push(format!("+{} more rows", self.rows.len() - shown));
        }
        lines.join("\n")
    }
}

fn cell(row: &[String], col: usize) -> &str {
    row.get(col).map(|s| s.as_str()).unwrap_or("")
}

fn compare_cells(a: &str, b: &str) -> Ordering {
    let (a, b) = (a.trim(), b.trim());
    if let (Ok(x), Ok(y)) = (a.parse::<f64>(), b.parse::<f64>()) {
        if x.is_finite() && y.is_finite() {
            return x.partial_cmp(&y).unwrap_or(Ordering::Equal);
        }
    }
    a.to_lowercase().cmp(&b.to_lowercase())
}

/// Flatten newlines and cap at 32 characters with an ellipsis.
fn cap_cell(value: &str) -> String {
    let flat: String = value
        .chars()
        .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
        .collect();
    if flat.chars().count() <= 32 {
        flat
    } else {
        let head: String = flat.chars().take(31).collect();
        format!("{head}…")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn infer_comma() {
        assert_eq!(infer_delimiter("a,b,c\n1,2,3\n4,5,6"), ',');
    }

    #[test]
    fn infer_tab_semicolon_pipe() {
        assert_eq!(infer_delimiter("a\tb\tc\n1\t2\t3"), '\t');
        assert_eq!(infer_delimiter("a;b;c\n1;2;3"), ';');
        assert_eq!(infer_delimiter("a|b|c\n1|2|3"), '|');
    }

    #[test]
    fn infer_defaults_and_ignores_quoted() {
        assert_eq!(infer_delimiter(""), ',');
        assert_eq!(infer_delimiter("single\ncolumn"), ',');
        // Commas only inside quotes; semicolons are the real delimiter.
        assert_eq!(infer_delimiter("a;\"x,y\"\n1;\"p,q\""), ';');
    }

    #[test]
    fn parse_basic_and_ragged() {
        let t = parse_delimited("a,b,c\n1,2\n3,4,5,6\n", ',');
        assert_eq!(t.headers, vec!["a", "b", "c"]);
        assert_eq!(t.rows[0], vec!["1", "2", ""]);
        assert_eq!(t.rows[1], vec!["3", "4", "5"]);
        assert_eq!(t.shape(), (2, 3));
    }

    #[test]
    fn parse_quoted_fields() {
        let t = parse_delimited("name,note\n\"Doe, Jane\",\"said \"\"hi\"\"\ntwice\"", ',');
        assert_eq!(t.rows[0][0], "Doe, Jane");
        assert_eq!(t.rows[0][1], "said \"hi\"\ntwice");
    }

    #[test]
    fn parse_empty_and_crlf() {
        assert_eq!(parse_delimited("", ',').shape(), (0, 0));
        let t = parse_delimited("a,b\r\n1,2\r\n", ',');
        assert_eq!(t.rows, vec![vec!["1".to_string(), "2".to_string()]]);
    }

    #[test]
    fn jsonl_union_headers_and_stringify() {
        let t = parse_jsonl("{\"a\":1,\"b\":\"x\"}\n{\"b\":\"y\",\"c\":true}\n").unwrap();
        assert_eq!(t.headers, vec!["a", "b", "c"]);
        assert_eq!(t.rows[0], vec!["1", "x", ""]);
        assert_eq!(t.rows[1], vec!["", "y", "true"]);
    }

    #[test]
    fn jsonl_errors_name_line() {
        let err = parse_jsonl("{\"a\":1}\n[1,2]").unwrap_err();
        assert!(err.contains("line 2"), "{err}");
        let err = parse_jsonl("not json").unwrap_err();
        assert!(err.contains("line 1"), "{err}");
    }

    #[test]
    fn sort_numeric_aware_and_descending() {
        let mut t = parse_delimited("n,label\n10,ten\n2,two\n1,one", ',');
        t.sort_by(0, false);
        let labels: Vec<&str> = t.rows.iter().map(|r| r[1].as_str()).collect();
        assert_eq!(labels, vec!["one", "two", "ten"]);
        t.sort_by(1, true);
        let labels: Vec<&str> = t.rows.iter().map(|r| r[1].as_str()).collect();
        assert_eq!(labels, vec!["two", "ten", "one"]);
        t.sort_by(99, false); // no-op, no panic
    }

    #[test]
    fn sort_is_stable_and_case_insensitive() {
        let mut t = parse_delimited("k,v\nB,1\na,2\nb,3", ',');
        t.sort_by(0, false);
        let vs: Vec<&str> = t.rows.iter().map(|r| r[1].as_str()).collect();
        assert_eq!(vs, vec!["2", "1", "3"]);
    }

    #[test]
    fn filter_case_insensitive_and_empty() {
        let t = parse_delimited("name,city\nAda,London\nGrace,NYC", ',');
        assert_eq!(t.filter("london").rows.len(), 1);
        assert_eq!(t.filter("").rows.len(), 2);
        assert_eq!(t.filter("zzz").rows.len(), 0);
        assert_eq!(t.filter("ada").headers, t.headers);
    }

    #[test]
    fn column_stats_numeric() {
        let t = parse_delimited("v,w\n1,a\n2,b\n,c\n4,d\nx,e\n2,f", ',');
        let s = t.column_stats(0);
        assert_eq!(s.count, 6);
        assert_eq!(s.empty, 1);
        assert_eq!(s.numeric, 4);
        assert_eq!(s.min, Some(1.0));
        assert_eq!(s.max, Some(4.0));
        assert_eq!(s.mean, Some(2.25));
        assert_eq!(s.distinct, 5);
        assert!(s.summary("v").contains("mean 2.25"));
    }

    #[test]
    fn column_stats_out_of_range() {
        let t = parse_delimited("a\n1", ',');
        let s = t.column_stats(5);
        assert_eq!(s.count, 0);
        assert_eq!(s.mean, None);
    }

    #[test]
    fn render_aligned_truncates_and_caps() {
        let long = "x".repeat(50);
        let text = format!("a,b\n1,{long}\n2,short\n3,more");
        let t = parse_delimited(&text, ',');
        let out = t.render(2);
        let lines: Vec<&str> = out.lines().collect();
        assert!(lines[0].starts_with("a | b"), "{out}");
        assert!(lines[1].contains("-+-"), "{out}");
        assert!(out.contains('…'), "{out}");
        assert!(!out.contains(&long), "{out}");
        assert_eq!(lines.last().unwrap(), &"+1 more rows");
        assert_eq!(Table::default().render(5), "");
    }
}
