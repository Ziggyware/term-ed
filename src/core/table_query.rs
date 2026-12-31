//! SQL query engine, exporters, column profiling, and pivot tables over
//! [`super::data_view::Table`] (UE-291/295).
//!
//! Shared-core subsystem: the TUI data view and the desktop data surface
//! both call into this module; neither re-implements querying, exporting,
//! or profiling. std + `serde_json` only.
//!
//! # SQL dialect
//!
//! ```sql
//! SELECT [DISTINCT] * | item [, item ...]
//! FROM t
//! [WHERE expr]
//! [GROUP BY col [, col ...]]
//! [ORDER BY col|alias|aggregate [ASC|DESC] [, ...]]
//! [LIMIT n] [OFFSET n]
//! ```
//!
//! An item is a column or an aggregate — `COUNT(*)`, `COUNT(col)`,
//! `SUM(col)`, `AVG(col)`, `MIN(col)`, `MAX(col)` — each optionally
//! `AS alias` (a bare alias also works). `WHERE` expressions support
//! `= != <> < <= > >=`, `LIKE` (`%`/`_` wildcards, `\` escapes),
//! `IS [NOT] NULL`, `IN (...)`, `BETWEEN ... AND ...`, combined with
//! `AND`/`OR`/`NOT` and parentheses. Literals are `'single-quoted'`
//! (`''` escapes a quote), numbers, `TRUE`/`FALSE`, and `NULL`.
//!
//! Semantics, chosen for string-cell tables:
//! - An empty cell is NULL: comparisons against it are false, only
//!   `IS NULL` matches it, and aggregates skip it (`COUNT(col)` counts
//!   non-empty cells, `COUNT(*)` counts rows).
//! - Comparisons are numeric-aware: when both sides parse as `f64` they
//!   compare numerically (`'10' > '2'`), otherwise case-insensitively as
//!   text, matching [`Table::sort_by`]/[`Table::filter`] conventions.
//! - Column names are case-insensitive and may be `[bracketed]` or
//!   `"double-quoted"` when they contain spaces; `t.col` qualification
//!   is accepted and the qualifier ignored (there is one table).
//! - Aggregates without `GROUP BY` collapse the filtered set to one row
//!   (even when empty); mixing plain columns with aggregates then is an
//!   error. With `GROUP BY`, plain columns must be group columns.
//! - `SUM`/`AVG` ignore non-numeric cells and yield an empty (NULL)
//!   cell when no numeric value exists; `MIN`/`MAX` are numeric when
//!   every non-empty cell is numeric, otherwise textual.
//! - `ORDER BY` resolves against output columns/aliases first, then
//!   source columns, and also accepts aggregates and 1-based ordinals.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use super::data_view::Table;

// ---------------------------------------------------------------------------
// Public API: query
// ---------------------------------------------------------------------------

/// Run a SQL query (see module docs for the dialect) over `table`,
/// returning a new table. Errors are human-readable and carry a
/// 1-based character position hint into `sql` where one is known.
pub fn query(table: &Table, sql: &str) -> Result<Table, String> {
    let tokens = tokenize(sql)?;
    let mut parser = Parser {
        tokens,
        pos: 0,
        sql_len: sql.chars().count(),
    };
    let stmt = parser.parse_statement()?;
    execute(table, &stmt)
}

// ---------------------------------------------------------------------------
// Tokenizer
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum TokenKind {
    Ident(String),
    /// `[bracketed]` or `"double-quoted"` identifier.
    QuotedIdent(String),
    Str(String),
    Number(f64),
    Star,
    Comma,
    Dot,
    LParen,
    RParen,
    Semi,
    Minus,
    Plus,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Debug, Clone, PartialEq)]
struct Token {
    kind: TokenKind,
    /// 1-based character position in the source SQL.
    pos: usize,
}

impl Token {
    fn describe(&self) -> String {
        match &self.kind {
            TokenKind::Ident(s) => format!("'{s}'"),
            TokenKind::QuotedIdent(s) => format!("\"{s}\""),
            TokenKind::Str(s) => format!("'{s}'"),
            TokenKind::Number(n) => format!("'{n}'"),
            TokenKind::Star => "'*'".into(),
            TokenKind::Comma => "','".into(),
            TokenKind::Dot => "'.'".into(),
            TokenKind::LParen => "'('".into(),
            TokenKind::RParen => "')'".into(),
            TokenKind::Semi => "';'".into(),
            TokenKind::Minus => "'-'".into(),
            TokenKind::Plus => "'+'".into(),
            TokenKind::Eq => "'='".into(),
            TokenKind::Ne => "'!='".into(),
            TokenKind::Lt => "'<'".into(),
            TokenKind::Le => "'<='".into(),
            TokenKind::Gt => "'>'".into(),
            TokenKind::Ge => "'>='".into(),
        }
    }
}

fn tokenize(sql: &str) -> Result<Vec<Token>, String> {
    let chars: Vec<char> = sql.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        let pos = i + 1;
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        // Line comment: -- until end of line.
        if c == '-' && chars.get(i + 1) == Some(&'-') {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        // Block comment: /* ... */ (non-nesting).
        if c == '/' && chars.get(i + 1) == Some(&'*') {
            let start = pos;
            i += 2;
            let mut closed = false;
            while i + 1 < chars.len() {
                if chars[i] == '*' && chars[i + 1] == '/' {
                    i += 2;
                    closed = true;
                    break;
                }
                i += 1;
            }
            if !closed {
                return Err(format!("unterminated /* comment at character {start}"));
            }
            continue;
        }
        let kind = match c {
            '*' => {
                i += 1;
                TokenKind::Star
            }
            ',' => {
                i += 1;
                TokenKind::Comma
            }
            '.' if !chars.get(i + 1).map_or(false, |n| n.is_ascii_digit()) => {
                i += 1;
                TokenKind::Dot
            }
            '(' => {
                i += 1;
                TokenKind::LParen
            }
            ')' => {
                i += 1;
                TokenKind::RParen
            }
            ';' => {
                i += 1;
                TokenKind::Semi
            }
            '-' => {
                i += 1;
                TokenKind::Minus
            }
            '+' => {
                i += 1;
                TokenKind::Plus
            }
            '=' => {
                i += 1;
                TokenKind::Eq
            }
            '!' => {
                if chars.get(i + 1) == Some(&'=') {
                    i += 2;
                    TokenKind::Ne
                } else {
                    return Err(format!(
                        "unexpected '!' at character {pos} (did you mean '!='?)"
                    ));
                }
            }
            '<' => match chars.get(i + 1) {
                Some('=') => {
                    i += 2;
                    TokenKind::Le
                }
                Some('>') => {
                    i += 2;
                    TokenKind::Ne
                }
                _ => {
                    i += 1;
                    TokenKind::Lt
                }
            },
            '>' => {
                if chars.get(i + 1) == Some(&'=') {
                    i += 2;
                    TokenKind::Ge
                } else {
                    i += 1;
                    TokenKind::Gt
                }
            }
            '\'' => {
                // String literal; '' is an escaped quote.
                i += 1;
                let mut s = String::new();
                loop {
                    match chars.get(i) {
                        None => {
                            return Err(format!(
                                "unterminated string literal starting at character {pos}"
                            ));
                        }
                        Some('\'') => {
                            if chars.get(i + 1) == Some(&'\'') {
                                s.push('\'');
                                i += 2;
                            } else {
                                i += 1;
                                break;
                            }
                        }
                        Some(&ch) => {
                            s.push(ch);
                            i += 1;
                        }
                    }
                }
                TokenKind::Str(s)
            }
            '[' => {
                // [bracketed identifier]; ]] escapes a bracket.
                i += 1;
                let mut s = String::new();
                loop {
                    match chars.get(i) {
                        None => {
                            return Err(format!(
                                "unterminated [bracketed] identifier starting at character {pos}"
                            ));
                        }
                        Some(']') => {
                            if chars.get(i + 1) == Some(&']') {
                                s.push(']');
                                i += 2;
                            } else {
                                i += 1;
                                break;
                            }
                        }
                        Some(&ch) => {
                            s.push(ch);
                            i += 1;
                        }
                    }
                }
                TokenKind::QuotedIdent(s)
            }
            '"' => {
                // "double-quoted identifier"; "" escapes a quote.
                i += 1;
                let mut s = String::new();
                loop {
                    match chars.get(i) {
                        None => {
                            return Err(format!(
                                "unterminated \"quoted\" identifier starting at character {pos}"
                            ));
                        }
                        Some('"') => {
                            if chars.get(i + 1) == Some(&'"') {
                                s.push('"');
                                i += 2;
                            } else {
                                i += 1;
                                break;
                            }
                        }
                        Some(&ch) => {
                            s.push(ch);
                            i += 1;
                        }
                    }
                }
                TokenKind::QuotedIdent(s)
            }
            c if c.is_ascii_digit() || c == '.' => {
                let start = i;
                let mut seen_dot = false;
                while i < chars.len() {
                    let ch = chars[i];
                    if ch.is_ascii_digit() {
                        i += 1;
                    } else if ch == '.' && !seen_dot {
                        // Don't swallow a trailing dot that belongs to
                        // a qualified name like `t.1` (not valid anyway)
                        // or `1.` at end of a clause: `1.` is a number.
                        seen_dot = true;
                        i += 1;
                    } else if (ch == 'e' || ch == 'E')
                        && chars
                            .get(i + 1)
                            .map_or(false, |n| n.is_ascii_digit() || *n == '-' || *n == '+')
                    {
                        i += 1;
                        if matches!(chars.get(i), Some('-') | Some('+')) {
                            i += 1;
                        }
                        while i < chars.len() && chars[i].is_ascii_digit() {
                            i += 1;
                        }
                        break;
                    } else {
                        break;
                    }
                }
                let text: String = chars[start..i].iter().collect();
                match text.parse::<f64>() {
                    Ok(n) => TokenKind::Number(n),
                    Err(_) => {
                        return Err(format!("invalid number '{text}' at character {pos}"));
                    }
                }
            }
            c if c.is_alphabetic() || c == '_' => {
                let start = i;
                while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                    i += 1;
                }
                TokenKind::Ident(chars[start..i].iter().collect())
            }
            other => {
                return Err(format!("unexpected character '{other}' at character {pos}"));
            }
        };
        tokens.push(Token { kind, pos });
    }
    Ok(tokens)
}

// ---------------------------------------------------------------------------
// AST
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AggFunc {
    Count,
    Sum,
    Avg,
    Min,
    Max,
}

