//! Debug console core (shared): watch expressions, REPL history,
//! expression classification, variables-tree formatting, conditional
//! breakpoint validation, and logpoint interpolation.
//!
//! Surface-agnostic: the TUI and desktop debug panels both render from
//! these types and feed user input through the validators here. Nothing
//! in this module talks to a debug adapter — evaluating an expression is
//! the session driver's job (see `dap_session`); this module owns the
//! state around evaluation: which expressions are watched, what they
//! last evaluated to, what the user typed before, and whether an
//! expression is safe to send at all.
//!
//! Safety stance: watch expressions and breakpoint conditions are
//! re-evaluated by the adapter on every stop, so assignments and other
//! mutations are rejected there ([`validate_watch_expression`],
//! [`validate_conditional_breakpoint`]). The REPL is a place the user
//! explicitly drives, so classification still flags assignments but
//! [`validate_repl_input`] permits them.

use std::collections::HashSet;

// ---------------------------------------------------------------------------
// Expression classification
// ---------------------------------------------------------------------------

/// What shape an expression has, as far as the console cares.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ExpressionKind {
    /// Nothing but whitespace.
    Empty,
    /// A plain name: `count`.
    Identifier,
    /// A literal: `42`, `"text"`, `true`, `null`.
    Literal,
    /// Member access: `user.name`, `self->field`.
    MemberAccess,
    /// Index access: `items[0]`, `map["key"]`.
    IndexAccess,
    /// A call: `len(items)`, `obj.method()`.
    FunctionCall,
    /// Comparison: `x == 1`, `a < b`. Note `==` is not an assignment.
    Comparison,
    /// Other binary operation: `a + b`, `x && y`.
    BinaryExpression,
    /// Unary operation: `!ready`, `-offset`, `*ptr`.
    UnaryExpression,
    /// Conditional: `a ? b : c`.
    Conditional,
    /// Assignment or compound assignment: `x = 1`, `count += 1`.
    /// Mutates the debuggee; rejected for watches and conditions.
    Assignment,
    /// Increment/decrement: `i++`, `--i`. Also a mutation.
    Mutation,
    /// Anything else the classifier does not model (still sendable to a
    /// REPL; the adapter is the final judge of syntax).
    Other,
}

impl ExpressionKind {
    /// Whether evaluating this kind can mutate the debuggee.
    pub fn is_mutating(self) -> bool {
        matches!(self, ExpressionKind::Assignment | ExpressionKind::Mutation)
    }
}

/// Result of [`classify_expression`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExpressionClassification {
    pub kind: ExpressionKind,
    /// Leading identifier, when the expression starts with one
    /// (`user.name` → `user`); useful for grouping/labels.
    pub root_identifier: Option<String>,
    /// Why the expression would be rejected as a watch/condition, when
    /// it would be. `None` means acceptable.
    pub rejection: Option<String>,
}

/// Classify a debug expression without evaluating it. Purely lexical:
/// operators inside strings, brackets and parentheses do not count.
pub fn classify_expression(expr: &str) -> ExpressionClassification {
    let trimmed = expr.trim();
    let root = root_identifier(trimmed);
    let kind = classify_kind(trimmed);
    let rejection = match kind {
        ExpressionKind::Empty => Some("expression is empty".to_string()),
        ExpressionKind::Assignment => {
            Some("assignments are not allowed here; they would mutate the debuggee on every evaluation".to_string())
        }
        ExpressionKind::Mutation => {
            Some("increment/decrement is not allowed here; it would mutate the debuggee on every evaluation".to_string())
        }
        _ => None,
    };
    ExpressionClassification {
        kind,
        root_identifier: root,
        rejection,
    }
}

fn root_identifier(expr: &str) -> Option<String> {
    let mut chars = expr.chars();
    let first = chars.next()?;
    if !(first.is_alphabetic() || first == '_') {
        return None;
    }
    let mut name = String::from(first);
    for c in chars {
        if c.is_alphanumeric() || c == '_' {
            name.push(c);
        } else {
            break;
        }
    }
    Some(name)
}

