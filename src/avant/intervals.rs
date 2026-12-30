//! AV-27 — Interval Abstract Interpreter (provable-range warnings).
//!
//! A small abstract interpreter over a straight-line IR: every
//! variable carries an interval `[lo, hi]` instead of a value, inputs
//! are seeded with ranges, and arithmetic propagates ranges soundly.
//! Where a range proves trouble — a divisor interval containing
//! zero, a product escaping 32-bit range, a read of a never-defined
//! variable — the interpreter emits a warning with the statement
//! index. This gives the editor (and the agent) *provable-range*
//! diagnostics that survive where concrete tests never reach, in
//! the Cousot & Cousot abstract-interpretation tradition, at
//! phone-friendly cost.
//!
//! This is **not** a verification gate (in flight): warnings are
//! editor diagnostics, not run permits.

use std::collections::BTreeMap;

/// 32-bit signed bound: results escaping it are flagged.
pub const I32_BOUND: i64 = 2_147_483_647;
/// "Top": the unknown range after an error.
pub const TOP: Interval = Interval {
    lo: -2_147_483_647,
    hi: 2_147_483_647,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Interval {
    pub lo: i64,
    pub hi: i64,
}

impl Interval {
    pub fn new(lo: i64, hi: i64) -> Self {
        if lo <= hi {
            Self { lo, hi }
        } else {
            Self { lo: hi, hi: lo }
        }
    }

    pub fn point(value: i64) -> Self {
        Self {
            lo: value,
            hi: value,
        }
    }

    pub fn contains(&self, value: i64) -> bool {
        self.lo <= value && value <= self.hi
    }

    fn clamp_i32(self) -> (Self, bool) {
        let escaped = self.lo < -I32_BOUND || self.hi > I32_BOUND;
        (
            Interval {
                lo: self.lo.clamp(-I32_BOUND, I32_BOUND),
                hi: self.hi.clamp(-I32_BOUND, I32_BOUND),
            },
            escaped,
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Operand {
    Const(i64),
    Var(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Copy,
    Add,
    Sub,
    Mul,
    Div,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stmt {
    pub target: String,
    pub op: Op,
    pub left: Operand,
    pub right: Option<Operand>,
}

impl Stmt {
    pub fn copy(target: &str, from: Operand) -> Self {
        Self {
            target: target.into(),
            op: Op::Copy,
            left: from,
            right: None,
        }
    }

    pub fn binop(target: &str, op: Op, left: Operand, right: Operand) -> Self {
        Self {
            target: target.into(),
            op,
            left,
            right: Some(right),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum WarnKind {
    DivByZeroPossible,
    OverflowPossible,
    UnknownVariable(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Warning {
    pub stmt: usize,
    pub kind: WarnKind,
}

fn mul(a: Interval, b: Interval) -> Interval {
    let products = [
        a.lo as i128 * b.lo as i128,
        a.lo as i128 * b.hi as i128,
        a.hi as i128 * b.lo as i128,
        a.hi as i128 * b.hi as i128,
    ];
    let lo = *products.iter().min().unwrap();
    let hi = *products.iter().max().unwrap();
    Interval::new(
        lo.clamp(i64::MIN as i128, i64::MAX as i128) as i64,
        hi.clamp(i64::MIN as i128, i64::MAX as i128) as i64,
    )
}

fn div(a: Interval, b: Interval) -> (Interval, bool) {
    if b.contains(0) {
        return (TOP, true);
    }
    let quotients = [
        a.lo as i128 / b.lo as i128,
        a.lo as i128 / b.hi as i128,
        a.hi as i128 / b.lo as i128,
        a.hi as i128 / b.hi as i128,
    ];
    let lo = *quotients.iter().min().unwrap() as i64;
    let hi = *quotients.iter().max().unwrap() as i64;
    (Interval::new(lo, hi), false)
}

/// Run straight-line `stmts` over `inputs` (seed ranges). Returns the
/// final environment and all warnings in statement order.
pub fn run(
    stmts: &[Stmt],
    inputs: &BTreeMap<String, Interval>,
) -> (BTreeMap<String, Interval>, Vec<Warning>) {
    let mut env: BTreeMap<String, Interval> = inputs.clone();
    let mut warnings: Vec<Warning> = Vec::new();

    fn operand_interval(
        operand: &Operand,
        env: &BTreeMap<String, Interval>,
        stmt: usize,
        warnings: &mut Vec<Warning>,
    ) -> Interval {
        match operand {
            Operand::Const(v) => Interval::point(*v),
            Operand::Var(name) => match env.get(name) {
                Some(interval) => *interval,
                None => {
                    warnings.push(Warning {
                        stmt,
                        kind: WarnKind::UnknownVariable(name.clone()),
                    });
                    TOP
                }
            },
        }
    }

    for (index, stmt) in stmts.iter().enumerate() {
        let left = operand_interval(&stmt.left, &env, index, &mut warnings);
        let result = match stmt.op {
            Op::Copy => left,
            Op::Add | Op::Sub | Op::Mul | Op::Div => {
                let right = match &stmt.right {
                    Some(operand) => operand_interval(operand, &env, index, &mut warnings),
                    None => {
                        warnings.push(Warning {
                            stmt: index,
                            kind: WarnKind::UnknownVariable("<missing operand>".into()),
                        });
                        TOP
                    }
                };
                match stmt.op {
                    Op::Add => Interval::new(
                        left.lo.saturating_add(right.lo),
                        left.hi.saturating_add(right.hi),
                    ),
                    Op::Sub => Interval::new(
                        left.lo.saturating_sub(right.hi),
                        left.hi.saturating_sub(right.lo),
                    ),
                    Op::Mul => mul(left, right),
                    Op::Div => {
                        let (value, danger) = div(left, right);
                        if danger {
                            warnings.push(Warning {
                                stmt: index,
                                kind: WarnKind::DivByZeroPossible,
                            });
                        }
                        value
                    }
                    Op::Copy => unreachable!(),
                }
            }
        };
        let (clamped, escaped) = result.clamp_i32();
        if escaped {
            warnings.push(Warning {
                stmt: index,
                kind: WarnKind::OverflowPossible,
            });
        }
        env.insert(stmt.target.clone(), clamped);
    }
    (env, warnings)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inputs(pairs: &[(&str, Interval)]) -> BTreeMap<String, Interval> {
        pairs
            .iter()
            .map(|(name, interval)| (name.to_string(), *interval))
            .collect()
    }

    #[test]
    fn ranges_propagate_through_arithmetic() {
        let stmts = vec![
            Stmt::binop("y", Op::Mul, Operand::Var("x".into()), Operand::Const(3)),
            Stmt::binop("z", Op::Add, Operand::Var("y".into()), Operand::Const(2)),
        ];
        let (env, warnings) = run(&stmts, &inputs(&[("x", Interval::new(1, 10))]));
        assert!(warnings.is_empty());
        assert_eq!(env["y"], Interval::new(3, 30));
        assert_eq!(env["z"], Interval::new(5, 32));
    }

    #[test]
    fn division_by_zero_risk_is_flagged() {
        let stmts = vec![Stmt::binop(
            "q",
            Op::Div,
            Operand::Const(100),
            Operand::Var("d".into()),
        )];
        let (_, warnings) = run(&stmts, &inputs(&[("d", Interval::new(-1, 2))]));
        assert!(
            warnings
                .iter()
                .any(|w| w.kind == WarnKind::DivByZeroPossible)
        );
    }

    #[test]
    fn overflow_beyond_i32_is_flagged_and_clamped() {
        let stmts = vec![Stmt::binop(
            "big",
            Op::Mul,
            Operand::Var("x".into()),
            Operand::Var("y".into()),
        )];
        let (env, warnings) = run(
            &stmts,
            &inputs(&[
                ("x", Interval::new(100_000, 100_000)),
                ("y", Interval::new(100_000, 100_000)),
            ]),
        );
        assert!(
            warnings
                .iter()
                .any(|w| w.kind == WarnKind::OverflowPossible)
        );
        assert_eq!(env["big"].hi, I32_BOUND);
    }

    #[test]
    fn unknown_variables_warn_and_yield_top() {
        let stmts = vec![Stmt::copy("a", Operand::Var("ghost".into()))];
        let (env, warnings) = run(&stmts, &BTreeMap::new());
        assert_eq!(env["a"], TOP);
        assert!(
            warnings
                .iter()
                .any(|w| w.kind == WarnKind::UnknownVariable("ghost".into()))
        );
    }

    #[test]
    fn safe_division_computes_endpoint_quotients() {
        let stmts = vec![Stmt::binop(
            "q",
            Op::Div,
            Operand::Var("n".into()),
            Operand::Var("d".into()),
        )];
        let (env, warnings) = run(
            &stmts,
            &inputs(&[("n", Interval::new(10, 20)), ("d", Interval::new(2, 5))]),
        );
        assert!(warnings.is_empty());
        assert_eq!(env["q"], Interval::new(2, 10));
    }
}