impl AggFunc {
    fn name(self) -> &'static str {
        match self {
            AggFunc::Count => "COUNT",
            AggFunc::Sum => "SUM",
            AggFunc::Avg => "AVG",
            AggFunc::Min => "MIN",
            AggFunc::Max => "MAX",
        }
    }

    fn from_name(name: &str) -> Option<AggFunc> {
        match name.to_ascii_uppercase().as_str() {
            "COUNT" => Some(AggFunc::Count),
            "SUM" => Some(AggFunc::Sum),
            "AVG" => Some(AggFunc::Avg),
            "MIN" => Some(AggFunc::Min),
            "MAX" => Some(AggFunc::Max),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum SelectItemKind {
    Star,
    Column {
        name: String,
        pos: usize,
    },
    Aggregate {
        func: AggFunc,
        /// `None` is `COUNT(*)`; only COUNT may use `*`.
        arg: Option<String>,
        arg_pos: usize,
    },
}

#[derive(Debug, Clone, PartialEq)]
struct SelectItem {
    kind: SelectItemKind,
    alias: Option<String>,
    pos: usize,
}

#[derive(Debug, Clone, PartialEq)]
enum Literal {
    Str(String),
    Number(f64),
    Bool(bool),
    Null,
}

#[derive(Debug, Clone, PartialEq)]
enum Operand {
    Column { name: String, pos: usize },
    Literal(Literal),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CmpOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Debug, Clone, PartialEq)]
enum Expr {
    Or(Box<Expr>, Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    Not(Box<Expr>),
    Compare {
        left: Operand,
        op: CmpOp,
        right: Operand,
    },
    Like {
        value: Operand,
        pattern: Operand,
        negated: bool,
    },
    IsNull {
        value: Operand,
        negated: bool,
    },
    In {
        value: Operand,
        list: Vec<Literal>,
        negated: bool,
    },
    Between {
        value: Operand,
        low: Operand,
        high: Operand,
        negated: bool,
    },
    /// A bare operand used as a boolean (`WHERE active`).
    Truthy(Operand),
}

#[derive(Debug, Clone, PartialEq)]
enum OrderKeyKind {
    Name {
        name: String,
        pos: usize,
    },
    Ordinal(usize),
    Aggregate {
        func: AggFunc,
        arg: Option<String>,
        arg_pos: usize,
    },
}

#[derive(Debug, Clone, PartialEq)]
struct OrderKey {
    kind: OrderKeyKind,
    descending: bool,
    pos: usize,
}

#[derive(Debug, Clone, PartialEq, Default)]
struct Statement {
    distinct: bool,
    items: Vec<SelectItem>,
    filter: Option<Expr>,
    group_by: Vec<(String, usize)>,
    order_by: Vec<OrderKey>,
    limit: Option<usize>,
    offset: usize,
}

/// Keywords that terminate a select item / clause, so they are never
/// mistaken for a bare alias.
const CLAUSE_KEYWORDS: [&str; 8] = [
    "FROM", "WHERE", "GROUP", "ORDER", "LIMIT", "OFFSET", "HAVING", "UNION",
];

// ---------------------------------------------------------------------------
// Parser (recursive descent)
// ---------------------------------------------------------------------------

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    sql_len: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn peek_at(&self, ahead: usize) -> Option<&Token> {
        self.tokens.get(self.pos + ahead)
    }

    fn bump(&mut self) -> Option<Token> {
        let tok = self.tokens.get(self.pos).cloned();
        if tok.is_some() {
            self.pos += 1;
        }
        tok
    }

    fn err_here(&self, what: &str) -> String {
        match self.peek() {
            Some(tok) => format!(
                "expected {what} but found {} at character {}",
                tok.describe(),
                tok.pos
            ),
            None => format!(
                "expected {what} but reached end of query (character {})",
                self.sql_len + 1
            ),
        }
    }

    fn at_keyword(&self, kw: &str) -> bool {
        matches!(self.peek(), Some(Token { kind: TokenKind::Ident(s), .. }) if s.eq_ignore_ascii_case(kw))
    }

    fn eat_keyword(&mut self, kw: &str) -> bool {
        if self.at_keyword(kw) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn expect_keyword(&mut self, kw: &str) -> Result<(), String> {
        if self.eat_keyword(kw) {
            Ok(())
        } else {
            Err(self.err_here(&format!("{kw}")))
        }
    }

    fn eat(&mut self, kind: &TokenKind) -> bool {
        if matches!(self.peek(), Some(t) if &t.kind == kind) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, kind: &TokenKind, what: &str) -> Result<Token, String> {
        match self.peek() {
            Some(t) if &t.kind == kind => Ok(self.bump().unwrap()),
            _ => Err(self.err_here(what)),
        }
    }

    fn parse_statement(&mut self) -> Result<Statement, String> {
        let mut stmt = Statement::default();
        self.expect_keyword("SELECT")?;
        if self.eat_keyword("DISTINCT") {
            stmt.distinct = true;
        } else {
            self.eat_keyword("ALL");
        }
        stmt.items = self.parse_select_items()?;

        if self.eat_keyword("FROM") {
            self.parse_table_name()?;
        }
        if self.eat_keyword("WHERE") {
            stmt.filter = Some(self.parse_expr()?);
        }
        if self.eat_keyword("GROUP") {
            self.expect_keyword("BY")?;
            loop {
                let (name, pos) = self.parse_column_name()?;
                stmt.group_by.push((name, pos));
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
        }
        if self.eat_keyword("ORDER") {
            self.expect_keyword("BY")?;
            loop {
                stmt.order_by.push(self.parse_order_key()?);
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
        }
        // LIMIT / OFFSET in either order, each at most once.
        loop {
            if self.at_keyword("LIMIT") {
                if stmt.limit.is_some() {
                    return Err(self.err_here("end of query (duplicate LIMIT)"));
                }
                self.pos += 1;
                if self.eat_keyword("ALL") {
                    stmt.limit = None;
                } else {
                    stmt.limit = Some(self.parse_count("LIMIT")?);
                }
            } else if self.at_keyword("OFFSET") {
                self.pos += 1;
                stmt.offset = self.parse_count("OFFSET")?;
                // Tolerate `OFFSET n ROWS`.
                if !self.eat_keyword("ROWS") {
                    self.eat_keyword("ROW");
                }
            } else {
                break;
            }
        }
        self.eat(&TokenKind::Semi);
        if let Some(tok) = self.peek() {
            return Err(format!(
                "unexpected {} at character {} after end of query",
                tok.describe(),
                tok.pos
            ));
        }
        Ok(stmt)
    }

    /// `FROM t`, `FROM schema.t`, optional bare/`AS` table alias (ignored:
    /// there is exactly one table, whatever it is called).
    fn parse_table_name(&mut self) -> Result<(), String> {
        match self.bump() {
            Some(Token {
                kind: TokenKind::Ident(_) | TokenKind::QuotedIdent(_),
                ..
            }) => {}
            _ => return Err(self.err_here("a table name after FROM")),
        }
        if self.eat(&TokenKind::Dot) {
            match self.bump() {
                Some(Token {
                    kind: TokenKind::Ident(_) | TokenKind::QuotedIdent(_),
                    ..
                }) => {}
                _ => return Err(self.err_here("a table name after '.'")),
            }
        }
        if self.eat_keyword("AS") {
            match self.bump() {
                Some(Token {
                    kind: TokenKind::Ident(_) | TokenKind::QuotedIdent(_),
                    ..
                }) => {}
                _ => return Err(self.err_here("a table alias after AS")),
            }
        } else if let Some(Token {
            kind: TokenKind::Ident(s),
            ..
        }) = self.peek()
        {
            if !CLAUSE_KEYWORDS.iter().any(|k| s.eq_ignore_ascii_case(k)) {
                self.pos += 1;
            }
        }
        Ok(())
    }

    fn parse_count(&mut self, clause: &str) -> Result<usize, String> {
        let negative = self.eat(&TokenKind::Minus);
        self.eat(&TokenKind::Plus);
        match self.bump() {
            Some(Token {
                kind: TokenKind::Number(n),
                pos,
            }) => {
                if negative || n < 0.0 {
                    Err(format!("{clause} must not be negative (character {pos})"))
                } else if n.fract() != 0.0 || n > usize::MAX as f64 {
                    Err(format!("{clause} must be a whole number (character {pos})"))
                } else {
                    Ok(n as usize)
                }
            }
            _ => Err(self.err_here(&format!("a whole number after {clause}"))),
        }
    }

    fn parse_select_items(&mut self) -> Result<Vec<SelectItem>, String> {
        let mut items = Vec::new();
        loop {
            items.push(self.parse_select_item()?);
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        Ok(items)
    }

    fn parse_select_item(&mut self) -> Result<SelectItem, String> {
        let start = match self.peek() {
            Some(t) => t.pos,
            None => return Err(self.err_here("a column, aggregate, or * after SELECT")),
        };
        // `*` or qualified `t.*`.
        if self.eat(&TokenKind::Star) {
            return Ok(SelectItem {
                kind: SelectItemKind::Star,
                alias: None,
                pos: start,
            });
        }
        if let (
            Some(Token {
                kind: TokenKind::Ident(_) | TokenKind::QuotedIdent(_),
                ..
            }),
            Some(Token {
                kind: TokenKind::Dot,
                ..
            }),
            Some(Token {
                kind: TokenKind::Star,
                ..
            }),
        ) = (self.peek(), self.peek_at(1), self.peek_at(2))
        {
            self.pos += 3;
            return Ok(SelectItem {
                kind: SelectItemKind::Star,
                alias: None,
                pos: start,
            });
        }
        // Aggregate: NAME '(' ... ')' where NAME is a known aggregate.
        // A column literally named `count` without parentheses still
        // parses as a plain column below.
        if let Some(Token {
            kind: TokenKind::Ident(name),
            ..
        }) = self.peek()
        {
            if let Some(func) = AggFunc::from_name(name) {
                if matches!(
                    self.peek_at(1),
                    Some(Token {
                        kind: TokenKind::LParen,
                        ..
                    })
                ) {
                    self.pos += 2; // name + '('
                    let (arg, arg_pos) = if self.eat(&TokenKind::Star) {
                        if func != AggFunc::Count {
                            return Err(format!(
                                "{}(*) is not supported; only COUNT(*) takes * (character {start})",
                                func.name()
                            ));
                        }
                        (None, start)
                    } else {
                        let (col, col_pos) = self.parse_column_name()?;
                        (Some(col), col_pos)
                    };
                    self.expect(&TokenKind::RParen, "')' after aggregate argument")?;
                    let alias = self.parse_optional_alias()?;
                    return Ok(SelectItem {
                        kind: SelectItemKind::Aggregate { func, arg, arg_pos },
                        alias,
                        pos: start,
                    });
                }
            }
        }
        let (name, pos) = self.parse_column_name()?;
        let alias = self.parse_optional_alias()?;
        Ok(SelectItem {
            kind: SelectItemKind::Column { name, pos },
            alias,
            pos: start,
        })
    }

    /// `[AS] alias` — alias may be an identifier, a quoted identifier,
    /// or (after AS) a string literal. A bare alias is only taken when
    /// it cannot be the next clause keyword.
    fn parse_optional_alias(&mut self) -> Result<Option<String>, String> {
        if self.eat_keyword("AS") {
            return match self.bump() {
                Some(Token {
                    kind: TokenKind::Ident(s) | TokenKind::QuotedIdent(s) | TokenKind::Str(s),
                    ..
                }) => Ok(Some(s)),
                _ => Err(self.err_here("an alias after AS")),
            };
        }
        match self.peek() {
            Some(Token {
                kind: TokenKind::QuotedIdent(s),
                ..
            }) => {
                let alias = s.clone();
                self.pos += 1;
                Ok(Some(alias))
            }
            Some(Token {
                kind: TokenKind::Ident(s),
                ..
            }) if !CLAUSE_KEYWORDS.iter().any(|k| s.eq_ignore_ascii_case(k)) => {
                let alias = s.clone();
                self.pos += 1;
                Ok(Some(alias))
            }
            _ => Ok(None),
        }
    }

    /// A column reference: identifier or quoted identifier, optionally
    /// qualified `t.col` (qualifier ignored). Returns (name, position).
    fn parse_column_name(&mut self) -> Result<(String, usize), String> {
        let (first, pos) = match self.bump() {
            Some(Token {
                kind: TokenKind::Ident(s) | TokenKind::QuotedIdent(s),
                pos,
            }) => (s, pos),
            _ => return Err(self.err_here("a column name")),
        };
        if self.eat(&TokenKind::Dot) {
            return match self.bump() {
                Some(Token {
                    kind: TokenKind::Ident(s) | TokenKind::QuotedIdent(s),
                    pos,
                }) => Ok((s, pos)),
                _ => Err(self.err_here("a column name after '.'")),
            };
        }
        Ok((first, pos))
    }

    fn parse_order_key(&mut self) -> Result<OrderKey, String> {
        let start = match self.peek() {
            Some(t) => t.pos,
            None => return Err(self.err_here("a column after ORDER BY")),
        };
        let kind = if let Some(Token {
            kind: TokenKind::Number(n),
            pos,
        }) = self.peek().cloned()
        {
            if n.fract() != 0.0 || n < 1.0 {
                return Err(format!(
                    "ORDER BY ordinal must be a positive whole number (character {pos})"
                ));
            }
            self.pos += 1;
            OrderKeyKind::Ordinal(n as usize)
        } else if let Some(Token {
            kind: TokenKind::Ident(name),
            ..
        }) = self.peek()
        {
            if let Some(func) = AggFunc::from_name(name) {
                if matches!(
                    self.peek_at(1),
                    Some(Token {
                        kind: TokenKind::LParen,
                        ..
                    })
                ) {
                    self.pos += 2;
                    let (arg, arg_pos) = if self.eat(&TokenKind::Star) {
                        if func != AggFunc::Count {
                            return Err(format!(
                                "{}(*) is not supported; only COUNT(*) takes * (character {start})",
                                func.name()
                            ));
                        }
                        (None, start)
                    } else {
                        let (col, col_pos) = self.parse_column_name()?;
                        (Some(col), col_pos)
                    };
                    self.expect(&TokenKind::RParen, "')' after aggregate argument")?;
                    OrderKeyKind::Aggregate { func, arg, arg_pos }
                } else {
                    let (name, pos) = self.parse_column_name()?;
                    OrderKeyKind::Name { name, pos }
                }
            } else {
                let (name, pos) = self.parse_column_name()?;
                OrderKeyKind::Name { name, pos }
            }
        } else {
            let (name, pos) = self.parse_column_name()?;
            OrderKeyKind::Name { name, pos }
        };
        let descending = if self.eat_keyword("DESC") {
            true
        } else {
            self.eat_keyword("ASC");
            false
        };
        Ok(OrderKey {
            kind,
            descending,
            pos: start,
        })
    }

    // -- WHERE expressions -------------------------------------------------

    fn parse_expr(&mut self) -> Result<Expr, String> {
        self.parse_or()
    }

    fn parse_or(&mut self) -> Result<Expr, String> {
        let mut left = self.parse_and()?;
        while self.eat_keyword("OR") {
            let right = self.parse_and()?;
            left = Expr::Or(Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn parse_and(&mut self) -> Result<Expr, String> {
        let mut left = self.parse_not()?;
        while self.eat_keyword("AND") {
            let right = self.parse_not()?;
            left = Expr::And(Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn parse_not(&mut self) -> Result<Expr, String> {
        if self.eat_keyword("NOT") {
            Ok(Expr::Not(Box::new(self.parse_not()?)))
        } else {
            self.parse_primary()
        }
    }

    fn parse_primary(&mut self) -> Result<Expr, String> {
        if self.eat(&TokenKind::LParen) {
            let inner = self.parse_expr()?;
            self.expect(&TokenKind::RParen, "')' to close parenthesised expression")?;
            return Ok(inner);
        }
        let left = self.parse_operand()?;

        // `col NOT LIKE/IN/BETWEEN ...`
        let negated = if self.at_keyword("NOT")
            && matches!(
                self.peek_at(1),
                Some(Token { kind: TokenKind::Ident(s), .. })
                    if ["LIKE", "IN", "BETWEEN"].iter().any(|k| s.eq_ignore_ascii_case(k))
            ) {
            self.pos += 1;
            true
        } else {
            false
        };

        if self.eat_keyword("LIKE") {
            let pattern = self.parse_operand()?;
            return Ok(Expr::Like {
                value: left,
                pattern,
                negated,
            });
        }
        if self.eat_keyword("IN") {
            self.expect(&TokenKind::LParen, "'(' after IN")?;
            let mut list = Vec::new();
            loop {
                list.push(self.parse_literal()?);
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
            self.expect(&TokenKind::RParen, "')' after IN list")?;
            return Ok(Expr::In {
                value: left,
                list,
                negated,
            });
        }
        if self.eat_keyword("BETWEEN") {
            let low = self.parse_operand()?;
            self.expect_keyword("AND")?;
            let high = self.parse_operand()?;
            return Ok(Expr::Between {
                value: left,
                low,
                high,
                negated,
            });
        }
        if negated {
            return Err(self.err_here("LIKE, IN, or BETWEEN after NOT"));
        }
        if self.eat_keyword("IS") {
            let is_not = self.eat_keyword("NOT");
            if self.eat_keyword("NULL") {
                return Ok(Expr::IsNull {
                    value: left,
                    negated: is_not,
                });
            }
            if self.eat_keyword("TRUE") {
                let cmp = Expr::Compare {
                    left,
                    op: CmpOp::Eq,
                    right: Operand::Literal(Literal::Bool(true)),
                };
                return Ok(if is_not {
                    Expr::Not(Box::new(cmp))
                } else {
                    cmp
                });
            }
            if self.eat_keyword("FALSE") {
                let cmp = Expr::Compare {
                    left,
                    op: CmpOp::Eq,
                    right: Operand::Literal(Literal::Bool(false)),
                };
                return Ok(if is_not {
                    Expr::Not(Box::new(cmp))
                } else {
                    cmp
                });
            }
            return Err(self.err_here("NULL, TRUE, or FALSE after IS"));
        }
        let op = match self.peek().map(|t| &t.kind) {
            Some(TokenKind::Eq) => Some(CmpOp::Eq),
            Some(TokenKind::Ne) => Some(CmpOp::Ne),
            Some(TokenKind::Lt) => Some(CmpOp::Lt),
            Some(TokenKind::Le) => Some(CmpOp::Le),
            Some(TokenKind::Gt) => Some(CmpOp::Gt),
            Some(TokenKind::Ge) => Some(CmpOp::Ge),
            _ => None,
        };
        if let Some(op) = op {
            self.pos += 1;
            let right = self.parse_operand()?;
            return Ok(Expr::Compare { left, op, right });
        }
        Ok(Expr::Truthy(left))
    }

    fn parse_operand(&mut self) -> Result<Operand, String> {
        match self.peek().cloned() {
            Some(Token {
                kind: TokenKind::Str(s),
                ..
            }) => {
                self.pos += 1;
                Ok(Operand::Literal(Literal::Str(s)))
            }
            Some(Token {
                kind: TokenKind::Number(n),
                ..
            }) => {
                self.pos += 1;
                Ok(Operand::Literal(Literal::Number(n)))
            }
            Some(Token {
                kind: TokenKind::Minus,
                ..
            }) => {
                // Signed number literal.
                if let Some(Token {
                    kind: TokenKind::Number(n),
                    ..
                }) = self.peek_at(1).cloned()
                {
                    self.pos += 2;
                    Ok(Operand::Literal(Literal::Number(-n)))
                } else {
                    Err(self.err_here("a number after '-'"))
                }
            }
            Some(Token {
                kind: TokenKind::Plus,
                ..
            }) => {
                if let Some(Token {
                    kind: TokenKind::Number(n),
                    ..
                }) = self.peek_at(1).cloned()
                {
                    self.pos += 2;
                    Ok(Operand::Literal(Literal::Number(n)))
                } else {
                    Err(self.err_here("a number after '+'"))
                }
            }
            Some(Token {
                kind: TokenKind::Ident(s),
                ..
            }) if s.eq_ignore_ascii_case("TRUE") => {
                self.pos += 1;
                Ok(Operand::Literal(Literal::Bool(true)))
            }
            Some(Token {
                kind: TokenKind::Ident(s),
                ..
            }) if s.eq_ignore_ascii_case("FALSE") => {
                self.pos += 1;
                Ok(Operand::Literal(Literal::Bool(false)))
            }
            Some(Token {
                kind: TokenKind::Ident(s),
                ..
            }) if s.eq_ignore_ascii_case("NULL") => {
                self.pos += 1;
                Ok(Operand::Literal(Literal::Null))
            }
            Some(Token {
                kind: TokenKind::Ident(_) | TokenKind::QuotedIdent(_),
                ..
            }) => {
                let (name, pos) = self.parse_column_name()?;
                Ok(Operand::Column { name, pos })
            }
            _ => Err(self.err_here("a column name or literal")),
        }
    }

    fn parse_literal(&mut self) -> Result<Literal, String> {
        match self.parse_operand()? {
            Operand::Literal(lit) => Ok(lit),
            Operand::Column { name, pos } => Err(format!(
                "expected a literal in IN list but found column '{name}' at character {pos}"
            )),
        }
    }
}

// ---------------------------------------------------------------------------
// Execution
// ---------------------------------------------------------------------------

fn cell<'a>(row: &'a [String], col: usize) -> &'a str {
    row.get(col).map(|s| s.as_str()).unwrap_or("")
}

/// Case-insensitive header lookup: lowercase header -> first index.
fn header_index(table: &Table) -> HashMap<String, usize> {
    let mut map = HashMap::new();
    for (i, h) in table.headers.iter().enumerate() {
        map.entry(h.to_lowercase()).or_insert(i);
    }
    map
}

fn resolve_column(
    table: &Table,
    index: &HashMap<String, usize>,
    name: &str,
    pos: usize,
) -> Result<usize, String> {
    index.get(&name.to_lowercase()).copied().ok_or_else(|| {
        if table.headers.is_empty() {
            format!("unknown column '{name}' at character {pos}: the table has no columns")
        } else {
            format!(
                "unknown column '{name}' at character {pos} (available columns: {})",
                table.headers.join(", ")
            )
        }
    })
}

/// One output row plus the context ORDER BY may need: a representative
/// source row (for source-column keys) and the indices, into the
/// filtered row list, of the group this row summarises (for aggregate
/// keys not present in the select list).
struct OutRow {
    cells: Vec<String>,
    source: Option<Vec<String>>,
    group: Vec<usize>,
}

fn execute(table: &Table, stmt: &Statement) -> Result<Table, String> {
    let index = header_index(table);

    // Validate WHERE columns up front so unknown names error even when
    // the table (or the filtered set) is empty.
    if let Some(expr) = &stmt.filter {
        validate_expr_columns(table, &index, expr)?;
    }
    let filtered: Vec<&Vec<String>> = table
        .rows
        .iter()
        .filter(|row| match &stmt.filter {
            None => true,
            Some(expr) => eval_expr(expr, row, &index),
        })
        .collect();

    let has_star = stmt
        .items
        .iter()
        .any(|i| matches!(i.kind, SelectItemKind::Star));
    let has_agg = stmt
        .items
        .iter()
        .any(|i| matches!(i.kind, SelectItemKind::Aggregate { .. }));
    let group_cols: Vec<usize> = stmt
        .group_by
        .iter()
        .map(|(name, pos)| resolve_column(table, &index, name, *pos))
        .collect::<Result<_, _>>()?;

    if has_star && (has_agg || !group_cols.is_empty()) {
        return Err(
            "SELECT * cannot be combined with aggregates or GROUP BY; list the columns instead"
                .to_string(),
        );
    }

    // Resolve select items to output headers + a per-row/group plan.
    enum Plan {
        /// Source column index (plain row or group column).
        Column(usize),
        Aggregate(AggFunc, Option<usize>),
    }
    let mut headers: Vec<String> = Vec::new();
    let mut plans: Vec<Plan> = Vec::new();
    for item in &stmt.items {
        match &item.kind {
            SelectItemKind::Star => {
                for (i, h) in table.headers.iter().enumerate() {
                    headers.push(h.clone());
                    plans.push(Plan::Column(i));
                }
            }
            SelectItemKind::Column { name, pos } => {
                let col = resolve_column(table, &index, name, *pos)?;
                if has_agg && group_cols.is_empty() {
                    return Err(format!(
                        "cannot mix plain column '{name}' with aggregates without GROUP BY \
                         (character {pos}); add GROUP BY {name} or remove the column"
                    ));
                }
                if !group_cols.is_empty() && !group_cols.contains(&col) {
                    return Err(format!(
                        "column '{name}' at character {pos} must appear in GROUP BY \
                         or be wrapped in an aggregate"
                    ));
                }
                headers.push(
                    item.alias
                        .clone()
                        .unwrap_or_else(|| table.headers[col].clone()),
                );
                plans.push(Plan::Column(col));
            }
            SelectItemKind::Aggregate { func, arg, arg_pos } => {
                let arg_idx = match arg {
                    None => None,
                    Some(name) => Some(resolve_column(table, &index, name, *arg_pos)?),
                };
                let default_header = match (func, arg_idx) {
                    (AggFunc::Count, None) => "COUNT(*)".to_string(),
                    (_, Some(col)) => format!("{}({})", func.name(), table.headers[col]),
                    (_, None) => format!("{}(*)", func.name()),
                };
                headers.push(item.alias.clone().unwrap_or(default_header));
                plans.push(Plan::Aggregate(*func, arg_idx));
            }
        }
    }

    // Build output rows: plain, grouped, or single aggregate row.
    let mut out: Vec<OutRow> = Vec::new();
    if !group_cols.is_empty() {
        // Groups in first-appearance order, keyed by exact cell values.
        let mut group_order: Vec<Vec<String>> = Vec::new();
        let mut groups: HashMap<Vec<String>, Vec<usize>> = HashMap::new();
        for (i, row) in filtered.iter().enumerate() {
            let key: Vec<String> = group_cols
                .iter()
                .map(|&c| cell(row, c).to_string())
                .collect();
            match groups.get_mut(&key) {
                Some(members) => members.push(i),
                None => {
                    group_order.push(key.clone());
                    groups.insert(key, vec![i]);
                }
            }
        }
        for key in group_order {
            let members = groups.remove(&key).unwrap_or_default();
            let representative = members.first().map(|&i| filtered[i].clone());
            let cells = plans
                .iter()
                .map(|plan| match plan {
                    Plan::Column(col) => representative
                        .as_ref()
                        .map(|r| cell(r, *col).to_string())
                        .unwrap_or_default(),
                    Plan::Aggregate(func, arg) => {
                        compute_aggregate(*func, *arg, &members, &filtered)
                    }
                })
                .collect();
            out.push(OutRow {
                cells,
                source: representative,
                group: members,
            });
        }
    } else if has_agg {
        let members: Vec<usize> = (0..filtered.len()).collect();
        let cells = plans
            .iter()
            .map(|plan| match plan {
                Plan::Column(_) => String::new(), // rejected above
                Plan::Aggregate(func, arg) => compute_aggregate(*func, *arg, &members, &filtered),
            })
            .collect();
        out.push(OutRow {
            cells,
            source: filtered.first().map(|r| (*r).clone()),
            group: members,
        });
    } else {
        for (i, row) in filtered.iter().enumerate() {
            let cells = plans
                .iter()
                .map(|plan| match plan {
                    Plan::Column(col) => cell(row, *col).to_string(),
                    Plan::Aggregate(..) => String::new(), // has_agg is false
                })
                .collect();
            out.push(OutRow {
                cells,
                source: Some((*row).clone()),
                group: vec![i],
            });
        }
    }

    if stmt.distinct {
        let mut seen: HashSet<Vec<String>> = HashSet::new();
        out.retain(|row| seen.insert(row.cells.clone()));
    }

    // ORDER BY: precompute each key's string value per output row,
    // then stable-sort row indices by all keys.
    if !stmt.order_by.is_empty() {
        let mut key_values: Vec<Vec<String>> = Vec::with_capacity(stmt.order_by.len());
        for key in &stmt.order_by {
            let values: Vec<String> = match &key.kind {
                OrderKeyKind::Ordinal(n) => {
                    if *n > headers.len() {
                        return Err(format!(
                            "ORDER BY {n} is out of range: the query returns {} column(s) \
                             (character {})",
                            headers.len(),
                            key.pos
                        ));
                    }
                    out.iter()
                        .map(|r| cell(&r.cells, n - 1).to_string())
                        .collect()
                }
                OrderKeyKind::Name { name, pos } => {
                    if let Some(out_col) = headers.iter().position(|h| h.eq_ignore_ascii_case(name))
                    {
                        out.iter()
                            .map(|r| cell(&r.cells, out_col).to_string())
                            .collect()
                    } else {
                        let src_col = resolve_column(table, &index, name, *pos)?;
                        out.iter()
                            .map(|r| {
                                r.source
                                    .as_ref()
                                    .map(|s| cell(s, src_col).to_string())
                                    .unwrap_or_default()
                            })
                            .collect()
                    }
                }
                OrderKeyKind::Aggregate { func, arg, arg_pos } => {
                    let arg_idx = match arg {
                        None => None,
                        Some(name) => Some(resolve_column(table, &index, name, *arg_pos)?),
                    };
                    out.iter()
                        .map(|r| compute_aggregate(*func, arg_idx, &r.group, &filtered))
                        .collect()
                }
            };
            key_values.push(values);
        }
        let mut order: Vec<usize> = (0..out.len()).collect();
        order.sort_by(|&a, &b| {
            for (k, key) in stmt.order_by.iter().enumerate() {
                let ord = compare_cells(&key_values[k][a], &key_values[k][b]);
                let ord = if key.descending { ord.reverse() } else { ord };
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            Ordering::Equal
        });
        let mut sorted: Vec<OutRow> = Vec::with_capacity(out.len());
        let mut slots: Vec<Option<OutRow>> = out.into_iter().map(Some).collect();
        for i in order {
            if let Some(row) = slots[i].take() {
                sorted.push(row);
            }
        }
        out = sorted;
    }

    let rows: Vec<Vec<String>> = out
        .into_iter()
        .skip(stmt.offset)
        .take(stmt.limit.unwrap_or(usize::MAX))
        .map(|r| r.cells)
        .collect();
    Ok(Table { headers, rows })
}

fn compute_aggregate(
    func: AggFunc,
    arg: Option<usize>,
    members: &[usize],
    filtered: &[&Vec<String>],
) -> String {
    match func {
        AggFunc::Count => match arg {
            None => members.len().to_string(),
            Some(col) => members
                .iter()
                .filter(|&&i| !cell(filtered[i], col).trim().is_empty())
                .count()
                .to_string(),
        },
        AggFunc::Sum | AggFunc::Avg => {
            let col = arg.unwrap_or(0);
            let mut sum = 0.0f64;
            let mut n = 0usize;
            for &i in members {
                if let Some(v) = parse_number(cell(filtered[i], col)) {
                    sum += v;
                    n += 1;
                }
            }
            if n == 0 {
                String::new()
            } else if func == AggFunc::Sum {
                format_number(sum)
            } else {
                format_number(sum / n as f64)
            }
        }
        AggFunc::Min | AggFunc::Max => {
            let col = arg.unwrap_or(0);
            let values: Vec<&str> = members
                .iter()
                .map(|&i| cell(filtered[i], col))
                .filter(|v| !v.trim().is_empty())
                .collect();
            if values.is_empty() {
                return String::new();
            }
            if values.iter().all(|v| parse_number(v).is_some()) {
                let mut best = parse_number(values[0]).unwrap_or(0.0);
                for v in &values[1..] {
                    let n = parse_number(v).unwrap_or(0.0);
                    best = if func == AggFunc::Min {
                        best.min(n)
                    } else {
                        best.max(n)
                    };
                }
                format_number(best)
            } else {
                let mut best = values[0];
                for v in &values[1..] {
                    let ord = v.to_lowercase().cmp(&best.to_lowercase());
                    if (func == AggFunc::Min && ord == Ordering::Less)
                        || (func == AggFunc::Max && ord == Ordering::Greater)
                    {
                        best = v;
                    }
                }
                best.to_string()
            }
        }
    }
}

// ---------------------------------------------------------------------------
// WHERE evaluation
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum Value {
    Null,
    Str(String),
    Number(f64),
    Bool(bool),
}

fn operand_value(operand: &Operand, row: &[String], index: &HashMap<String, usize>) -> Value {
    match operand {
        Operand::Column { name, .. } => {
            let col = index
                .get(&name.to_lowercase())
                .copied()
                .unwrap_or(usize::MAX);
            let raw = cell(row, col);
            if raw.trim().is_empty() {
                Value::Null
            } else {
                Value::Str(raw.to_string())
            }
        }
        Operand::Literal(Literal::Str(s)) => Value::Str(s.clone()),
        Operand::Literal(Literal::Number(n)) => Value::Number(*n),
        Operand::Literal(Literal::Bool(b)) => Value::Bool(*b),
        Operand::Literal(Literal::Null) => Value::Null,
    }
}

fn validate_expr_columns(
    table: &Table,
    index: &HashMap<String, usize>,
    expr: &Expr,
) -> Result<(), String> {
    fn check_operand(
        table: &Table,
        index: &HashMap<String, usize>,
        operand: &Operand,
    ) -> Result<(), String> {
        if let Operand::Column { name, pos } = operand {
            resolve_column(table, index, name, *pos)?;
        }
        Ok(())
    }
    match expr {
        Expr::Or(a, b) | Expr::And(a, b) => {
            validate_expr_columns(table, index, a)?;
            validate_expr_columns(table, index, b)
        }
        Expr::Not(a) => validate_expr_columns(table, index, a),
        Expr::Compare { left, right, .. } => {
            check_operand(table, index, left)?;
            check_operand(table, index, right)
        }
        Expr::Like { value, pattern, .. } => {
            check_operand(table, index, value)?;
            check_operand(table, index, pattern)
        }
        Expr::IsNull { value, .. } | Expr::In { value, .. } | Expr::Truthy(value) => {
            check_operand(table, index, value)
        }
        Expr::Between {
            value, low, high, ..
        } => {
            check_operand(table, index, value)?;
            check_operand(table, index, low)?;
            check_operand(table, index, high)
        }
    }
}

fn eval_expr(expr: &Expr, row: &[String], index: &HashMap<String, usize>) -> bool {
    match expr {
        Expr::Or(a, b) => eval_expr(a, row, index) || eval_expr(b, row, index),
        Expr::And(a, b) => eval_expr(a, row, index) && eval_expr(b, row, index),
        Expr::Not(a) => !eval_expr(a, row, index),
        Expr::Compare { left, op, right } => {
            let l = operand_value(left, row, index);
            let r = operand_value(right, row, index);
            match compare_values(&l, &r) {
                None => false, // NULL comparison is never true
                Some(ord) => match op {
                    CmpOp::Eq => ord == Ordering::Equal,
                    CmpOp::Ne => ord != Ordering::Equal,
                    CmpOp::Lt => ord == Ordering::Less,
                    CmpOp::Le => ord != Ordering::Greater,
                    CmpOp::Gt => ord == Ordering::Greater,
                    CmpOp::Ge => ord != Ordering::Less,
                },
            }
        }
        Expr::Like {
            value,
            pattern,
            negated,
        } => {
            let v = operand_value(value, row, index);
            let p = operand_value(pattern, row, index);
            match (value_text(&v), value_text(&p)) {
                (Some(text), Some(pat)) => like_match(&text, &pat) != *negated,
                _ => false,
            }
        }
        Expr::IsNull { value, negated } => {
            (operand_value(value, row, index) == Value::Null) != *negated
        }
        Expr::In {
            value,
            list,
            negated,
        } => {
            let v = operand_value(value, row, index);
            if v == Value::Null {
                return false;
            }
            let found = list.iter().any(|lit| {
                let lv = match lit {
                    Literal::Str(s) => Value::Str(s.clone()),
                    Literal::Number(n) => Value::Number(*n),
                    Literal::Bool(b) => Value::Bool(*b),
                    Literal::Null => Value::Null,
                };
                compare_values(&v, &lv) == Some(Ordering::Equal)
            });
            found != *negated
        }
        Expr::Between {
            value,
            low,
            high,
            negated,
        } => {
            let v = operand_value(value, row, index);
            let lo = operand_value(low, row, index);
            let hi = operand_value(high, row, index);
            let inside = matches!(
                compare_values(&v, &lo),
                Some(Ordering::Greater | Ordering::Equal)
            ) && matches!(
                compare_values(&v, &hi),
                Some(Ordering::Less | Ordering::Equal)
            );
            // NULL anywhere makes BETWEEN false, and NOT BETWEEN of a
            // NULL is still not true (SQL three-valued logic).
            if v == Value::Null || lo == Value::Null || hi == Value::Null {
                false
            } else {
                inside != *negated
            }
        }
        Expr::Truthy(operand) => truthy(&operand_value(operand, row, index)),
    }
}

fn value_text(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::Str(s) => Some(s.clone()),
        Value::Number(n) => Some(format_number(*n)),
        Value::Bool(b) => Some(b.to_string()),
    }
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => *n != 0.0,
        Value::Str(s) => match s.trim().to_ascii_lowercase().as_str() {
            "" | "false" | "no" | "0" => false,
            _ => parse_number(s).map_or(true, |n| n != 0.0),
        },
    }
}

fn parse_bool(text: &str) -> Option<bool> {
    match text.trim().to_ascii_lowercase().as_str() {
        "true" | "yes" => Some(true),
        "false" | "no" => Some(false),
        _ => None,
    }
}

/// Numeric-aware, case-insensitive comparison. `None` when either side
/// is NULL. Booleans compare against boolean-ish text (`true`/`yes`/…)
/// or 1/0 numbers.
fn compare_values(a: &Value, b: &Value) -> Option<Ordering> {
    if *a == Value::Null || *b == Value::Null {
        return None;
    }
    if let (Value::Bool(x), Value::Bool(y)) = (a, b) {
        return Some(x.cmp(y));
    }
    if let Value::Bool(x) = a {
        if let Some(y) = bool_coerce(b) {
            return Some(x.cmp(&y));
        }
    }
    if let Value::Bool(y) = b {
        if let Some(x) = bool_coerce(a) {
            return Some(x.cmp(y));
        }
    }
    let num_a = match a {
        Value::Number(n) => Some(*n),
        Value::Str(s) => parse_number(s),
        _ => None,
    };
    let num_b = match b {
        Value::Number(n) => Some(*n),
        Value::Str(s) => parse_number(s),
        _ => None,
    };
    if let (Some(x), Some(y)) = (num_a, num_b) {
        return x.partial_cmp(&y);
    }
    let text_a = value_text(a).unwrap_or_default();
    let text_b = value_text(b).unwrap_or_default();
    Some(text_a.to_lowercase().cmp(&text_b.to_lowercase()))
}

fn bool_coerce(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(b) => Some(*b),
        Value::Number(n) => {
            if *n == 1.0 {
                Some(true)
            } else if *n == 0.0 {
                Some(false)
            } else {
                None
            }
        }
        Value::Str(s) => parse_bool(s).or_else(|| match parse_number(s) {
            Some(1.0) => Some(true),
            Some(0.0) => Some(false),
            _ => None,
        }),
        Value::Null => None,
    }
}

/// SQL `LIKE`: `%` matches any run, `_` one character, `\` escapes the
/// next character. Case-insensitive. Classic two-pointer wildcard match
/// with backtracking to the last `%`.
fn like_match(text: &str, pattern: &str) -> bool {
    #[derive(Clone, Copy, PartialEq)]
    enum Pat {
        Lit(char),
        One,
        Any,
    }
    let mut pat: Vec<Pat> = Vec::new();
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        match c {
            '%' => pat.push(Pat::Any),
            '_' => pat.push(Pat::One),
            '\\' => match chars.next() {
                Some(escaped) => {
                    for lc in escaped.to_lowercase() {
                        pat.push(Pat::Lit(lc));
                    }
                }
                None => pat.push(Pat::Lit('\\')),
            },
            other => {
                for lc in other.to_lowercase() {
                    pat.push(Pat::Lit(lc));
                }
            }
        }
    }
    let text: Vec<char> = text.chars().flat_map(|c| c.to_lowercase()).collect();
    let (mut t, mut p) = (0usize, 0usize);
    let (mut star_p, mut star_t) = (usize::MAX, 0usize);
    while t < text.len() {
        if p < pat.len() && (pat[p] == Pat::One || pat[p] == Pat::Lit(text[t])) {
            t += 1;
            p += 1;
        } else if p < pat.len() && pat[p] == Pat::Any {
            star_p = p;
            star_t = t;
            p += 1;
        } else if star_p != usize::MAX {
            p = star_p + 1;
            star_t += 1;
            t = star_t;
        } else {
            return false;
        }
    }
    while p < pat.len() && pat[p] == Pat::Any {
        p += 1;
    }
    p == pat.len()
}

// ---------------------------------------------------------------------------
// Shared scalar helpers
// ---------------------------------------------------------------------------

/// Parse a cell as a finite number (trimmed). `NaN`/`inf` text is not
/// numeric for our purposes.
fn parse_number(text: &str) -> Option<f64> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    match trimmed.parse::<f64>() {
        Ok(n) if n.is_finite() => Some(n),
        _ => None,
    }
}

/// Format a computed number without float noise: integers bare,
/// fractions trimmed to at most 10 decimal places.
fn format_number(n: f64) -> String {
    if !n.is_finite() {
        return String::new();
    }
    if n == n.trunc() && n.abs() < 9.0e15 {
        return format!("{}", n as i64);
    }
    if n.abs() >= 1.0e-9 && n.abs() < 1.0e15 {
        let fixed = format!("{n:.10}");
        let trimmed = fixed.trim_end_matches('0').trim_end_matches('.');
        return trimmed.to_string();
    }
    format!("{n}")
}

/// Numeric-aware, case-insensitive cell comparison for sorting; empty
/// (NULL) cells sort first ascending. Mirrors `data_view` ordering.
fn compare_cells(a: &str, b: &str) -> Ordering {
    let (a, b) = (a.trim(), b.trim());
    match (a.is_empty(), b.is_empty()) {
        (true, true) => return Ordering::Equal,
        (true, false) => return Ordering::Less,
        (false, true) => return Ordering::Greater,
        (false, false) => {}
    }
    if let (Some(x), Some(y)) = (parse_number(a), parse_number(b)) {
        return x.partial_cmp(&y).unwrap_or(Ordering::Equal);
    }
    a.to_lowercase()
        .cmp(&b.to_lowercase())
        .then_with(|| a.cmp(b))
}

// ---------------------------------------------------------------------------
// Exporters
// ---------------------------------------------------------------------------

/// RFC 4180 CSV: CRLF line endings, fields quoted when they contain a
/// comma, quote, CR, or LF, embedded quotes doubled. A table with no
/// headers exports as the empty string.
pub fn export_csv(table: &Table) -> String {
    if table.headers.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    let mut write_row = |row: &[String], out: &mut String| {
        for (i, _) in table.headers.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let value = cell(row, i);
            if value.contains([',', '"', '\r', '\n']) {
                out.push('"');
                out.push_str(&value.replace('"', "\"\""));
                out.push('"');
            } else {
                out.push_str(value);
            }
        }
        out.push_str("\r\n");
    };
    write_row(&table.headers.clone(), &mut out);
    for row in &table.rows {
        write_row(row, &mut out);
    }
    out
}

/// Tab-separated values, LF line endings. Tabs and newlines inside
/// cells are flattened to spaces so the grid stays rectangular.
pub fn export_tsv(table: &Table) -> String {
    if table.headers.is_empty() {
        return String::new();
    }
    let flatten = |value: &str| -> String {
        value
            .chars()
            .map(|c| match c {
                '\t' | '\n' | '\r' => ' ',
                other => other,
            })
            .collect()
    };
    let mut lines: Vec<String> = Vec::with_capacity(table.rows.len() + 1);
    let render = |row: &[String]| -> String {
        (0..table.headers.len())
            .map(|i| flatten(cell(row, i)))
            .collect::<Vec<_>>()
            .join("\t")
    };
    lines.push(render(&table.headers));
    for row in &table.rows {
        lines.push(render(row));
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// JSON array of objects, pretty-printed. Cell types are inferred:
/// empty → `null`, `true`/`false` → boolean, numeric text → number
/// (integer text stays an integer; leading-zero text like `007` stays
/// a string so identifiers survive), everything else a string.
/// Duplicate headers are disambiguated as `name`, `name (2)`, … so no
/// column is silently dropped.
pub fn export_json(table: &Table) -> String {
    let mut keys: Vec<String> = Vec::with_capacity(table.headers.len());
    let mut seen: HashMap<String, usize> = HashMap::new();
    for header in &table.headers {
        let count = seen.entry(header.clone()).or_insert(0);
        *count += 1;
        if *count == 1 {
            keys.push(header.clone());
        } else {
            keys.push(format!("{header} ({count})"));
        }
    }
    let array: Vec<serde_json::Value> = table
        .rows
        .iter()
        .map(|row| {
            let mut obj = serde_json::Map::new();
            for (i, key) in keys.iter().enumerate() {
                obj.insert(key.clone(), json_cell(cell(row, i)));
            }
            serde_json::Value::Object(obj)
        })
        .collect();
    serde_json::to_string_pretty(&serde_json::Value::Array(array))
        .unwrap_or_else(|_| "[]".to_string())
}

fn json_cell(value: &str) -> serde_json::Value {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return serde_json::Value::Null;
    }
    match trimmed.to_ascii_lowercase().as_str() {
        "true" => return serde_json::Value::Bool(true),
        "false" => return serde_json::Value::Bool(false),
        _ => {}
    }
    // Keep leading-zero identifiers ("007", "0123") as strings, but
    // "0", "0.5", and "-0.5" are plain numbers.
    let digits = trimmed.trim_start_matches(['-', '+']);
    let leading_zero_id =
        digits.len() > 1 && digits.starts_with('0') && digits.chars().all(|c| c.is_ascii_digit());
    if !leading_zero_id {
        if let Ok(i) = trimmed.parse::<i64>() {
            return serde_json::Value::Number(i.into());
        }
        if let Ok(u) = trimmed.parse::<u64>() {
            return serde_json::Value::Number(u.into());
        }
        if let Some(n) = parse_number(trimmed) {
            if let Some(num) = serde_json::Number::from_f64(n) {
                return serde_json::Value::Number(num);
            }
        }
    }
    serde_json::Value::String(value.to_string())
}

/// GitHub-flavoured Markdown table with aligned (padded) columns.
/// Pipes are escaped as `\|`, backslashes doubled, newlines become
/// `<br>`. A table with no headers exports as the empty string.
pub fn export_markdown(table: &Table) -> String {
    if table.headers.is_empty() {
        return String::new();
    }
    let escape = |value: &str| -> String {
        value
            .replace('\\', "\\\\")
            .replace('|', "\\|")
            .replace("\r\n", "<br>")
            .replace(['\n', '\r'], "<br>")
    };
    let display: Vec<Vec<String>> = std::iter::once(&table.headers)
        .chain(table.rows.iter())
        .map(|row| {
            (0..table.headers.len())
                .map(|i| escape(cell(row, i)))
                .collect()
        })
        .collect();
    let widths: Vec<usize> = (0..table.headers.len())
        .map(|c| {
            display
                .iter()
                .map(|row| row[c].chars().count())
                .max()
                .unwrap_or(0)
                .max(3)
        })
        .collect();
    let render = |row: &[String]| -> String {
        let cells: Vec<String> = row
            .iter()
            .enumerate()
            .map(|(c, v)| format!("{v:<width$}", width = widths[c]))
            .collect();
        format!("| {} |", cells.join(" | "))
    };
    let mut lines = vec![render(&display[0])];
    lines.push(format!(
        "| {} |",
        widths
            .iter()
            .map(|w| "-".repeat(*w))
            .collect::<Vec<_>>()
            .join(" | ")
    ));
    for row in &display[1..] {
        lines.push(render(row));
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// A standalone HTML `<table>` with `<thead>`/`<tbody>`; all cell text
/// is HTML-escaped (`& < > " '`).
pub fn export_html(table: &Table) -> String {
    let escape = |value: &str| -> String {
        let mut out = String::with_capacity(value.len());
        for c in value.chars() {
            match c {
                '&' => out.push_str("&amp;"),
                '<' => out.push_str("&lt;"),
                '>' => out.push_str("&gt;"),
                '"' => out.push_str("&quot;"),
                '\'' => out.push_str("&#39;"),
                other => out.push(other),
            }
        }
        out
    };
    let mut out = String::from("<table>\n<thead>\n<tr>");
    for header in &table.headers {
        out.push_str(&format!("<th>{}</th>", escape(header)));
    }
    out.push_str("</tr>\n</thead>\n<tbody>\n");
    for row in &table.rows {
        out.push_str("<tr>");
        for i in 0..table.headers.len() {
            out.push_str(&format!("<td>{}</td>", escape(cell(row, i))));
        }
        out.push_str("</tr>\n");
    }
    out.push_str("</tbody>\n</table>\n");
    out
}

// ---------------------------------------------------------------------------
// Column profiling
// ---------------------------------------------------------------------------

/// Profile of one column: completeness, cardinality, numeric
/// distribution, most frequent values, and an inferred type.
#[derive(Debug, Clone, PartialEq)]
pub struct ColumnProfile {
    pub header: String,
    /// Total data rows in the table.
    pub rows: usize,
    /// Cells that are empty/whitespace (NULL).
    pub empty: usize,
    /// Distinct non-empty values (exact match).
    pub distinct: usize,
    /// Non-empty cells that parse as finite numbers.
    pub numeric: usize,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub mean: Option<f64>,
    pub median: Option<f64>,
    /// Population standard deviation of the numeric cells.
    pub stdev: Option<f64>,
    /// Up to 5 most frequent non-empty values: (value, count), count
    /// descending, ties broken by value ascending (case-insensitive).
    pub top_values: Vec<(String, usize)>,
    /// One of `integer`, `float`, `boolean`, `date`, `text`, `empty`.
    pub inferred_type: String,
}

impl ColumnProfile {
    /// One-line human summary, e.g.
    /// `price (float): 12 rows, 1 empty, 9 distinct, min 2.5, max 99, mean 40.25, median 30, stdev 12.3; top: 10 (3), 20 (2)`.
    pub fn summary(&self) -> String {
        let one_line = |s: &str| -> String {
            s.chars()
                .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
                .collect()
        };
        let mut out = format!(
            "{} ({}): {} rows, {} empty, {} distinct",
            one_line(&self.header),
            self.inferred_type,
            self.rows,
            self.empty,
            self.distinct
        );
        if let (Some(min), Some(max), Some(mean), Some(median), Some(stdev)) =
            (self.min, self.max, self.mean, self.median, self.stdev)
        {
            out.push_str(&format!(
                ", min {}, max {}, mean {}, median {}, stdev {}",
                format_number(min),
                format_number(max),
                format_number(mean),
                format_number(median),
                format_number(stdev)
            ));
        }
        if !self.top_values.is_empty() {
            let tops: Vec<String> = self
                .top_values
                .iter()
                .map(|(v, n)| format!("{} ({n})", one_line(v)))
                .collect();
            out.push_str(&format!("; top: {}", tops.join(", ")));
        }
        out
    }
}

/// Profile every column of `table`, in header order.
pub fn profile(table: &Table) -> Vec<ColumnProfile> {
    (0..table.headers.len())
        .map(|col| profile_column(table, col))
        .collect()
}

fn profile_column(table: &Table, col: usize) -> ColumnProfile {
    let mut empty = 0usize;
    let mut counts: HashMap<&str, usize> = HashMap::new();
    let mut numbers: Vec<f64> = Vec::new();
    for row in &table.rows {
        let value = cell(row, col);
        if value.trim().is_empty() {
            empty += 1;
            continue;
        }
        *counts.entry(value).or_insert(0) += 1;
        if let Some(n) = parse_number(value) {
            numbers.push(n);
        }
    }
    let distinct = counts.len();

    let (min, max, mean, median, stdev) = if numbers.is_empty() {
        (None, None, None, None, None)
    } else {
        let mut sorted = numbers.clone();
        sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
        let n = sorted.len() as f64;
        let mean = sorted.iter().sum::<f64>() / n;
        let median = if sorted.len() % 2 == 1 {
            sorted[sorted.len() / 2]
        } else {
            (sorted[sorted.len() / 2 - 1] + sorted[sorted.len() / 2]) / 2.0
        };
        let variance = sorted.iter().map(|v| (v - mean) * (v - mean)).sum::<f64>() / n;
        (
            Some(sorted[0]),
            Some(sorted[sorted.len() - 1]),
            Some(mean),
            Some(median),
            Some(variance.sqrt()),
        )
    };

    let mut top_values: Vec<(String, usize)> =
        counts.iter().map(|(v, n)| (v.to_string(), *n)).collect();
    top_values.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase()))
            .then_with(|| a.0.cmp(&b.0))
    });
    top_values.truncate(5);

    ColumnProfile {
        header: table.headers[col].clone(),
        rows: table.rows.len(),
        empty,
        distinct,
        numeric: numbers.len(),
        min,
        max,
        mean,
        median,
        stdev,
        top_values,
        inferred_type: infer_type(table, col).to_string(),
    }
}

/// Infer a column type from its non-empty cells. Strict: every
/// non-empty cell must fit, otherwise the column is `text`.
fn infer_type(table: &Table, col: usize) -> &'static str {
    let values: Vec<&str> = table
        .rows
        .iter()
        .map(|row| cell(row, col).trim())
        .filter(|v| !v.is_empty())
        .collect();
    if values.is_empty() {
        return "empty";
    }
    if values.iter().all(|v| is_integer_text(v)) {
        return "integer";
    }
    if values.iter().all(|v| parse_number(v).is_some()) {
        return "float";
    }
    if values
        .iter()
        .all(|v| matches!(v.to_ascii_lowercase().as_str(), "true" | "false"))
    {
        return "boolean";
    }
    if values.iter().all(|v| is_dateish(v)) {
        return "date";
    }
    "text"
}

fn is_integer_text(value: &str) -> bool {
    let digits = value.strip_prefix(['-', '+']).unwrap_or(value);
    !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit())
}

/// Recognise common date shapes with sane month/day ranges:
/// `YYYY-MM-DD` (optionally followed by a time), `YYYY/MM/DD`, and
/// `MM/DD/YYYY`. Deliberately conservative — anything ambiguous or
/// out of range is text, not a date.
fn is_dateish(value: &str) -> bool {
    let date_part = value.split(['T', ' ']).next().unwrap_or(value).trim();
    let valid_ymd = |y: &str, m: &str, d: &str| -> bool {
        let (Ok(y), Ok(m), Ok(d)) = (y.parse::<u32>(), m.parse::<u32>(), d.parse::<u32>()) else {
            return false;
        };
        (1000..=9999).contains(&y) && (1..=12).contains(&m) && (1..=31).contains(&d)
    };
    for sep in ['-', '/'] {
        let parts: Vec<&str> = date_part.split(sep).collect();
        if parts.len() == 3 && parts.iter().all(|p| is_integer_text(p)) {
            // YYYY<sep>MM<sep>DD
            if parts[0].len() == 4 && valid_ymd(parts[0], parts[1], parts[2]) {
                return true;
            }
            // MM/DD/YYYY
            if sep == '/' && parts[2].len() == 4 && valid_ymd(parts[2], parts[0], parts[1]) {
                return true;
            }
        }
    }
    false
}

// ---------------------------------------------------------------------------
// Pivot / cross-tab
// ---------------------------------------------------------------------------

/// Cross-tabulate `table`: distinct `row_col` values become rows,
/// distinct `col_col` values become columns (both sorted numeric-aware,
/// case-insensitive; empty values are labelled `(empty)`). Each cell
/// is the row count for that combination, or — when `value_col` is
/// given — the sum of that column's numeric cells (non-numeric cells
/// contribute nothing). A `Total` column and a final `Total` row are
/// appended. Column names resolve case-insensitively.
pub fn pivot(
    table: &Table,
    row_col: &str,
    col_col: &str,
    value_col: Option<&str>,
) -> Result<Table, String> {
    let index = header_index(table);
    let row_idx = resolve_column(table, &index, row_col, 1)?;
    let col_idx = resolve_column(table, &index, col_col, 1)?;
    let value_idx = match value_col {
        Some(name) => Some(resolve_column(table, &index, name, 1)?),
        None => None,
    };

    let mut row_values: Vec<String> = Vec::new();
    let mut col_values: Vec<String> = Vec::new();
    // (row value, col value) -> accumulated count/sum.
    let mut cells: HashMap<(String, String), f64> = HashMap::new();
    for row in &table.rows {
        let rv = cell(row, row_idx).to_string();
        let cv = cell(row, col_idx).to_string();
        if !row_values.contains(&rv) {
            row_values.push(rv.clone());
        }
        if !col_values.contains(&cv) {
            col_values.push(cv.clone());
        }
        let add = match value_idx {
            None => 1.0,
            Some(v) => parse_number(cell(row, v)).unwrap_or(0.0),
        };
        *cells.entry((rv, cv)).or_insert(0.0) += add;
    }
    row_values.sort_by(|a, b| compare_cells(a, b));
    col_values.sort_by(|a, b| compare_cells(a, b));

    let label = |v: &str| -> String {
        if v.trim().is_empty() {
            "(empty)".to_string()
        } else {
            v.to_string()
        }
    };
    let mut headers: Vec<String> = vec![table.headers[row_idx].clone()];
    headers.extend(col_values.iter().map(|v| label(v)));
    headers.push("Total".to_string());

    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut col_totals = vec![0.0f64; col_values.len()];
    for rv in &row_values {
        let mut out_row = vec![label(rv)];
        let mut row_total = 0.0f64;
        for (ci, cv) in col_values.iter().enumerate() {
            let value = cells.get(&(rv.clone(), cv.clone())).copied().unwrap_or(0.0);
            row_total += value;
            col_totals[ci] += value;
            out_row.push(format_number(value));
        }
        out_row.push(format_number(row_total));
        rows.push(out_row);
    }
    let mut total_row = vec!["Total".to_string()];
    let mut grand = 0.0f64;
    for total in &col_totals {
        grand += total;
        total_row.push(format_number(*total));
    }
    total_row.push(format_number(grand));
    rows.push(total_row);

    Ok(Table { headers, rows })
}

// ---------------------------------------------------------------------------
// Tests (written, not run here — see crate testing cadence)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn make(headers: &[&str], rows: &[&[&str]]) -> Table {
        Table {
            headers: headers.iter().map(|s| s.to_string()).collect(),
            rows: rows
                .iter()
                .map(|r| r.iter().map(|s| s.to_string()).collect())
                .collect(),
        }
    }

    fn people() -> Table {
        make(
            &["name", "city", "age", "salary", "active"],
            &[
                &["Ada", "London", "36", "100", "true"],
                &["Grace", "NYC", "85", "200", "true"],
                &["Alan", "London", "41", "150", "false"],
                &["Edsger", "", "72", "", "true"],
                &["O'Brien", "Dublin", "50", "x", "false"],
            ],
        )
    }

    fn col(table: &Table, idx: usize) -> Vec<&str> {
        table.rows.iter().map(|r| r[idx].as_str()).collect()
    }

    #[test]
    fn select_star_columns_alias_and_case() {
        let t = people();
        let all = query(&t, "SELECT * FROM t").unwrap();
        assert_eq!(all.headers, t.headers);
        assert_eq!(all.rows.len(), 5);

        let some = query(&t, "select NAME, age as years, city town from people;").unwrap();
        assert_eq!(some.headers, vec!["name", "years", "town"]);
        assert_eq!(some.rows[0], vec!["Ada", "36", "London"]);

        // Qualified names and a missing FROM both work.
        let qualified = query(&t, "SELECT t.name FROM t WHERE t.age > 80").unwrap();
        assert_eq!(col(&qualified, 0), vec!["Grace"]);
        let no_from = query(&t, "SELECT name WHERE age < 40").unwrap();
        assert_eq!(col(&no_from, 0), vec!["Ada"]);
    }

    #[test]
    fn bracketed_and_quoted_identifiers_with_spaces() {
        let t = make(
            &["full name", "home town"],
            &[&["Ada Lovelace", "London"], &["Alan Turing", "London"]],
        );
        let out = query(
            &t,
            "SELECT [full name] AS \"Who\", [home town] FROM t WHERE [home town] = 'london'",
        )
        .unwrap();
        assert_eq!(out.headers, vec!["Who", "home town"]);
        assert_eq!(out.rows.len(), 2);
    }

    #[test]
    fn where_comparisons_numeric_aware_and_case_insensitive() {
        let t = people();
        // Numeric, not lexicographic: 85 and 72 are > 40, 36 is not,
        // even though the literal is quoted text.
        let out = query(&t, "SELECT name FROM t WHERE age > '40' ORDER BY age").unwrap();
        assert_eq!(col(&out, 0), vec!["Alan", "O'Brien", "Edsger", "Grace"]);

        let out = query(&t, "SELECT name FROM t WHERE city = 'london'").unwrap();
        assert_eq!(col(&out, 0), vec!["Ada", "Alan"]);

        let out = query(
            &t,
            "SELECT name FROM t WHERE city <> 'London' AND age <= 50",
        )
        .unwrap();
        assert_eq!(col(&out, 0), vec!["O'Brien"]);

        let out = query(&t, "SELECT name FROM t WHERE salary >= 150").unwrap();
        assert_eq!(col(&out, 0), vec!["Grace", "Alan"]); // '' and 'x' never match

        // Column-to-column comparison.
        let out = query(&t, "SELECT name FROM t WHERE salary > age").unwrap();
        assert_eq!(col(&out, 0), vec!["Ada", "Grace", "Alan"]);
    }

    #[test]
    fn where_boolean_logic_precedence_and_parens() {
        let t = people();
        // AND binds tighter than OR.
        let out = query(
            &t,
            "SELECT name FROM t WHERE city = 'NYC' OR city = 'London' AND age > 40",
        )
        .unwrap();
        assert_eq!(col(&out, 0), vec!["Grace", "Alan"]);

        let out = query(
            &t,
            "SELECT name FROM t WHERE (city = 'NYC' OR city = 'London') AND age > 40",
        )
        .unwrap();
        assert_eq!(col(&out, 0), vec!["Grace", "Alan"]);

        let out = query(
            &t,
            "SELECT name FROM t WHERE NOT city = 'London' AND age < 60",
        )
        .unwrap();
        assert_eq!(col(&out, 0), vec!["O'Brien"]);

        let out = query(&t, "SELECT name FROM t WHERE active = TRUE").unwrap();
        assert_eq!(col(&out, 0), vec!["Ada", "Grace", "Edsger"]);
        let out = query(&t, "SELECT name FROM t WHERE active").unwrap();
        assert_eq!(col(&out, 0), vec!["Ada", "Grace", "Edsger"]);
        let out = query(&t, "SELECT name FROM t WHERE active IS FALSE").unwrap();
        assert_eq!(col(&out, 0), vec!["Alan", "O'Brien"]);
    }

    #[test]
    fn where_like_in_null_between() {
        let t = people();
        let out = query(&t, "SELECT name FROM t WHERE name LIKE 'a%'").unwrap();
        assert_eq!(col(&out, 0), vec!["Ada", "Alan"]);
        let out = query(&t, "SELECT name FROM t WHERE name LIKE '_da'").unwrap();
        assert_eq!(col(&out, 0), vec!["Ada"]);
        let out = query(&t, "SELECT name FROM t WHERE name NOT LIKE '%a%'").unwrap();
        assert_eq!(col(&out, 0), vec!["Edsger", "O'Brien"]);

        let notes = make(&["note"], &[&["100%"], &["1000"], &["50%"]]);
        let out = query(&notes, r"SELECT note FROM t WHERE note LIKE '100\%'").unwrap();
        assert_eq!(col(&out, 0), vec!["100%"]);

        let out = query(&t, "SELECT name FROM t WHERE city IN ('NYC', 'Dublin')").unwrap();
        assert_eq!(col(&out, 0), vec!["Grace", "O'Brien"]);
        let out = query(&t, "SELECT name FROM t WHERE age IN (36, 85, -1)").unwrap();
        assert_eq!(col(&out, 0), vec!["Ada", "Grace"]);
        let out = query(&t, "SELECT name FROM t WHERE age NOT IN (36, 85)").unwrap();
        assert_eq!(col(&out, 0), vec!["Alan", "Edsger", "O'Brien"]);

        let out = query(&t, "SELECT name FROM t WHERE city IS NULL").unwrap();
        assert_eq!(col(&out, 0), vec!["Edsger"]);
        let out = query(&t, "SELECT name FROM t WHERE salary IS NOT NULL").unwrap();
        assert_eq!(out.rows.len(), 4);

        let out = query(
            &t,
            "SELECT name FROM t WHERE age BETWEEN 40 AND 72 ORDER BY age",
        )
        .unwrap();
        assert_eq!(col(&out, 0), vec!["Alan", "O'Brien", "Edsger"]);
        let out = query(&t, "SELECT name FROM t WHERE age NOT BETWEEN 40 AND 72").unwrap();
        assert_eq!(col(&out, 0), vec!["Ada", "Grace"]);
    }

    #[test]
    fn string_literal_quote_escape() {
        let t = people();
        let out = query(&t, "SELECT city FROM t WHERE name = 'O''Brien'").unwrap();
        assert_eq!(col(&out, 0), vec!["Dublin"]);
    }

    #[test]
    fn aggregates_without_group_by() {
        let t = people();
        let out = query(
            &t,
            "SELECT COUNT(*) AS n, COUNT(salary) AS paid, SUM(salary) AS total, \
             AVG(salary) AS mean, MIN(age) AS youngest, MAX(age) AS oldest, \
             MIN(name) AS first FROM t",
        )
        .unwrap();
        assert_eq!(
            out.headers,
            vec!["n", "paid", "total", "mean", "youngest", "oldest", "first"]
        );
        // salary 'x' and '' are skipped by SUM/AVG; COUNT(salary) counts 'x'.
        assert_eq!(out.rows[0], vec!["5", "4", "450", "150", "36", "85", "Ada"]);

        // Default aggregate headers.
        let out = query(&t, "SELECT COUNT(*), SUM(age) FROM t").unwrap();
        assert_eq!(out.headers, vec!["COUNT(*)", "SUM(age)"]);
        assert_eq!(out.rows[0], vec!["5", "284"]);

        // Aggregates over an empty filtered set still return one row.
        let out = query(
            &t,
            "SELECT COUNT(*) AS n, SUM(salary) AS s, AVG(age) AS a FROM t WHERE age > 1000",
        )
        .unwrap();
        assert_eq!(
            out.rows,
            vec![vec!["0".to_string(), String::new(), String::new()]]
        );
    }

    #[test]
    fn group_by_with_aggregates_and_ordering() {
        let t = people();
        let out = query(
            &t,
            "SELECT city, COUNT(*) AS n, SUM(salary) AS total FROM t \
             WHERE city IS NOT NULL GROUP BY city ORDER BY total DESC, city ASC",
        )
        .unwrap();
        assert_eq!(out.headers, vec!["city", "n", "total"]);
        assert_eq!(
            out.rows,
            vec![
                vec!["London".to_string(), "2".into(), "250".into()],
                vec!["NYC".to_string(), "1".into(), "200".into()],
                // SUM over only 'x' is NULL/empty and sorts last DESC.
                vec!["Dublin".to_string(), "1".into(), String::new()],
            ]
        );

        // ORDER BY an aggregate that is not in the select list.
        let out = query(
            &t,
            "SELECT city FROM t WHERE city IS NOT NULL GROUP BY city ORDER BY COUNT(*) DESC",
        )
        .unwrap();
        assert_eq!(col(&out, 0)[0], "London");

        // GROUP BY without aggregates yields the distinct groups.
        let out = query(&t, "SELECT city FROM t GROUP BY city ORDER BY city").unwrap();
        assert_eq!(col(&out, 0), vec!["", "Dublin", "London", "NYC"]);
    }

    #[test]
    fn order_by_limit_offset_distinct() {
        let t = people();
        // ORDER BY a source column that is not selected.
        let out = query(&t, "SELECT name FROM t ORDER BY age DESC LIMIT 2").unwrap();
        assert_eq!(col(&out, 0), vec!["Grace", "Edsger"]);

        let out = query(
            &t,
            "SELECT name, age FROM t ORDER BY 2 ASC LIMIT 2 OFFSET 1",
        )
        .unwrap();
        assert_eq!(col(&out, 0), vec!["Alan", "O'Brien"]);

        // OFFSET before LIMIT is accepted too.
        let out = query(&t, "SELECT name FROM t ORDER BY age OFFSET 4 LIMIT 10").unwrap();
        assert_eq!(col(&out, 0), vec!["Grace"]);

        let out = query(&t, "SELECT DISTINCT city FROM t ORDER BY city").unwrap();
        assert_eq!(col(&out, 0), vec!["", "Dublin", "London", "NYC"]);

        let out = query(&t, "SELECT name FROM t LIMIT 0").unwrap();
        assert_eq!(out.rows.len(), 0);
    }

    #[test]
    fn query_errors_are_clear() {
        let t = people();
        let err = query(&t, "SELECT name, COUNT(*) FROM t").unwrap_err();
        assert!(err.contains("GROUP BY"), "{err}");

        let err = query(&t, "SELECT name, COUNT(*) FROM t GROUP BY city").unwrap_err();
        assert!(err.contains("GROUP BY"), "{err}");

        let err = query(&t, "SELECT nope FROM t").unwrap_err();
        assert!(err.contains("unknown column 'nope'"), "{err}");
        assert!(err.contains("available columns: name, city"), "{err}");
        assert!(err.contains("character"), "{err}");

        // Unknown WHERE column errors even though no row could match.
        let err = query(&t, "SELECT name FROM t WHERE nope = 1 AND age > 1000").unwrap_err();
        assert!(err.contains("unknown column 'nope'"), "{err}");

        assert!(query(&t, "DELETE FROM t").unwrap_err().contains("SELECT"));
        assert!(
            query(&t, "SELECT name FROM t WHERE name = 'Ada")
                .unwrap_err()
                .contains("unterminated string")
        );
        assert!(
            query(&t, "SELECT SUM(*) FROM t")
                .unwrap_err()
                .contains("COUNT(*)")
        );
        assert!(
            query(&t, "SELECT name FROM t LIMIT -1")
                .unwrap_err()
                .contains("LIMIT")
        );
        assert!(
            query(&t, "SELECT name FROM t LIMIT 1.5")
                .unwrap_err()
                .contains("whole number")
        );
        assert!(
            query(&t, "SELECT name FROM t ORDER BY 9")
                .unwrap_err()
                .contains("out of range")
        );
        assert!(
            query(&t, "SELECT name FROM t banana split")
                .unwrap_err()
                .contains("unexpected")
        );
        assert!(
            query(&t, "SELECT * FROM t GROUP BY city")
                .unwrap_err()
                .contains("SELECT *")
        );
        assert!(query(&t, "").is_err());
    }

    #[test]
    fn export_csv_rfc4180() {
        let t = make(
            &["name", "note"],
            &[&["Doe, Jane", "said \"hi\"\ntwice"], &["Ada", "plain"]],
        );
        assert_eq!(
            export_csv(&t),
            "name,note\r\n\"Doe, Jane\",\"said \"\"hi\"\"\ntwice\"\r\nAda,plain\r\n"
        );
        assert_eq!(export_csv(&Table::default()), "");
    }

    #[test]
    fn export_tsv_flattens_cells() {
        let t = make(&["a", "b"], &[&["x\ty", "line1\nline2"]]);
        assert_eq!(export_tsv(&t), "a\tb\nx y\tline1 line2\n");
        assert_eq!(export_tsv(&Table::default()), "");
    }

    #[test]
    fn export_json_infers_types() {
        let t = make(
            &["id", "score", "active", "note", "id"],
            &[
                &["007", "2.5", "true", "", "42"],
                &["8", "3", "FALSE", "hi", "-1"],
            ],
        );
        let value: serde_json::Value = serde_json::from_str(&export_json(&t)).unwrap();
        let rows = value.as_array().unwrap();
        assert_eq!(rows[0]["id"], serde_json::json!("007")); // identifier stays text
        assert_eq!(rows[0]["id (2)"], serde_json::json!(42)); // duplicate header kept
        assert_eq!(rows[0]["score"], serde_json::json!(2.5));
        assert_eq!(rows[0]["active"], serde_json::json!(true));
        assert_eq!(rows[0]["note"], serde_json::Value::Null);
        assert_eq!(rows[1]["id"], serde_json::json!(8));
        assert_eq!(rows[1]["active"], serde_json::json!(false));
        assert_eq!(export_json(&Table::default()), "[]");
    }

    #[test]
    fn export_markdown_escapes_and_aligns() {
        let t = make(
            &["name", "note"],
            &[&["Ada", "a|b"], &["Grace Hopper", "x\\y\nz"]],
        );
        let md = export_markdown(&t);
        let lines: Vec<&str> = md.lines().collect();
        assert_eq!(lines.len(), 4);
        assert!(lines[0].starts_with("| name"), "{md}");
        assert!(lines[1].contains("---"), "{md}");
        assert!(md.contains("a\\|b"), "{md}");
        assert!(md.contains("x\\\\y<br>z"), "{md}");
        // Aligned: every line has the same character width.
        let width = lines[0].chars().count();
        assert!(lines.iter().all(|l| l.chars().count() == width), "{md}");
        assert_eq!(export_markdown(&Table::default()), "");
    }

    #[test]
    fn export_html_escapes() {
        let t = make(
            &["<name>", "note"],
            &[&["Ada & Co", "<script>\"x\"</script>"]],
        );
        let html = export_html(&t);
        assert!(html.contains("<th>&lt;name&gt;</th>"), "{html}");
        assert!(html.contains("<td>Ada &amp; Co</td>"), "{html}");
        assert!(
            html.contains("<td>&lt;script&gt;&quot;x&quot;&lt;/script&gt;</td>"),
            "{html}"
        );
        assert!(html.starts_with("<table>") && html.trim_end().ends_with("</table>"));
    }

    #[test]
    fn profile_numeric_stats_and_top_values() {
        let t = make(
            &["v", "label"],
            &[
                &["1", "b"],
                &["2", "a"],
                &["3", "b"],
                &["4", "a"],
                &["", "b"],
                &["2", "c"],
            ],
        );
        let profiles = profile(&t);
        let v = &profiles[0];
        assert_eq!(v.header, "v");
        assert_eq!(v.rows, 6);
        assert_eq!(v.empty, 1);
        assert_eq!(v.distinct, 4);
        assert_eq!(v.numeric, 5);
        assert_eq!(v.min, Some(1.0));
        assert_eq!(v.max, Some(4.0));
        assert!((v.mean.unwrap() - 2.4).abs() < 1e-12);
        assert_eq!(v.median, Some(2.0));
        // Population stdev of 1,2,3,4,2: variance 1.04.
        assert!((v.stdev.unwrap() - 1.04f64.sqrt()).abs() < 1e-12);
        assert_eq!(v.top_values[0], ("2".to_string(), 2));
        assert_eq!(v.inferred_type, "integer");
        assert!(
            v.summary()
                .contains("v (integer): 6 rows, 1 empty, 4 distinct")
        );
        assert!(!v.summary().contains('\n'));

        let label = &profiles[1];
        assert_eq!(label.inferred_type, "text");
        assert_eq!(label.top_values[0], ("b".to_string(), 3));
        assert_eq!(label.min, None);
    }

    #[test]
    fn profile_type_inference() {
        let t = make(
            &["ints", "floats", "bools", "dates", "mixed", "blank"],
            &[
                &["-3", "1.5", "true", "2026-01-02", "1", ""],
                &["42", "2", "FALSE", "12/31/2026", "two", " "],
            ],
        );
        let types: Vec<String> = profile(&t).into_iter().map(|p| p.inferred_type).collect();
        assert_eq!(
            types,
            vec!["integer", "float", "boolean", "date", "text", "empty"]
        );
    }

    #[test]
    fn pivot_counts_and_sums_with_totals() {
        let t = make(
            &["region", "product", "sales"],
            &[
                &["East", "Apples", "10"],
                &["East", "Pears", "5"],
                &["West", "Apples", "7"],
                &["East", "Apples", "3"],
                &["", "Pears", "2"],
            ],
        );
        let counts = pivot(&t, "region", "product", None).unwrap();
        assert_eq!(counts.headers, vec!["region", "Apples", "Pears", "Total"]);
        assert_eq!(
            counts.rows,
            vec![
                vec!["(empty)".to_string(), "0".into(), "1".into(), "1".into()],
                vec!["East".to_string(), "2".into(), "1".into(), "3".into()],
                vec!["West".to_string(), "1".into(), "0".into(), "1".into()],
                vec!["Total".to_string(), "3".into(), "2".into(), "5".into()],
            ]
        );

        let sums = pivot(&t, "REGION", "product", Some("sales")).unwrap();
        assert_eq!(sums.rows[1], vec!["East", "13", "5", "18"]);
        assert_eq!(sums.rows[3], vec!["Total", "20", "7", "27"]);

        let err = pivot(&t, "region", "nope", None).unwrap_err();
        assert!(err.contains("unknown column 'nope'"), "{err}");
    }
}