/// The expression with string/char literal contents blanked out, so
/// operator scans never see inside quotes. Length is preserved in chars.
fn mask_literals(expr: &str) -> String {
    let mut out = String::with_capacity(expr.len());
    let mut chars = expr.chars().peekable();
    while let Some(c) = chars.next() {
        if matches!(c, '"' | '\'' | '`') {
            out.push(c);
            let mut escaped = false;
            for inner in chars.by_ref() {
                if escaped {
                    escaped = false;
                    out.push(' ');
                } else if inner == '\\' {
                    escaped = true;
                    out.push(' ');
                } else if inner == c {
                    out.push(c);
                    break;
                } else {
                    out.push(' ');
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Top-level (depth-0, outside literals) operator scan.
fn top_level_contains(masked: &str, needles: &[&str]) -> bool {
    let bytes = masked.as_bytes();
    let mut depth: i32 = 0;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            _ if depth == 0 && masked.is_char_boundary(i) => {
                for needle in needles {
                    if masked[i..].starts_with(*needle) {
                        return true;
                    }
                }
            }
            _ => {}
        }
        i += 1;
    }
    false
}

fn classify_kind(expr: &str) -> ExpressionKind {
    if expr.is_empty() {
        return ExpressionKind::Empty;
    }
    let masked = mask_literals(expr);
    // Mutation first: `i++`, `++i`, `x--`.
    let compact: String = masked.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.contains("++") || compact.contains("--") {
        // `a - -b` compacts to `a--b`; require the ++/-- to hug an
        // identifier or bracket in the original to call it mutation.
        if has_mutation_operator(expr) {
            return ExpressionKind::Mutation;
        }
    }
    // Assignment: a top-level `=` that is not part of ==, !=, <=, >=,
    // and compound forms += -= *= /= %= &= |= ^= (<<=, >>= included via
    // their trailing = after the shift check below).
    if top_level_contains(
        &masked,
        &["+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<=", ">>="],
    ) || has_bare_assignment(&masked)
    {
        return ExpressionKind::Assignment;
    }
    if top_level_contains(&masked, &["==", "!=", "<=", ">="])
        || top_level_contains(&masked, &["<", ">"])
    {
        return ExpressionKind::Comparison;
    }
    let no_paths = masked.replace("::", "  ");
    if top_level_contains(&masked, &["?"]) && top_level_contains(&no_paths, &[":"]) {
        return ExpressionKind::Conditional;
    }
    let no_arrows = masked.replace("->", "  ");
    if top_level_contains(
        &no_arrows,
        &["&&", "||", "+", "-", "*", "/", "%", "&", "|", "^"],
    ) {
        // A leading -/!/*/& is unary, not binary.
        let first = expr.chars().next().unwrap_or(' ');
        if matches!(first, '!' | '~') {
            return ExpressionKind::UnaryExpression;
        }
        if matches!(first, '-' | '*' | '&')
            && !top_level_contains(&masked[1..], &["+", "-", "*", "/", "%", "&&", "||"])
        {
            return ExpressionKind::UnaryExpression;
        }
        return ExpressionKind::BinaryExpression;
    }
    if expr.starts_with('!') || expr.starts_with('~') {
        return ExpressionKind::UnaryExpression;
    }
    if is_literal(expr) {
        return ExpressionKind::Literal;
    }
    if expr.ends_with(')') && expr.contains('(') {
        return ExpressionKind::FunctionCall;
    }
    if expr.ends_with(']') && expr.contains('[') {
        return ExpressionKind::IndexAccess;
    }
    if expr.contains('.') || expr.contains("->") || expr.contains("::") {
        return ExpressionKind::MemberAccess;
    }
    if root_identifier(expr).is_some_and(|name| name.len() == expr.len()) {
        return ExpressionKind::Identifier;
    }
    ExpressionKind::Other
}

fn has_mutation_operator(expr: &str) -> bool {
    let chars: Vec<char> = mask_literals(expr).chars().collect();
    for w in chars.windows(2) {
        if (w[0] == '+' && w[1] == '+') || (w[0] == '-' && w[1] == '-') {
            return true;
        }
    }
    false
}

fn has_bare_assignment(masked: &str) -> bool {
    let bytes = masked.as_bytes();
    let mut depth: i32 = 0;
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b'=' if depth == 0 => {
                let prev = if i == 0 { b' ' } else { bytes[i - 1] };
                let next = bytes.get(i + 1).copied().unwrap_or(b' ');
                if next != b'='
                    && !matches!(
                        prev,
                        b'=' | b'!'
                            | b'<'
                            | b'>'
                            | b'+'
                            | b'-'
                            | b'*'
                            | b'/'
                            | b'%'
                            | b'&'
                            | b'|'
                            | b'^'
                    )
                {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

fn is_literal(expr: &str) -> bool {
    matches!(
        expr,
        "true" | "false" | "null" | "nil" | "None" | "undefined"
    ) || (expr.starts_with('"') && expr.ends_with('"') && expr.len() >= 2)
        || (expr.starts_with('\'') && expr.ends_with('\'') && expr.len() >= 2)
        || expr.parse::<f64>().is_ok()
        || expr
            .strip_prefix("0x")
            .is_some_and(|h| !h.is_empty() && h.chars().all(|c| c.is_ascii_hexdigit()))
}

// ---------------------------------------------------------------------------
// Validation: watches, conditions, REPL, logpoints
// ---------------------------------------------------------------------------

/// Balanced `()[]{}` and closed quotes, with the offending position in
/// the error. Escapes inside quotes are honored.
pub fn validate_balanced(expr: &str) -> Result<(), String> {
    let mut stack: Vec<(char, usize)> = Vec::new();
    let mut chars = expr.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' | '\'' | '`' => {
                let mut escaped = false;
                let mut closed = false;
                for (_, inner) in chars.by_ref() {
                    if escaped {
                        escaped = false;
                    } else if inner == '\\' {
                        escaped = true;
                    } else if inner == c {
                        closed = true;
                        break;
                    }
                }
                if !closed {
                    return Err(format!("unterminated {c} quote at column {}", i + 1));
                }
            }
            '(' | '[' | '{' => stack.push((c, i)),
            ')' | ']' | '}' => {
                let want = match c {
                    ')' => '(',
                    ']' => '[',
                    _ => '{',
                };
                match stack.pop() {
                    Some((open, _)) if open == want => {}
                    Some((open, pos)) => {
                        return Err(format!(
                            "mismatched {c} at column {} (opened {open} at column {})",
                            i + 1,
                            pos + 1
                        ));
                    }
                    None => return Err(format!("unmatched {c} at column {}", i + 1)),
                }
            }
            _ => {}
        }
    }
    if let Some((open, pos)) = stack.last() {
        return Err(format!("unclosed {open} at column {}", pos + 1));
    }
    Ok(())
}

/// A watch expression must be non-empty, balanced, and side-effect free
/// (no assignment/mutation — it re-evaluates on every stop).
pub fn validate_watch_expression(expr: &str) -> Result<ExpressionClassification, String> {
    let class = classify_expression(expr);
    if let Some(reason) = &class.rejection {
        return Err(reason.clone());
    }
    validate_balanced(expr.trim())?;
    Ok(class)
}

/// A conditional-breakpoint condition: same rules as a watch, plus it
/// must look like a condition rather than a bare value the adapter would
/// treat as always-true/false without the user noticing. Comparisons,
/// calls, member/index access, identifiers and binary expressions pass;
/// literals are rejected as almost certainly a mistake.
pub fn validate_conditional_breakpoint(
    condition: &str,
) -> Result<ExpressionClassification, String> {
    let class = validate_watch_expression(condition)?;
    if class.kind == ExpressionKind::Literal {
        return Err("breakpoint condition is a literal; it would always be the same".to_string());
    }
    Ok(class)
}

/// REPL input: non-empty and balanced. Assignments are permitted (the
/// user typed it deliberately) but the returned classification flags
/// them so the surface can style the entry.
pub fn validate_repl_input(expr: &str) -> Result<ExpressionClassification, String> {
    let class = classify_expression(expr);
    if class.kind == ExpressionKind::Empty {
        return Err("expression is empty".to_string());
    }
    validate_balanced(expr.trim())?;
    Ok(class)
}

/// Expressions embedded in a logpoint message: `{expr}` placeholders,
/// with `{{` / `}}` as literal-brace escapes. Nested braces and braces
/// inside quotes are handled.
pub fn extract_logpoint_expressions(message: &str) -> Result<Vec<String>, String> {
    let chars: Vec<char> = message.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '{' {
            if chars.get(i + 1) == Some(&'{') {
                i += 2;
                continue;
            }
            let start = i;
            let mut depth = 0i32;
            let mut quote: Option<char> = None;
            let mut escaped = false;
            while i < chars.len() {
                let c = chars[i];
                if let Some(q) = quote {
                    if escaped {
                        escaped = false;
                    } else if c == '\\' {
                        escaped = true;
                    } else if c == q {
                        quote = None;
                    }
                } else if matches!(c, '"' | '\'') {
                    quote = Some(c);
                } else if c == '{' {
                    depth += 1;
                } else if c == '}' {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                i += 1;
            }
            if depth != 0 || i >= chars.len() {
                return Err(format!(
                    "unterminated logpoint placeholder at column {}",
                    start + 1
                ));
            }
            let expr: String = chars[start + 1..i].iter().collect();
            let expr = expr.trim().to_string();
            if expr.is_empty() {
                return Err(format!(
                    "empty logpoint placeholder at column {}",
                    start + 1
                ));
            }
            validate_watch_expression(&expr)
                .map_err(|e| format!("logpoint placeholder {{{expr}}}: {e}"))?;
            out.push(expr);
            i += 1;
        } else if chars[i] == '}' {
            if chars.get(i + 1) == Some(&'}') {
                i += 2;
            } else {
                return Err(format!(
                    "unmatched }} in logpoint message at column {}",
                    i + 1
                ));
            }
        } else {
            i += 1;
        }
    }
    Ok(out)
}

/// Validate a whole logpoint message (placeholders well-formed and each
/// embedded expression watch-safe).
pub fn validate_logpoint(message: &str) -> Result<Vec<String>, String> {
    if message.trim().is_empty() {
        return Err("logpoint message is empty".to_string());
    }
    extract_logpoint_expressions(message)
}

/// Render a logpoint message, substituting `{expr}` via `resolve`.
/// Unknown expressions are left as `{expr}` so a missing value is
/// visible rather than silently blank. `{{`/`}}` become literal braces.
pub fn interpolate_logpoint(
    message: &str,
    resolve: impl Fn(&str) -> Option<String>,
) -> Result<String, String> {
    // Validate first so malformed messages error instead of half-rendering.
    extract_logpoint_expressions(message)?;
    let chars: Vec<char> = message.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '{' && chars.get(i + 1) == Some(&'{') {
            out.push('{');
            i += 2;
        } else if chars[i] == '}' && chars.get(i + 1) == Some(&'}') {
            out.push('}');
            i += 2;
        } else if chars[i] == '{' {
            let mut depth = 0i32;
            let start = i;
            while i < chars.len() {
                match chars[i] {
                    '{' => depth += 1,
                    '}' => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
            let expr: String = chars[start + 1..i]
                .iter()
                .collect::<String>()
                .trim()
                .to_string();
            match resolve(&expr) {
                Some(value) => out.push_str(&value),
                None => out.push_str(&format!("{{{expr}}}")),
            }
            i += 1;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Watch store
// ---------------------------------------------------------------------------

/// The last evaluation outcome recorded for a watch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WatchResult {
    /// Rendered value; empty when `error` is set.
    pub value: String,
    /// Adapter-reported type name, when known.
    pub type_name: Option<String>,
    /// Evaluation error, when the last evaluation failed.
    pub error: Option<String>,
    /// Caller-supplied timestamp (ms since epoch) of the evaluation.
    pub evaluated_at_ms: Option<u64>,
}

impl WatchResult {
    pub fn ok(value: impl Into<String>, type_name: Option<String>) -> Self {
        WatchResult {
            value: value.into(),
            type_name,
            error: None,
            evaluated_at_ms: None,
        }
    }

    pub fn err(error: impl Into<String>) -> Self {
        WatchResult {
            value: String::new(),
            type_name: None,
            error: Some(error.into()),
            evaluated_at_ms: None,
        }
    }

    pub fn is_error(&self) -> bool {
        self.error.is_some()
    }

    /// One-line rendering: `42 (i32)`, or `⚠ name not defined`.
    pub fn display(&self) -> String {
        if let Some(error) = &self.error {
            format!("⚠ {error}")
        } else if let Some(type_name) = &self.type_name {
            format!("{} ({type_name})", self.value)
        } else {
            self.value.clone()
        }
    }
}

/// One watched expression and its last known value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WatchExpression {
    pub id: u64,
    pub expression: String,
    pub enabled: bool,
    pub last_result: Option<WatchResult>,
}

impl WatchExpression {
    /// `count = 42 (i32)`, `count = ⚠ …`, or `count = …` before the
    /// first evaluation. Disabled watches are prefixed with `○ `.
    pub fn display(&self) -> String {
        let value = self
            .last_result
            .as_ref()
            .map(|r| r.display())
            .unwrap_or_else(|| "…".to_string());
        let prefix = if self.enabled { "" } else { "○ " };
        format!("{prefix}{} = {value}", self.expression)
    }
}

/// Ordered store of watch expressions with stable ids and a versioned
/// persistence format. Duplicate expressions are rejected so the panel
/// never shows the same watch twice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WatchStore {
    watches: Vec<WatchExpression>,
    next_id: u64,
}

impl Default for WatchStore {
    fn default() -> Self {
        Self::new()
    }
}

impl WatchStore {
    pub fn new() -> Self {
        WatchStore {
            watches: Vec::new(),
            next_id: 1,
        }
    }

    /// Validate and add a watch; returns its id.
    pub fn add(&mut self, expression: &str) -> Result<u64, String> {
        let expression = expression.trim();
        validate_watch_expression(expression)?;
        if self.watches.iter().any(|w| w.expression == expression) {
            return Err(format!("already watching: {expression}"));
        }
        let id = self.next_id;
        self.next_id += 1;
        self.watches.push(WatchExpression {
            id,
            expression: expression.to_string(),
            enabled: true,
            last_result: None,
        });
        Ok(id)
    }

    pub fn remove(&mut self, id: u64) -> bool {
        let before = self.watches.len();
        self.watches.retain(|w| w.id != id);
        self.watches.len() != before
    }

    pub fn clear(&mut self) {
        self.watches.clear();
    }

    pub fn get(&self, id: u64) -> Option<&WatchExpression> {
        self.watches.iter().find(|w| w.id == id)
    }

    pub fn watches(&self) -> &[WatchExpression] {
        &self.watches
    }

    pub fn len(&self) -> usize {
        self.watches.len()
    }

    pub fn is_empty(&self) -> bool {
        self.watches.is_empty()
    }

    pub fn set_enabled(&mut self, id: u64, enabled: bool) -> bool {
        match self.watches.iter_mut().find(|w| w.id == id) {
            Some(w) => {
                w.enabled = enabled;
                true
            }
            None => false,
        }
    }

    /// `(id, expression)` pairs the session driver should evaluate on
    /// the next stop: enabled watches only, in panel order.
    pub fn pending_evaluations(&self) -> Vec<(u64, String)> {
        self.watches
            .iter()
            .filter(|w| w.enabled)
            .map(|w| (w.id, w.expression.clone()))
            .collect()
    }

    /// Record an evaluation outcome from the adapter.
    pub fn record_result(&mut self, id: u64, result: WatchResult) -> bool {
        match self.watches.iter_mut().find(|w| w.id == id) {
            Some(w) => {
                w.last_result = Some(result);
                true
            }
            None => false,
        }
    }

    pub fn record_value(
        &mut self,
        id: u64,
        value: impl Into<String>,
        type_name: Option<String>,
        evaluated_at_ms: Option<u64>,
    ) -> bool {
        let mut result = WatchResult::ok(value, type_name);
        result.evaluated_at_ms = evaluated_at_ms;
        self.record_result(id, result)
    }

    pub fn record_error(&mut self, id: u64, error: impl Into<String>) -> bool {
        self.record_result(id, WatchResult::err(error))
    }

    /// Auto-evaluate every enabled watch on a debug stop (UE-318):
    /// `evaluator` is the session callback (DAP `evaluate` in the
    /// app; a closure in tests) returning `(value, type_name)` or an
    /// error string. Each result is recorded in place; one failing
    /// watch never blocks the rest. Disabled watches are skipped.
    /// Returns `(attempted, succeeded, failed)`.
    pub fn evaluate_all_on_stop<F>(&mut self, mut evaluator: F) -> (usize, usize, usize)
    where
        F: FnMut(&str) -> Result<(String, Option<String>), String>,
    {
        let pending = self.pending_evaluations();
        let (mut ok, mut failed) = (0, 0);
        for (id, expression) in &pending {
            match evaluator(expression) {
                Ok((value, type_name)) => {
                    let _ = self.record_value(*id, value, type_name, None);
                    ok += 1;
                }
                Err(error) => {
                    let _ = self.record_error(*id, error);
                    failed += 1;
                }
            }
        }
        (pending.len(), ok, failed)
    }

    /// Drop all recorded values (e.g. when the debuggee restarts) while
    /// keeping the expressions themselves.
    pub fn clear_results(&mut self) {
        for w in &mut self.watches {
            w.last_result = None;
        }
    }

    /// Versioned line format:
    /// `term-ed-watch-v1`, then `next_id`, then one tab-separated,
    /// backslash-escaped row per watch
    /// (`id`, `enabled`, `expression`, `value`, `type`, `error`, `at`).
    pub fn serialize(&self) -> String {
        let mut out = format!("term-ed-watch-v1\n{}\n", self.next_id);
        for w in &self.watches {
            let (value, type_name, error, at) = match &w.last_result {
                Some(r) => (
                    r.value.clone(),
                    r.type_name.clone().unwrap_or_default(),
                    r.error.clone().unwrap_or_default(),
                    r.evaluated_at_ms.map(|t| t.to_string()).unwrap_or_default(),
                ),
                None => (String::new(), String::new(), String::new(), String::new()),
            };
            out.push_str(&format!(
                "{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                w.id,
                if w.enabled { 1 } else { 0 },
                escape_field(&w.expression),
                escape_field(&value),
                escape_field(&type_name),
                escape_field(&error),
                at,
            ));
        }
        out
    }

    pub fn deserialize(text: &str) -> Result<Self, String> {
        let mut lines = text.lines();
        match lines.next() {
            Some("term-ed-watch-v1") => {}
            other => return Err(format!("unknown watch store format: {other:?}")),
        }
        let next_id: u64 = lines
            .next()
            .ok_or("watch store missing next_id")?
            .parse()
            .map_err(|_| "watch store next_id is not a number")?;
        let mut watches = Vec::new();
        for (n, line) in lines.enumerate() {
            if line.is_empty() {
                continue;
            }
            let fields: Vec<&str> = line.split('\t').collect();
            if fields.len() != 7 {
                return Err(format!("watch store line {}: expected 7 fields", n + 3));
            }
            let id: u64 = fields[0]
                .parse()
                .map_err(|_| format!("watch store line {}: bad id", n + 3))?;
            let value = unescape_field(fields[3]);
            let type_name = unescape_field(fields[4]);
            let error = unescape_field(fields[5]);
            let last_result = if value.is_empty() && type_name.is_empty() && error.is_empty() {
                None
            } else {
                Some(WatchResult {
                    value,
                    type_name: (!type_name.is_empty()).then_some(type_name),
                    error: (!error.is_empty()).then_some(error),
                    evaluated_at_ms: fields[6].parse().ok(),
                })
            };
            watches.push(WatchExpression {
                id,
                expression: unescape_field(fields[2]),
                enabled: fields[1] == "1",
                last_result,
            });
        }
        Ok(WatchStore { watches, next_id })
    }
}

fn escape_field(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('\t', "\\t")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
}

fn unescape_field(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('t') => out.push('\t'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

// ---------------------------------------------------------------------------
// REPL history
// ---------------------------------------------------------------------------

/// Command history for the debug REPL with shell-style navigation:
/// [`previous`](ReplHistory::previous) walks back (remembering the
/// in-progress draft), [`next`](ReplHistory::next) walks forward and
/// finally restores the draft. Consecutive duplicates are collapsed and
/// the store is capped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplHistory {
    entries: Vec<String>,
    capacity: usize,
    /// Index of the entry currently shown; `None` = editing the draft.
    cursor: Option<usize>,
    draft: String,
}

impl Default for ReplHistory {
    fn default() -> Self {
        Self::new(500)
    }
}

impl ReplHistory {
    pub fn new(capacity: usize) -> Self {
        ReplHistory {
            entries: Vec::new(),
            capacity: capacity.max(1),
            cursor: None,
            draft: String::new(),
        }
    }

    /// Record a submitted line. Empty lines and consecutive duplicates
    /// are ignored; navigation resets to the draft.
    pub fn push(&mut self, entry: &str) {
        let entry = entry.trim();
        self.cursor = None;
        self.draft.clear();
        if entry.is_empty() || self.entries.last().is_some_and(|last| last == entry) {
            return;
        }
        self.entries.push(entry.to_string());
        if self.entries.len() > self.capacity {
            let excess = self.entries.len() - self.capacity;
            self.entries.drain(..excess);
        }
    }

    pub fn entries(&self) -> &[String] {
        &self.entries
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.cursor = None;
        self.draft.clear();
    }

    /// Walk one step older. `current_input` is what the input box shows
    /// now; on the first step back it is saved as the draft. Returns
    /// the text to show, or `None` when already at the oldest entry
    /// (or history is empty).
    pub fn previous(&mut self, current_input: &str) -> Option<String> {
        if self.entries.is_empty() {
            return None;
        }
        match self.cursor {
            None => {
                self.draft = current_input.to_string();
                self.cursor = Some(self.entries.len() - 1);
            }
            Some(0) => return None,
            Some(i) => self.cursor = Some(i - 1),
        }
        self.cursor.map(|i| self.entries[i].clone())
    }

    /// Walk one step newer; past the newest entry the saved draft is
    /// restored. `None` when already editing the draft.
    pub fn next(&mut self) -> Option<String> {
        match self.cursor {
            None => None,
            Some(i) if i + 1 < self.entries.len() => {
                self.cursor = Some(i + 1);
                Some(self.entries[i + 1].clone())
            }
            Some(_) => {
                self.cursor = None;
                Some(std::mem::take(&mut self.draft))
            }
        }
    }

    /// Abandon navigation (e.g. the user edited a recalled entry).
    pub fn reset_navigation(&mut self) {
        self.cursor = None;
        self.draft.clear();
    }

    /// Entries containing `query` (case-insensitive), newest first.
    pub fn search(&self, query: &str) -> Vec<String> {
        let q = query.to_lowercase();
        self.entries
            .iter()
            .rev()
            .filter(|e| e.to_lowercase().contains(&q))
            .cloned()
            .collect()
    }

    /// One escaped entry per line (same field escaping as the watch
    /// store), oldest first.
    pub fn serialize(&self) -> String {
        let mut out = String::from("term-ed-repl-history-v1\n");
        for entry in &self.entries {
            out.push_str(&escape_field(entry));
            out.push('\n');
        }
        out
    }

    pub fn deserialize(text: &str, capacity: usize) -> Result<Self, String> {
        let mut lines = text.lines();
        match lines.next() {
            Some("term-ed-repl-history-v1") => {}
            other => return Err(format!("unknown REPL history format: {other:?}")),
        }
        let mut history = ReplHistory::new(capacity);
        for line in lines {
            if !line.is_empty() {
                history.push(&unescape_field(line));
            }
        }
        Ok(history)
    }
}

// ---------------------------------------------------------------------------
// Variables tree
// ---------------------------------------------------------------------------

/// One variable as reported by the adapter. `children_count` may exceed
/// `children.len()` when children have not been fetched yet (lazy
/// expansion); the row is still rendered expandable.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VariableInput {
    pub name: String,
    pub value: String,
    pub type_name: Option<String>,
    pub children_count: usize,
    pub children: Vec<VariableInput>,
}

impl VariableInput {
    pub fn leaf(name: impl Into<String>, value: impl Into<String>) -> Self {
        VariableInput {
            name: name.into(),
            value: value.into(),
            type_name: None,
            children_count: 0,
            children: Vec::new(),
        }
    }

    pub fn typed(
        name: impl Into<String>,
        value: impl Into<String>,
        type_name: impl Into<String>,
    ) -> Self {
        VariableInput {
            name: name.into(),
            value: value.into(),
            type_name: Some(type_name.into()),
            children_count: 0,
            children: Vec::new(),
        }
    }

    pub fn branch(
        name: impl Into<String>,
        value: impl Into<String>,
        children: Vec<VariableInput>,
    ) -> Self {
        let children_count = children.len();
        VariableInput {
            name: name.into(),
            value: value.into(),
            type_name: None,
            children_count,
            children,
        }
    }

    pub fn has_children(&self) -> bool {
        self.children_count > 0 || !self.children.is_empty()
    }
}

/// Rendering options for [`format_variable_rows_with_options`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VariableFormatOptions {
    /// Truncate values longer than this many chars with `…`. 0 = never.
    pub max_value_chars: usize,
    /// Append ` (type)` when a type name is present.
    pub show_types: bool,
}

impl Default for VariableFormatOptions {
    fn default() -> Self {
        VariableFormatOptions {
            max_value_chars: 80,
            show_types: true,
        }
    }
}

/// One flattened, render-ready variables row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VariableRow {
    /// Slash-joined name path from the root, e.g. `user/address/city`.
    /// Stable key for expansion state.
    pub path: String,
    pub name: String,
    pub value: String,
    pub type_name: Option<String>,
    pub children_count: usize,
    pub depth: usize,
    pub has_children: bool,
    /// Children are shown below this row.
    pub expanded: bool,
    /// Children exist per the adapter but have not been fetched.
    pub children_unfetched: bool,
    /// Pre-rendered line: indent, disclosure triangle, `name = value`.
    pub display: String,
}

/// Flatten variables into rows, descending only into paths present in
/// `expanded`. Roots are always shown.
pub fn format_variable_rows(
    variables: &[VariableInput],
    expanded: &HashSet<String>,
) -> Vec<VariableRow> {
    format_variable_rows_with_options(variables, expanded, VariableFormatOptions::default())
}

pub fn format_variable_rows_with_options(
    variables: &[VariableInput],
    expanded: &HashSet<String>,
    options: VariableFormatOptions,
) -> Vec<VariableRow> {
    let mut rows = Vec::new();
    for var in variables {
        push_variable_rows(var, &var.name, 0, expanded, options, &mut rows);
    }
    rows
}

fn push_variable_rows(
    var: &VariableInput,
    path: &str,
    depth: usize,
    expanded: &HashSet<String>,
    options: VariableFormatOptions,
    rows: &mut Vec<VariableRow>,
) {
    let has_children = var.has_children();
    let is_expanded = has_children && expanded.contains(path) && !var.children.is_empty();
    let value = truncate_chars(&var.value, options.max_value_chars);
    let disclosure = if !has_children {
        "  "
    } else if is_expanded {
        "▾ "
    } else {
        "▸ "
    };
    let mut display = format!("{}{disclosure}{} = {value}", "  ".repeat(depth), var.name);
    if options.show_types {
        if let Some(type_name) = &var.type_name {
            display.push_str(&format!(" ({type_name})"));
        }
    }
    if has_children && !is_expanded {
        display.push_str(&format!(
            "  [{} children]",
            var.children_count.max(var.children.len())
        ));
    }
    rows.push(VariableRow {
        path: path.to_string(),
        name: var.name.clone(),
        value,
        type_name: var.type_name.clone(),
        children_count: var.children_count.max(var.children.len()),
        depth,
        has_children,
        expanded: is_expanded,
        children_unfetched: has_children && var.children.is_empty(),
        display,
    });
    if is_expanded {
        for child in &var.children {
            let child_path = format!("{path}/{}", child.name);
            push_variable_rows(child, &child_path, depth + 1, expanded, options, rows);
        }
    }
}

fn truncate_chars(s: &str, max: usize) -> String {
    if max == 0 || s.chars().count() <= max {
        return s.to_string();
    }
    let kept: String = s.chars().take(max.saturating_sub(1)).collect();
    format!("{kept}…")
}

/// Fully-expanded tree rendering with box-drawing guides, for logs,
/// clipboard export and the TUI's plain-text fallback:
///
/// ```text
/// user = User {…}
/// ├─ name = "Michael"
/// └─ address = Address {…}
///    └─ city = "Baton Rouge"
/// ```
pub fn format_variables_tree(variables: &[VariableInput]) -> String {
    let mut lines = Vec::new();
    for var in variables {
        push_tree_lines(var, "", true, true, &mut lines);
    }
    lines.join("\n")
}

fn push_tree_lines(
    var: &VariableInput,
    prefix: &str,
    is_root: bool,
    is_last: bool,
    lines: &mut Vec<String>,
) {
    let branch = if is_root {
        ""
    } else if is_last {
        "└─ "
    } else {
        "├─ "
    };
    let type_suffix = var
        .type_name
        .as_ref()
        .map(|t| format!(" ({t})"))
        .unwrap_or_default();
    lines.push(format!(
        "{prefix}{branch}{} = {}{type_suffix}",
        var.name,
        truncate_chars(&var.value, 80)
    ));
    let child_prefix = if is_root {
        String::new()
    } else if is_last {
        format!("{prefix}   ")
    } else {
        format!("{prefix}│  ")
    };
    let count = var.children.len();
    for (i, child) in var.children.iter().enumerate() {
        push_tree_lines(child, &child_prefix, false, i + 1 == count, lines);
    }
}

// ---------------------------------------------------------------------------
// Console aggregate: watches + history + transcript
// ---------------------------------------------------------------------------

/// Kind of a transcript line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ConsoleEntryKind {
    /// Expression the user submitted.
    Input,
    /// Evaluation result.
    Output,
    /// Evaluation or validation error.
    Error,
    /// Logpoint output from the debuggee.
    Logpoint,
    /// Console-generated notice (connected, stopped, …).
    Notice,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConsoleEntry {
    pub kind: ConsoleEntryKind,
    pub text: String,
    pub at_ms: Option<u64>,
}

impl ConsoleEntry {
    /// Prefixed one-line rendering: `> expr`, `= value`, `⚠ error`,
    /// `◆ logpoint`, `· notice`.
    pub fn display(&self) -> String {
        let prefix = match self.kind {
            ConsoleEntryKind::Input => "> ",
            ConsoleEntryKind::Output => "= ",
            ConsoleEntryKind::Error => "⚠ ",
            ConsoleEntryKind::Logpoint => "◆ ",
            ConsoleEntryKind::Notice => "· ",
        };
        format!("{prefix}{}", self.text)
    }
}

/// The whole debug-console state a surface renders: watch store, REPL
/// history and transcript, with submission validation wired in.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DebugConsole {
    pub watches: WatchStore,
    pub history: ReplHistory,
    pub transcript: Vec<ConsoleEntry>,
}

impl DebugConsole {
    pub fn new() -> Self {
        DebugConsole::default()
    }

    /// Validate and record a REPL submission. On success the input is in
    /// history and the transcript, and the classification is returned so
    /// the caller can send it to the adapter. On failure nothing is
    /// recorded except an error line in the transcript.
    pub fn submit(&mut self, input: &str) -> Result<ExpressionClassification, String> {
        match validate_repl_input(input) {
            Ok(class) => {
                self.history.push(input);
                self.push_entry(ConsoleEntryKind::Input, input.trim());
                Ok(class)
            }
            Err(e) => {
                self.push_entry(ConsoleEntryKind::Error, &e);
                Err(e)
            }
        }
    }

    /// Debug-stop hook: auto-evaluate all enabled watches through
    /// the session callback (see [`WatchStore::evaluate_all_on_stop`])
    /// and note the outcome in the transcript. App wiring: call on
    /// every DAP `stopped` event (or drive the same queue
    /// asynchronously when evaluate is request/response).
    pub fn on_stop<F>(&mut self, evaluator: F) -> (usize, usize, usize)
    where
        F: FnMut(&str) -> Result<(String, Option<String>), String>,
    {
        let (attempted, ok, failed) = self.watches.evaluate_all_on_stop(evaluator);
        if attempted > 0 {
            self.record_notice(&format!(
                "watches re-evaluated on stop: {ok} ok, {failed} failed"
            ));
        }
        (attempted, ok, failed)
    }

    pub fn record_output(&mut self, value: &str, type_name: Option<&str>) {
        let text = match type_name {
            Some(t) => format!("{value} ({t})"),
            None => value.to_string(),
        };
        self.push_entry(ConsoleEntryKind::Output, &text);
    }

    pub fn record_error(&mut self, error: &str) {
        self.push_entry(ConsoleEntryKind::Error, error);
    }

    pub fn record_logpoint(&mut self, message: &str) {
        self.push_entry(ConsoleEntryKind::Logpoint, message);
    }

    pub fn record_notice(&mut self, notice: &str) {
        self.push_entry(ConsoleEntryKind::Notice, notice);
    }

    fn push_entry(&mut self, kind: ConsoleEntryKind, text: &str) {
        self.transcript.push(ConsoleEntry {
            kind,
            text: text.to_string(),
            at_ms: None,
        });
    }

    /// Transcript as display lines, oldest first.
    pub fn transcript_lines(&self) -> Vec<String> {
        self.transcript.iter().map(|e| e.display()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classification() {
        assert_eq!(classify_expression("").kind, ExpressionKind::Empty);
        assert_eq!(
            classify_expression("count").kind,
            ExpressionKind::Identifier
        );
        assert_eq!(classify_expression("42").kind, ExpressionKind::Literal);
        assert_eq!(
            classify_expression("user.name").kind,
            ExpressionKind::MemberAccess
        );
        assert_eq!(
            classify_expression("items[0]").kind,
            ExpressionKind::IndexAccess
        );
        assert_eq!(
            classify_expression("len(items)").kind,
            ExpressionKind::FunctionCall
        );
        assert_eq!(
            classify_expression("x == 1").kind,
            ExpressionKind::Comparison
        );
        assert_eq!(
            classify_expression("x = 1").kind,
            ExpressionKind::Assignment
        );
        assert_eq!(
            classify_expression("count += 1").kind,
            ExpressionKind::Assignment
        );
        assert_eq!(classify_expression("i++").kind, ExpressionKind::Mutation);
        assert_eq!(
            classify_expression("a + b").kind,
            ExpressionKind::BinaryExpression
        );
        assert_eq!(
            classify_expression("!ready").kind,
            ExpressionKind::UnaryExpression
        );
        assert_eq!(
            classify_expression("a ? b : c").kind,
            ExpressionKind::Conditional
        );
        // Operators inside strings and brackets do not leak out.
        assert_eq!(
            classify_expression("name == \"a=b\"").kind,
            ExpressionKind::Comparison
        );
        assert_eq!(
            classify_expression("f(x = 1)").kind,
            ExpressionKind::FunctionCall
        );
        assert_eq!(
            classify_expression("user.address.city")
                .root_identifier
                .as_deref(),
            Some("user")
        );
        assert!(ExpressionKind::Assignment.is_mutating());
        assert!(!ExpressionKind::Comparison.is_mutating());
    }

    #[test]
    fn validation_rejects_mutation_where_it_must() {
        assert!(validate_watch_expression("user.name").is_ok());
        assert!(validate_watch_expression("x = 1").is_err());
        assert!(validate_watch_expression("i++").is_err());
        assert!(validate_watch_expression("").is_err());
        assert!(validate_conditional_breakpoint("count > 3").is_ok());
        assert!(validate_conditional_breakpoint("count = 3").is_err());
        assert!(validate_conditional_breakpoint("true").is_err());
        // The REPL permits what watches forbid, but flags it.
        let class = validate_repl_input("x = 1").unwrap();
        assert_eq!(class.kind, ExpressionKind::Assignment);
        assert!(validate_repl_input("(unbalanced").is_err());
        assert!(validate_balanced("f(a[1], \"}\")").is_ok());
        assert!(validate_balanced("f(a]").is_err());
        assert!(validate_balanced("\"open").is_err());
    }

    #[test]
    fn logpoints() {
        assert_eq!(
            extract_logpoint_expressions("hit {count} for {user.name} {{literal}}").unwrap(),
            vec!["count".to_string(), "user.name".to_string()]
        );
        assert!(extract_logpoint_expressions("hit {count").is_err());
        assert!(extract_logpoint_expressions("hit {}").is_err());
        assert!(extract_logpoint_expressions("hit {x = 1}").is_err());
        assert!(validate_logpoint("").is_err());
        let rendered = interpolate_logpoint("count={count} missing={nope} {{x}}", |expr| {
            (expr == "count").then(|| "7".to_string())
        })
        .unwrap();
        assert_eq!(rendered, "count=7 missing={nope} {x}");
    }

    #[test]
    fn watch_store_lifecycle_and_persistence() {
        let mut store = WatchStore::new();
        let a = store.add("count").unwrap();
        let b = store.add("user.name").unwrap();
        assert!(store.add("count").is_err(), "duplicate rejected");
        assert!(store.add("x = 1").is_err(), "assignment rejected");
        assert_eq!(store.pending_evaluations().len(), 2);
        assert!(store.record_value(a, "42", Some("i32".into()), Some(1000)));
        assert!(store.record_error(b, "name not defined"));
        assert_eq!(store.get(a).unwrap().display(), "count = 42 (i32)");
        assert!(store.get(b).unwrap().display().contains("⚠"));
        assert!(store.set_enabled(b, false));
        assert_eq!(store.pending_evaluations(), [(a, "count".to_string())]);

        let restored = WatchStore::deserialize(&store.serialize()).unwrap();
        assert_eq!(restored, store);
        assert!(WatchStore::deserialize("garbage").is_err());

        assert!(store.remove(a));
        assert!(!store.remove(a));
        store.clear_results();
        assert!(store.get(b).unwrap().last_result.is_none());
    }

    #[test]
    fn repl_history_navigation() {
        let mut history = ReplHistory::new(3);
        history.push("one");
        history.push("two");
        history.push("two"); // consecutive duplicate collapsed
        history.push("three");
        history.push("four"); // capacity drops "one"
        assert_eq!(history.entries(), ["two", "three", "four"].as_slice());
        assert_eq!(history.previous("draft text").as_deref(), Some("four"));
        assert_eq!(history.previous("four").as_deref(), Some("three"));
        assert_eq!(history.previous("three").as_deref(), Some("two"));
        assert_eq!(history.previous("two"), None);
        assert_eq!(history.next().as_deref(), Some("three"));
        assert_eq!(history.next().as_deref(), Some("four"));
        assert_eq!(history.next().as_deref(), Some("draft text"));
        assert_eq!(history.next(), None);
        assert_eq!(history.search("THR"), vec!["three".to_string()]);
        let restored = ReplHistory::deserialize(&history.serialize(), 10).unwrap();
        assert_eq!(restored.entries(), history.entries());
    }

    #[test]
    fn variable_rows_and_tree() {
        let vars = vec![
            VariableInput::branch(
                "user",
                "User {…}",
                vec![
                    VariableInput::typed("name", "\"Michael\"", "String"),
                    VariableInput {
                        name: "address".into(),
                        value: "Address {…}".into(),
                        type_name: None,
                        children_count: 2,
                        children: vec![VariableInput::leaf("city", "\"Baton Rouge\"")],
                    },
                ],
            ),
            VariableInput {
                name: "lazy".into(),
                value: "[…]".into(),
                type_name: None,
                children_count: 5,
                children: Vec::new(),
            },
        ];
        let collapsed = format_variable_rows(&vars, &HashSet::new());
        assert_eq!(collapsed.len(), 2);
        assert!(collapsed[0].display.contains("[2 children]"));
        assert!(collapsed[1].children_unfetched);

        let expanded: HashSet<String> = ["user".to_string(), "user/address".to_string()]
            .into_iter()
            .collect();
        let rows = format_variable_rows(&vars, &expanded);
        assert_eq!(rows.len(), 5);
        assert_eq!(rows[3].path, "user/address/city");
        assert_eq!(rows[3].depth, 2);
        assert!(rows[1].display.contains("(String)"));

        let tree = format_variables_tree(&vars);
        assert!(tree.contains("├─ name = \"Michael\" (String)"), "{tree}");
        assert!(tree.contains("└─ city = \"Baton Rouge\""), "{tree}");
    }

    #[test]
    fn console_aggregate() {
        let mut console = DebugConsole::new();
        assert!(console.submit("count").is_ok());
        console.record_output("42", Some("i32"));
        assert!(console.submit("(broken").is_err());
        console.record_logpoint("hit count=42");
        let lines = console.transcript_lines();
        assert_eq!(lines[0], "> count");
        assert_eq!(lines[1], "= 42 (i32)");
        assert!(lines[2].starts_with("⚠ "));
        assert_eq!(lines[3], "◆ hit count=42");
        assert_eq!(console.history.entries(), ["count"].as_slice());
    }

    #[test]
    fn watches_auto_evaluate_on_stop() {
        let mut console = DebugConsole::new();
        let a = console.watches.add("count").unwrap();
        let b = console.watches.add("missing_name").unwrap();
        let c = console.watches.add("other").unwrap();
        console.watches.set_enabled(c, false);
        let (attempted, ok, failed) = console.on_stop(|expr| match expr {
            "count" => Ok(("42".to_string(), Some("i32".to_string()))),
            _ => Err("name not defined".to_string()),
        });
        assert_eq!((attempted, ok, failed), (2, 1, 1));
        assert_eq!(
            console.watches.get(a).unwrap().display(),
            "count = 42 (i32)"
        );
        assert!(
            console
                .watches
                .get(b)
                .unwrap()
                .display()
                .contains("name not defined")
        );
        assert!(console.watches.get(c).unwrap().last_result.is_none());
        assert!(
            console
                .transcript_lines()
                .iter()
                .any(|l| l.contains("re-evaluated on stop"))
        );
    }
}
