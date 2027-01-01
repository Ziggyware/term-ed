//! App integration: preferences load/save/apply and skill reload.

use super::*;

impl App {
    pub fn reload_skills(&mut self) {
        self.skills =
            crate::skills::discover(&self.explorer.root, &self.preferences.disabled_skills);
    }

    pub(crate) fn apply_preferences(&mut self, prefs: Preferences) -> Result<()> {
        prefs.validate()?;
        let mut check = crate::agent::Agent::new(self.explorer.root.clone());
        check
            .configure(prefs.agent.clone(), String::new())
            .map_err(anyhow::Error::msg)?;
        let restart = self.agent.options != prefs.agent;
        if (restart || self.preferences.sub_agents != prefs.sub_agents)
            && (self.agent.is_working() || self.automation.busy())
        {
            bail!("Stop the AI turn before changing agent or sub-agent settings");
        }
        if restart {
            self.agent.stop();
            self.automation.bridge = None;
        }
        self.settings.minimap = prefs.editor.minimap;
        self.settings.whitespace = prefs.editor.whitespace;
        self.settings.indent_guides = prefs.editor.indent_guides;
        self.settings.line_numbers = prefs.editor.line_numbers;
        self.settings.word_wrap = prefs.editor.word_wrap;
        self.settings.toolbar = prefs.editor.toolbar;
        self.settings.nerd_font = prefs.editor.nerd_font;
        self.settings.force_compact = prefs.editor.mobile;
        // Environment overrides keep winning over the persisted graphics
        // values, matching startup; the persisted value applies otherwise.
        self.graphics.dpi_scale = std::env::var("TERMED_DPI")
            .ok()
            .and_then(|v| crate::graphics::parse_dpi_scale(&v))
            .unwrap_or(prefs.editor.dpi_scale);
        self.graphics.protocol = if std::env::var_os("TERMED_IMAGE_PROTOCOL").is_some() {
            crate::graphics::Protocol::detect()
        } else {
            crate::graphics::Protocol::from_config(&prefs.editor.image_protocol)
                .unwrap_or_else(crate::graphics::Protocol::detect)
        };
        if let Some(cell) = std::env::var("TERMED_CELL_PIXELS")
            .ok()
            .and_then(|v| crate::graphics::parse_cell_pixels(&v))
            .or_else(|| crate::graphics::parse_cell_pixels(&prefs.editor.cell_pixels))
        {
            self.image_cell_pixels = cell;
        }
        self.autofix = crate::autofix::Policy {
            enabled: prefs.autofix.enabled,
            apply_high_confidence: prefs.autofix.apply_high_confidence,
            max_file_bytes: prefs.autofix.max_file_bytes,
            max_proposals: prefs.autofix.max_proposals,
        };
        self.search.options.max_results = prefs.search.max_results;
        self.search.options.ignore_binary = prefs.search.ignore_binary;
        self.search.limit_input = prefs.search.max_results.to_string();
        self.search.limit_error = false;
        self.update_search();
        if !prefs.editor.theme.is_empty() {
            self.set_theme(&prefs.editor.theme);
        }
        self.preferences = prefs;
        self.reload_skills();
        if restart || !self.agent.running() {
            self.agent
                .configure(
                    self.preferences.agent.clone(),
                    crate::skills::context(&self.skills, &self.preferences.agent.skills),
                )
                .map_err(anyhow::Error::msg)?;
        }
        self.management.load_error = None;
        Ok(())
    }

    pub(crate) fn ensure_preferences_writable(&self) -> Result<()> {
        let user = config::user_settings_path();
        let mut paths = vec![crate::search::absolute_path(&user)];
        // Until a user file exists, the legacy workspace file is the active
        // migration source and its unsaved edits must also be protected.
        if !user.exists() {
            paths.push(crate::search::absolute_path(&config::settings_path(
                &self.explorer.root,
            )));
        }
        if self.editors.iter().any(|e| {
            e.doc.is_dirty() && e.doc.path.as_ref().is_some_and(|path| paths.contains(path))
        }) {
            bail!("Settings JSON has unsaved edits; save it and reload settings first");
        }
        if self.management.load_error.is_some() {
            bail!("Fix the invalid settings JSON and reload it before saving menu changes");
        }
        Ok(())
    }

    /// Validate and write before mutating live preferences. No apparent
    /// success when the configuration directory is read-only.
    pub fn save_preferences(&mut self, prefs: Preferences) -> Result<()> {
        self.ensure_preferences_writable()?;
        prefs.validate()?;
        let mut check = crate::agent::Agent::new(self.explorer.root.clone());
        check
            .configure(prefs.agent.clone(), String::new())
            .map_err(anyhow::Error::msg)?;
        if (self.agent.options != prefs.agent || self.preferences.sub_agents != prefs.sub_agents)
            && (self.agent.is_working() || self.automation.busy())
        {
            bail!("Stop the AI turn before changing agent or sub-agent settings");
        }
        prefs.save(&self.explorer.root)?;
        self.apply_preferences(prefs)?;
        Ok(())
    }

    pub fn reload_preferences(&mut self) {
        match Preferences::load(&self.explorer.root).and_then(|p| self.apply_preferences(p)) {
            Ok(()) => self.toast("Settings reloaded", ToastKind::Success),
            Err(e) => {
                self.management.load_error = Some(e.to_string());
                self.toast(format!("Settings: {e:#}"), ToastKind::Error);
            }
        }
    }

    pub(crate) fn persist_editor_preferences(&mut self) {
        let mut prefs = self.preferences.clone();
        prefs.editor.theme = self.theme.name.clone();
        prefs.editor.minimap = self.settings.minimap;
        prefs.editor.whitespace = self.settings.whitespace;
        prefs.editor.indent_guides = self.settings.indent_guides;
        prefs.editor.line_numbers = self.settings.line_numbers;
        prefs.editor.word_wrap = self.settings.word_wrap;
        prefs.editor.toolbar = self.settings.toolbar;
        if let Err(e) = self.save_preferences(prefs) {
            self.toast(format!("Settings not saved: {e:#}"), ToastKind::Error);
        }
    }

    /// Re-derive the image cell size after startup/resize. A configured or
    /// environment override wins over terminal detection.
    pub fn refresh_cell_pixels(
        &mut self,
        window_width: u16,
        window_height: u16,
        columns: u16,
        rows: u16,
    ) {
        if let Some(cell) = std::env::var("TERMED_CELL_PIXELS")
            .ok()
            .and_then(|v| crate::graphics::parse_cell_pixels(&v))
            .or_else(|| crate::graphics::parse_cell_pixels(&self.preferences.editor.cell_pixels))
        {
            self.image_cell_pixels = cell;
        } else {
            self.image_cell_pixels = crate::graphics::cell_pixels(
                window_width,
                window_height,
                columns,
                rows,
                self.image_cell_pixels,
            );
        }
    }
}
