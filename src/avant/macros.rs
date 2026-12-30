//! AV-41 — Personal Macro Deck (recordable, parameterised sequences).
//!
//! Users should be able to teach the editor their own workflows once
//! and replay them forever: a named sequence of commands with
//! `${variable}` holes filled at replay time. This module is the
//! deck's engine — a macro definition (steps of command + arg
//! templates), variable discovery, substitution into a concrete
//! replay plan, repeat counts, and validation against the host's
//! known command registry. Macros are data the user owns: exportable,
//! editable, composable — the editor gains a programming surface in
//! the user's hands, not just the agent's.
//!
//! This is **not** generated tools or skills (agent-side prompt
//! machinery): macros are explicit user scripts over named commands.

use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub struct MacroStep {
    pub command: String,
    pub args: Vec<String>,
}

impl MacroStep {
    pub fn new(command: impl Into<String>, args: &[&str]) -> Self {
        Self {
            command: command.into(),
            args: args.iter().map(|a| a.to_string()).collect(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MacroDef {
    pub name: String,
    pub description: String,
    pub steps: Vec<MacroStep>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlannedStep {
    pub command: String,
    pub args: Vec<String>,
}

/// Substitute `${name}` holes in `template` from `vars`.
/// Unknown variables are an error naming the variable.
fn substitute(template: &str, vars: &BTreeMap<String, String>) -> Result<String, String> {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    loop {
        match rest.find("${") {
            None => {
                out.push_str(rest);
                break;
            }
            Some(start) => {
                out.push_str(&rest[..start]);
                let after = &rest[start + 2..];
                match after.find('}') {
                    None => {
                        return Err(format!(
                            "unterminated variable hole in {template:?}"
                        ))
                    }
                    Some(end) => {
                        let name = &after[..end];
                        match vars.get(name) {
                            Some(value) => out.push_str(value),
                            None => {
                                return Err(format!(
                                    "missing value for macro variable {name:?}"
                                ))
                            }
                        }
                        rest = &after[end + 1..];
                    }
                }
            }
        }
    }
    Ok(out)
}

/// Variables referenced by this macro, sorted and deduplicated.
pub fn required_variables(macro_def: &MacroDef) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for step in &macro_def.steps {
        for arg in &step.args {
            let mut rest = arg.as_str();
            while let Some(start) = rest.find("${") {
                let after = &rest[start + 2..];
                match after.find('}') {
                    Some(end) => {
                        let name = after[..end].to_string();
                        if !names.contains(&name) {
                            names.push(name);
                        }
                        rest = &after[end + 1..];
                    }
                    None => break,
                }
            }
        }
    }
    names.sort();
    names
}

/// Validate a macro against the host's known commands. Returns
/// human-readable problems (empty = valid).
pub fn validate(macro_def: &MacroDef, known_commands: &[&str]) -> Vec<String> {
    let mut problems = Vec::new();
    if macro_def.name.trim().is_empty() {
        problems.push("macro has no name".to_string());
    }
    if macro_def.steps.is_empty() {
        problems.push(format!("macro {:?} has no steps", macro_def.name));
    }
    for (index, step) in macro_def.steps.iter().enumerate() {
        if !known_commands.contains(&step.command.as_str()) {
            problems.push(format!(
                "step {}: unknown command {:?}",
                index + 1,
                step.command
            ));
        }
        for arg in &step.args {
            let mut rest = arg.as_str();
            while let Some(start) = rest.find("${") {
                let after = &rest[start + 2..];
                match after.find('}') {
                    Some(end) => rest = &after[end + 1..],
                    None => {
                        problems.push(format!(
                            "step {}: unterminated variable hole in {arg:?}",
                            index + 1
                        ));
                        break;
                    }
                }
            }
        }
    }
    problems
}

/// Expand a macro into a concrete replay plan.
pub fn expand(
    macro_def: &MacroDef,
    vars: &BTreeMap<String, String>,
) -> Result<Vec<PlannedStep>, String> {
    plan_with_repeats(macro_def, vars, 1)
}

/// Expand and repeat the sequence `repeat` times (0 = empty plan).
pub fn plan_with_repeats(
    macro_def: &MacroDef,
    vars: &BTreeMap<String, String>,
    repeat: usize,
) -> Result<Vec<PlannedStep>, String> {
    let mut plan = Vec::new();
    for _ in 0..repeat {
        for step in &macro_def.steps {
            let mut args = Vec::with_capacity(step.args.len());
            for arg in &step.args {
                args.push(substitute(arg, vars)?);
            }
            plan.push(PlannedStep {
                command: step.command.clone(),
                args,
            });
        }
    }
    Ok(plan)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rename_everywhere() -> MacroDef {
        MacroDef {
            name: "rename-everywhere".into(),
            description: "Rename a symbol across the workspace".into(),
            steps: vec![
                MacroStep::new("find-references", &["${symbol}"]),
                MacroStep::new("replace-in-files", &["${symbol}", "${replacement}"]),
                MacroStep::new("find-references", &["${replacement}"]),
            ],
        }
    }

    fn vars(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn variables_are_discovered_sorted() {
        assert_eq!(
            required_variables(&rename_everywhere()),
            vec!["replacement".to_string(), "symbol".to_string()]
        );
    }

    #[test]
    fn expansion_substitutes_every_hole() {
        let plan = expand(
            &rename_everywhere(),
            &vars(&[("symbol", "old_name"), ("replacement", "new_name")]),
        )
        .unwrap();
        assert_eq!(plan.len(), 3);
        assert_eq!(plan[1].args, vec!["old_name".to_string(), "new_name".to_string()]);
    }

    #[test]
    fn missing_variables_are_reported_by_name() {
        let err = expand(&rename_everywhere(), &vars(&[("symbol", "x")])).unwrap_err();
        assert!(err.contains("replacement"), "err: {err}");
    }

    #[test]
    fn validation_flags_unknown_commands() {
        let problems = validate(
            &rename_everywhere(),
            &["find-references", "replace-in-files"],
        );
        assert!(problems.is_empty());
        let problems = validate(&rename_everywhere(), &["find-references"]);
        assert_eq!(problems.len(), 2);
        assert!(problems[0].contains("replace-in-files"));
    }

    #[test]
    fn repeats_tile_the_plan() {
        let plan = plan_with_repeats(
            &rename_everywhere(),
            &vars(&[("symbol", "a"), ("replacement", "b")]),
            2,
        )
        .unwrap();
        assert_eq!(plan.len(), 6);
        assert!(plan_with_repeats(&rename_everywhere(), &vars(&[]), 0).is_ok());
    }
}
