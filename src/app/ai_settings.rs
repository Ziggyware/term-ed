//! App methods: ai settings (split from app.rs by cohesion).

use super::*;

impl App {
    pub(in crate::app) fn ai_settings_audit_list(&mut self) {
        // UE-420: live settings rows audited against real consumers.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🎛 AI settings preset compiler",
            "presets over knobs; no-op settings get deleted",
            crate::core::ai_live_orchestration::settings_audit_lines(&inputs),
        );
    }

    pub(in crate::app) fn ai_settings_migration_list(&mut self) {
        // UE-440: legacy/unknown keys from the real settings files.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🎛 Settings migration compiler",
            "legacy knobs to presets, lossless, unmapped named",
            crate::core::ai_live_orchestration::settings_migration_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_settings_conflicts_list(&mut self) {
        // UE-460: live inputs, no zero-state panel.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🎛 Settings conflict resolver",
            "knob beats preset, legacy mapped losslessly, unmapped named",
            crate::core::ai_live_assurance::settings_conflicts_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_dependency_migration_plan_list(&mut self) {
        // UE-477: live inputs, no zero-state panel.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "📦 Dependency migration planner",
            "breaking usages become per-file verified steps",
            crate::core::ai_live_assurance::dependency_migration_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_settings_preset_diff_list(&mut self) {
        // UE-480: live inputs, no zero-state panel.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🪞 Settings preset diff",
            "every deviation named with its effect; no-op knobs flagged",
            crate::core::ai_live_assurance::settings_preset_diff_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_settings_effective_list(&mut self) {
        // UE-500: live inputs, no zero-state panel.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🎛 Settings effective-value explainer",
            "preset vs effective, source named, no-op knobs flagged",
            crate::core::ai_live_assurance::settings_effective_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_settings_migration_validator_list(&mut self) {
        let inputs = self.live_orchestration_inputs();

        self.open_ai_lines(
            "🧳 Settings migration validator",
            "lossless or flagged; unknown keys preserved",
            crate::core::ai_live_r39_assurance::settings_migration_validator_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_legacy_settings_list(&mut self) {
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🧳 Settings legacy-key feed",
            "unknown, renamed and no-op keys classified",
            crate::core::ai_live_r39_custody::legacy_key_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_preset_compiler_list(&mut self) {
        // UE-560: selected presets expanded from real config definitions.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🎛 Settings preset compiler",
            "presets compile or conflicts are named",
            crate::core::ai_live_r38_governance::preset_compiler_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_preset_registry_list(&mut self) {
        // UE-580: built-in + user preset definitions, duplicates refused.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🎛 Settings preset definition registry",
            "described, audience named, built-ins unshadowed",
            crate::core::ai_live_r38_governance::preset_registry_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_preset_exposure_list(&mut self) {
        // UE-600: built-in + user presets previewed against live rows.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🎛 Preset UI Exposure and Apply Preview",
            "findable in the UI, previewed before apply, revertible",
            crate::core::ai_live_r39_continuity::preset_exposure_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_preset_conflicts_list(&mut self) {
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🎛 Settings Preset Conflict Resolution",
            "presets over knobs; conflicts named, old configs still parse",
            crate::core::ai_live_r39_sentinel::preset_conflict_lines_live(&inputs),
        );
    }
}
