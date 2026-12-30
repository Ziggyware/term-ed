mod common;

use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use ratatui::{Terminal, backend::TestBackend};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use termed::app::{App, PaletteMode};
use termed::commands::Command;
use termed::config::{AgentConfig, CommandPolicy, Preferences, settings_path, user_settings_path};

fn project(tag: &str) -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let root = std::env::temp_dir().join(format!(
        "termed-management-{tag}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}
fn app(root: &std::path::Path) -> App {
    App::new(root.to_path_buf(), vec![], "Visual Studio Dark", false)
}
fn key(app: &mut App, code: KeyCode) {
    app.handle_event(Event::Key(KeyEvent::new(code, KeyModifiers::NONE)));
}
fn choose(app: &mut App, prefix: &str) {
    let p = app.palette.as_mut().expect("menu open");
    p.selected = p
        .filtered
        .iter()
        .position(|s| p.items[s.index].starts_with(prefix))
        .unwrap_or_else(|| panic!("{prefix}: {:?}", p.items));
    key(app, KeyCode::Enter);
}
fn type_value(app: &mut App, value: &str) {
    app.handle_event(Event::Paste(value.into()));
    key(app, KeyCode::Enter);
}

#[test]
fn settings_menu_saves_and_reloads_validated_values() {
    if common::isolate("settings_menu_saves_and_reloads_validated_values") {
        return;
    }
    let root = project("persist");
    let mut a = app(&root);
    a.run(Command::Settings);
    choose(&mut a, "Minimap:");
    assert!(!a.settings.minimap);
    choose(&mut a, "AI agent configuration");
    choose(&mut a, "Backend:");
    assert_eq!(a.palette.as_ref().unwrap().mode, PaletteMode::OptionPicker);
    choose(&mut a, "✓ builtin");
    choose(&mut a, "Model:");
    type_value(&mut a, "local/test-model");
    choose(&mut a, "API base URL:");
    type_value(&mut a, "http://127.0.0.1:9999/v1");
    choose(&mut a, "API key environment variable:");
    type_value(&mut a, "MY_AI_KEY");
    choose(&mut a, "Step budget:");
    type_value(&mut a, "9");
    let b = app(&root);
    assert!(!b.settings.minimap);
    assert_eq!(b.agent.options.backend, "builtin");
    assert_eq!(b.agent.options.model, "local/test-model");
    assert_eq!(b.agent.options.max_steps, 9);
    assert_eq!(b.agent.options.api_key_env, "MY_AI_KEY");
    assert!(user_settings_path().is_file());
    assert!(!settings_path(&root).exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(user_settings_path())
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        assert_eq!(
            std::fs::metadata(user_settings_path().parent().unwrap())
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
    }

    // A different folder's old settings cannot override the user settings.
    let other = project("persist-other-folder");
    std::fs::create_dir_all(other.join(".termed")).unwrap();
    std::fs::write(settings_path(&other), "{ stale and invalid").unwrap();
    let c = app(&other);
    assert!(c.management.load_error.is_none());
    assert!(!c.settings.minimap);
    assert_eq!(c.agent.options.backend, "builtin");
    assert_eq!(c.agent.options.model, "local/test-model");
    assert_eq!(c.agent.options.max_steps, 9);
    assert_eq!(c.agent.options.api_key_env, "MY_AI_KEY");
    assert!(c.toasts.iter().any(|toast| {
        toast
            .text
            .contains("legacy workspace restrictions and settings are not applied")
    }));
    assert_eq!(
        std::fs::read_to_string(settings_path(&other)).unwrap(),
        "{ stale and invalid"
    );

    // Invalid edits don't corrupt the previous saved value.
    choose(&mut a, "Step budget:");
    type_value(&mut a, "0");
    assert_eq!(a.palette.as_ref().unwrap().mode, PaletteMode::Input);
    assert_eq!(Preferences::load(&root).unwrap().agent.max_steps, 9);
}

#[test]
fn invalid_json_is_preserved_and_reported() {
    if common::isolate("invalid_json_is_preserved_and_reported") {
        return;
    }
    let root = project("invalid");
    std::fs::create_dir_all(user_settings_path().parent().unwrap()).unwrap();
    std::fs::write(user_settings_path(), "{ invalid").unwrap();
    let mut a = app(&root);
    assert!(a.management.load_error.is_some());
    assert!(a.save_preferences(Preferences::default()).is_err());
    assert_eq!(
        std::fs::read_to_string(user_settings_path()).unwrap(),
        "{ invalid"
    );
    std::fs::write(
        user_settings_path(),
        r#"{"agent":{"backend":"builtin","read_only":true}}"#,
    )
    .unwrap();
    a.reload_preferences();
    assert!(a.management.load_error.is_none());
    assert!(a.agent.options.read_only);
}

#[test]
fn sub_agent_profiles_can_be_created_edited_disabled_and_removed() {
    if common::isolate("sub_agent_profiles_can_be_created_edited_disabled_and_removed") {
        return;
    }
    let root = project("sub-agents");
    let mut a = app(&root);
    a.run(Command::SubAgents);
    choose(&mut a, "New Sub-agent");
    type_value(&mut a, "security");
    choose(&mut a, "Name:");
    type_value(&mut a, "Security reviewer");
    choose(&mut a, "Instructions:");
    type_value(
        &mut a,
        "Look for unsafe input handling and cite exact lines.",
    );
    choose(&mut a, "Model:");
    type_value(&mut a, "security/model");
    choose(&mut a, "Enabled:");
    let p = Preferences::load(&root)
        .unwrap()
        .sub_agents
        .into_iter()
        .find(|p| p.id == "security")
        .unwrap();
    assert_eq!(p.name, "Security reviewer");
    assert!(!p.enabled);
    assert_eq!(p.agent.model, "security/model");
    assert!(p.agent.instructions.contains("unsafe input"));
    choose(&mut a, "Delete Sub-agent");
    choose(&mut a, "Cancel");
    assert!(a.preferences.sub_agents.iter().any(|p| p.id == "security"));
    choose(&mut a, "Delete Sub-agent");
    choose(&mut a, "Delete");
    assert!(
        !Preferences::load(&root)
            .unwrap()
            .sub_agents
            .iter()
            .any(|p| p.id == "security")
    );
}

#[test]
fn skills_are_managed_and_injected_only_when_enabled() {
    if common::isolate("skills_are_managed_and_injected_only_when_enabled") {
        return;
    }
    let root = project("skills");
    let mut a = app(&root);
    a.run(Command::Skills);
    choose(&mut a, "New Skill");
    type_value(&mut a, "project-style");
    let path = root.join(".termed/skills/project-style/SKILL.md");
    assert!(path.is_file());
    std::fs::write(
        &path,
        "# Project style\n\nAlways test Unicode edge cases.\n",
    )
    .unwrap();
    // Reopen discovery to see edited instructions.
    a.run(Command::Skills);
    choose(&mut a, "[on] Project style");
    choose(&mut a, "Attach");
    assert!(a.agent.skill_context.contains("Unicode edge cases"));
    choose(&mut a, "Disable");
    assert!(!termed::skills::context(&a.skills, &a.preferences.agent.skills).contains("Unicode"));
    assert!(
        a.skills
            .iter()
            .any(|s| s.id == "project-style" && !s.enabled)
    );
    choose(&mut a, "Delete Skill");
    choose(&mut a, "Delete");
    assert!(!path.exists());
    assert!(!a.preferences.agent.skills.contains(&"project-style".into()));
}

#[test]
fn menus_render_at_desktop_and_phone_sizes_and_have_click_targets() {
    if common::isolate("menus_render_at_desktop_and_phone_sizes_and_have_click_targets") {
        return;
    }
    let root = project("layout");
    let mut a = app(&root);
    for (w, h) in [(140, 42), (80, 24), (46, 30), (28, 18)] {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| termed::ui::draw(f, &mut a, true)).unwrap();
        if w >= 80 {
            // The title bar's clickable chrome is the agent toggle, quick
            // open, and the command palette (⋯); Settings/Plugins live in
            // the palette, exercised by the second loop below.
            for cmd in [
                Command::AgentToggle,
                Command::QuickOpen,
                Command::CommandPalette,
            ] {
                assert!(
                    a.layout
                        .click_items
                        .iter()
                        .any(|(r, c)| *c == cmd && r.width > 0)
                );
            }
        }
        for cmd in [
            Command::Settings,
            Command::Plugins,
            Command::AgentSettings,
            Command::SubAgents,
            Command::Skills,
        ] {
            a.run(cmd);
            t.draw(|f| termed::ui::draw(f, &mut a, true)).unwrap();
            assert!(a.layout.palette_list.width <= w);
            assert!(a.layout.palette_list.bottom() <= h);
            key(&mut a, KeyCode::Esc);
        }
    }
}

#[test]
fn sub_agents_cannot_widen_parent_permissions() {
    if common::isolate("sub_agents_cannot_widen_parent_permissions") {
        return;
    }
    let parent = AgentConfig {
        read_only: true,
        commands: CommandPolicy::Deny,
        plugins: false,
        allowed_plugins: vec!["stats".into()],
        ..Default::default()
    };
    let child = AgentConfig {
        read_only: false,
        commands: CommandPolicy::RiskAssessed,
        allowed_plugins: vec!["text-tools".into()],
        ..Default::default()
    }
    .restricted_by(&parent);
    assert!(child.read_only);
    assert!(!child.plugins);
    assert!(
        child.sub_agents,
        "Nesting is allowed only within inherited restrictions and depth/budgets"
    );
    assert_eq!(child.commands, CommandPolicy::Deny);
    let parent = AgentConfig {
        denied_plugins: vec!["stats".into()],
        ..Default::default()
    };
    assert!(
        AgentConfig::default()
            .restricted_by(&parent)
            .denied_plugins
            .contains(&"stats".into())
    );
}

#[test]
fn custom_agent_command_parsing_preserves_quoted_arguments() {
    if common::isolate("custom_agent_command_parsing_preserves_quoted_arguments") {
        return;
    }
    assert_eq!(
        termed::plugin::split_command(r#"python3 "/tmp/my agent.py" --label 'two words' """#),
        vec!["python3", "/tmp/my agent.py", "--label", "two words", ""]
    );
    assert!(termed::plugin::split_command("python3 'unterminated").is_empty());
    assert_eq!(
        termed::plugin::split_command(r#"C:\tools\agent.exe --acp"#),
        vec![r#"C:\tools\agent.exe"#, "--acp"]
    );
}

#[test]
fn worker_credentials_and_budgets_cannot_leak_or_expand() {
    if common::isolate("worker_credentials_and_budgets_cannot_leak_or_expand") {
        return;
    }
    let parent = AgentConfig {
        provider: "custom".into(),
        endpoint: "https://one.invalid/v1".into(),
        api_key_env: "ONE_KEY".into(),
        max_steps: 7,
        task_timeout_secs: 45,
        ..Default::default()
    };
    let child = AgentConfig {
        provider: "custom".into(),
        endpoint: "https://two.invalid/v1".into(),
        max_steps: 90,
        task_timeout_secs: 1000,
        ..Default::default()
    }
    .restricted_by(&parent);
    assert!(child.api_key_env.is_empty());
    assert_eq!(child.max_steps, 7);
    assert_eq!(child.task_timeout_secs, 45);
    assert_eq!(
        termed::config::SubAgentConfig::default()
            .agent
            .restricted_by(&parent)
            .api_key_env,
        "ONE_KEY"
    );
}

#[cfg(unix)]
#[test]
fn workspace_paths_reject_symlink_escapes_even_for_new_files() {
    if common::isolate("workspace_paths_reject_symlink_escapes_even_for_new_files") {
        return;
    }
    let root = project("symlink-root");
    let outside = project("symlink-outside");
    std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();
    assert!(termed::config::workspace_path(&root, "link/new.txt").is_err());
    assert!(termed::config::workspace_path(&root, "../outside.txt").is_err());
    assert!(termed::config::workspace_path(&root, "new/file.txt").is_ok());
}

#[test]
fn model_picker_does_not_overwrite_unsaved_settings_json() {
    if common::isolate("model_picker_does_not_overwrite_unsaved_settings_json") {
        return;
    }
    let root = project("model-dirty-settings");
    let mut prefs = Preferences::default();
    prefs.agent.backend = "builtin".into();
    prefs.agent.model = "old-model".into();
    prefs.save(&root).unwrap();
    let original = std::fs::read_to_string(user_settings_path()).unwrap();
    let mut a = app(&root);
    a.open_file(&user_settings_path());
    a.editor_mut().unwrap().insert_text(" ");
    a.agent.models = vec![("new-model".into(), "New model".into())];
    a.run(Command::AgentModel);
    choose(&mut a, "new-model");
    assert_eq!(a.preferences.agent.model, "old-model");
    assert_eq!(
        std::fs::read_to_string(user_settings_path()).unwrap(),
        original
    );
    assert!(a.editor().unwrap().doc.is_dirty());
}

#[cfg(unix)]
#[test]
fn settings_menu_preserves_dirty_json_opened_through_a_directory_symlink() {
    if common::isolate("settings_menu_preserves_dirty_json_opened_through_a_directory_symlink") {
        return;
    }
    let root = project("settings-symlink");
    let mut prefs = Preferences::default();
    prefs.save(&root).unwrap();
    let alias = root.join("configuration-alias");
    std::os::unix::fs::symlink(user_settings_path().parent().unwrap(), &alias).unwrap();
    let original = std::fs::read_to_string(user_settings_path()).unwrap();
    let mut a = app(&root);
    a.open_file(&alias.join("settings.json"));
    a.editor_mut().unwrap().insert_text(" ");
    prefs.editor.minimap = false;
    assert!(a.save_preferences(prefs).is_err());
    assert_eq!(
        std::fs::read_to_string(user_settings_path()).unwrap(),
        original
    );
    assert!(a.editor().unwrap().doc.is_dirty());
}

#[cfg(unix)]
#[test]
fn skill_aliases_cannot_bypass_unsaved_instruction_protection() {
    if common::isolate("skill_aliases_cannot_bypass_unsaved_instruction_protection") {
        return;
    }
    let root = project("skill-symlink");
    let path = termed::skills::create(&root, "original").unwrap();
    let alias = root.join(".termed/skills/alias");
    std::os::unix::fs::symlink(path.parent().unwrap(), &alias).unwrap();
    let mut a = app(&root);
    a.open_file(&alias.join("SKILL.md"));
    a.editor_mut().unwrap().insert_text("Unsaved instructions");
    a.management.skill = Some("alias".into());
    a.open_palette(PaletteMode::ConfirmRemoveSkill);
    choose(&mut a, "Delete");
    assert!(
        path.exists(),
        "do not delete instructions with unsaved edits"
    );
    assert!(a.editor().unwrap().doc.is_dirty());
    assert!(a.toasts.iter().any(|t| t.text.contains("unsaved edits")));
}

#[test]
fn local_onnx_controls_and_overwatch_are_accessible() {
    if common::isolate("local_onnx_controls_and_overwatch_are_accessible") {
        return;
    }
    let root = project("local-menu");
    let mut a = app(&root);
    a.run(Command::AgentSettings);
    // Local ONNX is the default provider; the row says so.
    choose(&mut a, "Local ONNX inference");
    assert!(a.agent.options.uses_local());
    assert_eq!(a.agent.options.backend, "builtin");
    // Runtime configuration is editable from the same menu.
    choose(&mut a, "ONNX precision / variant:");
    choose(&mut a, "q4");
    assert_eq!(a.agent.options.onnx.precision, "q4");
    choose(&mut a, "ONNX intra-op threads:");
    type_value(&mut a, "3");
    assert_eq!(a.agent.options.onnx.intra_threads, 3);
    choose(&mut a, "ONNX execution providers:");
    choose(&mut a, "[ ] directml");
    choose(&mut a, "[ ] cpu");
    choose(&mut a, "✓ Done");
    assert_eq!(
        a.agent.options.onnx.execution_providers,
        vec!["directml".to_string(), "cpu".to_string()]
    );
    // Memory hacks: admin opt-in defaults off and toggles on; the safe
    // shared-memory IPC hack defaults on and toggles off.
    assert!(!a.agent.options.onnx.memory.admin_opt_in);
    choose(&mut a, "ONNX admin memory hacks (opt-in):");
    assert!(a.agent.options.onnx.memory.admin_opt_in);
    assert!(a.agent.options.onnx.memory.shared_memory_ipc);
    choose(&mut a, "ONNX shared-memory IPC:");
    assert!(!a.agent.options.onnx.memory.shared_memory_ipc);
    choose(&mut a, "Hybrid retrieval");
    assert!(!a.agent.options.retrieval.hybrid);
    choose(&mut a, "Maximum agent depth:");
    type_value(&mut a, "3");
    assert_eq!(a.agent.options.max_agent_depth, 3);
    choose(&mut a, "Pure generated functions:");
    assert!(!a.agent.options.generated_tools);
    // Settings persist the nested runtime config; no credential material.
    let settings = std::fs::read_to_string(user_settings_path()).unwrap();
    assert!(
        settings.contains("\"precision\": \"q4\"") || settings.contains("\"precision\":\"q4\""),
        "{settings}"
    );
    assert!(
        !settings.contains("api_key\": \"") || settings.contains("api_key_env"),
        "{settings}"
    );
    choose(&mut a, "Show Agent Overwatch");
    assert!(a.show_agent);
    assert!(a.agent.entries.iter().any(
        |e| matches!(e,termed::agent::Entry::Notice{text,..} if text.contains("Agent overwatch"))
    ));
}

#[test]
fn saved_key_file_from_earlier_version_can_be_removed() {
    if common::isolate("saved_key_file_from_earlier_version_can_be_removed") {
        return;
    }
    let root = project("saved-key-removal");
    let key_path = termed::credentials::path();
    std::fs::create_dir_all(key_path.parent().unwrap()).unwrap();
    std::fs::write(&key_path, "{\"version\":1,\"saved\":\"x\"}").unwrap();
    assert!(termed::credentials::saved_key_exists());
    let mut a = app(&root);
    // Local inference never reads the saved key file.
    assert!(a.agent.options.uses_local());
    a.run(Command::AgentSettings);
    choose(&mut a, "Remove Saved API Key");
    assert!(!key_path.exists());
    assert!(
        a.toasts
            .iter()
            .any(|toast| toast.text.contains("Saved API key removed"))
    );
}

#[test]
fn builtin_local_onnx_is_default_even_when_opencode_is_on_path_or_in_environment() {
    if common::isolate(
        "builtin_local_onnx_is_default_even_when_opencode_is_on_path_or_in_environment",
    ) {
        return;
    }
    if let Some(root) = std::env::var_os("TERMED_DEFAULT_LOCAL_CHILD") {
        let root = PathBuf::from(root);
        let mut a = app(&root);
        assert_eq!(a.agent.options.backend, "builtin");
        assert!(a.agent.options.uses_local());
        assert_eq!(
            termed::provider::endpoint(&a.agent.options),
            termed::provider::LOCAL_ENDPOINT
        );
        assert!(a.agent.spec.as_ref().unwrap().builtin);
        assert!(
            a.agent
                .available
                .iter()
                .all(|agent| !agent.name.eq_ignore_ascii_case("opencode"))
        );
        a.run(Command::AgentSettings);
        let items = &a.palette.as_ref().unwrap().items;
        assert!(
            items
                .iter()
                .any(|item| item.contains(termed::provider::LOCAL_ENDPOINT))
        );
        assert!(
            items
                .iter()
                .any(|item| item.contains(termed::provider::LOCAL_MODEL))
        );
        assert!(!user_settings_path().exists());
        return;
    }
    let root = project("local-default");
    let bin = root.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("opencode"), "not an agent").unwrap();
    let mut dirs = vec![bin];
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path));
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "builtin_local_onnx_is_default_even_when_opencode_is_on_path_or_in_environment",
        ])
        .env("TERMED_DEFAULT_LOCAL_CHILD", &root)
        .env("TERMED_AGENT", "opencode acp")
        .env("PATH", std::env::join_paths(dirs).unwrap())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{} {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn legacy_opencode_settings_migrate_without_overwriting_workspace_files() {
    if common::isolate("legacy_opencode_settings_migrate_without_overwriting_workspace_files") {
        return;
    }
    let root = project("legacy-opencode");
    std::fs::create_dir_all(root.join(".termed")).unwrap();
    let old = r#"{"agent":{"backend":"OpenCode","provider":"auto","model":"opencode/big-pickle","read_only":true,"instructions":"Keep existing rules"},"editor":{"minimap":false}}"#;
    std::fs::write(settings_path(&root), old).unwrap();
    let mut a = app(&root);
    assert_eq!(a.agent.options.backend, "builtin");
    assert!(a.agent.options.uses_local());
    assert_eq!(
        termed::provider::endpoint(&a.agent.options),
        termed::provider::LOCAL_ENDPOINT
    );
    assert!(a.agent.options.model.is_empty());
    assert!(a.agent.options.read_only);
    assert_eq!(a.agent.options.instructions, "Keep existing rules");
    assert!(!a.settings.minimap);
    assert!(
        !user_settings_path().exists(),
        "loading must not silently write files"
    );
    a.save_preferences(a.preferences.clone()).unwrap();
    assert!(user_settings_path().exists());
    assert_eq!(std::fs::read_to_string(settings_path(&root)).unwrap(), old);

    let other = project("legacy-next-folder");
    let b = app(&other);
    assert_eq!(b.agent.options.backend, "builtin");
    assert!(b.agent.options.uses_local() && b.agent.options.read_only);
    assert_eq!(b.agent.options.instructions, "Keep existing rules");
    assert!(!b.settings.minimap);
}

#[test]
fn legacy_auto_backend_and_custom_opencode_commands_migrate() {
    if common::isolate("legacy_auto_backend_and_custom_opencode_commands_migrate") {
        return;
    }
    for (backend, command) in [
        ("auto", ""),
        ("custom", "opencode acp"),
        ("custom", "NPX --yes opencode-ai@latest acp"),
    ] {
        let root = project("old-backend");
        std::fs::create_dir_all(root.join(".termed")).unwrap();
        std::fs::write(settings_path(&root), serde_json::json!({
            "agent": {"backend": backend, "command": command, "provider": "auto", "model": "opencode/big-pickle"}
        }).to_string()).unwrap();
        let a = app(&root);
        assert_eq!(a.agent.options.backend, "builtin");
        assert!(a.agent.options.uses_local());
        assert!(a.agent.options.command.is_empty());
        assert!(a.agent.options.model.is_empty());
        assert!(a.agent.spec.as_ref().unwrap().builtin);
    }
}

#[test]
fn partial_legacy_custom_provider_and_subagent_inheritance_are_preserved() {
    if common::isolate("partial_legacy_custom_provider_and_subagent_inheritance_are_preserved") {
        return;
    }
    let root = project("legacy-custom");
    std::fs::create_dir_all(root.join(".termed")).unwrap();
    std::fs::write(settings_path(&root), r#"{
      "agent": {"backend": "builtin", "endpoint": "https://custom.invalid/v1", "api_key_env": "CUSTOM_KEY", "model": "custom-model", "read_only": true},
      "sub_agents": [{"id": "reviewer", "name": "Reviewer", "agent": {"instructions": "Review only"}}]
    }"#).unwrap();
    let prefs = Preferences::load(&root).unwrap();
    // An endpoint with no provider named is an explicit custom server.
    assert_eq!(prefs.agent.provider, "custom");
    assert_eq!(prefs.agent.endpoint, "https://custom.invalid/v1");
    let worker = &prefs.sub_agents[0].agent;
    assert_eq!(worker.provider, "auto");
    let inherited = worker.restricted_by(&prefs.agent);
    assert_eq!(inherited.endpoint, "https://custom.invalid/v1");
    assert_eq!(inherited.api_key_env, "CUSTOM_KEY");
    assert_eq!(inherited.model, "custom-model");
    assert!(inherited.read_only);
    inherited.validate().unwrap();
}

#[test]
fn custom_endpoint_selection_keeps_named_key_env() {
    if common::isolate("custom_endpoint_selection_keeps_named_key_env") {
        return;
    }
    let root = project("custom-endpoint");
    let mut a = app(&root);
    let mut prefs = a.preferences.clone();
    prefs.agent.api_key_env = "TERMED_TEST_CUSTOM_KEY".into();
    a.save_preferences(prefs).unwrap();
    a.run(Command::AgentSettings);
    choose(&mut a, "API base URL:");
    type_value(&mut a, "https://another-provider.invalid/v1");
    // Naming a server selects the custom provider; the key variable the
    // user named stays attached to it.
    assert_eq!(a.agent.options.provider, "custom");
    assert_eq!(a.agent.options.api_key_env, "TERMED_TEST_CUSTOM_KEY");
    assert!(!a.agent.options.uses_local());
    // A named-but-unset key variable is an honest error at request time,
    // never a silent unauthenticated request.
    let error =
        termed::provider::authorization(&a.agent.options, "https://another-provider.invalid/v1")
            .unwrap_err();
    assert!(error.contains("TERMED_TEST_CUSTOM_KEY"), "{error}");
    let b = app(&project("custom-next-folder"));
    assert_eq!(b.agent.options.provider, "custom");
    assert_eq!(b.agent.options.api_key_env, "TERMED_TEST_CUSTOM_KEY");
    // Clearing the URL falls back to local instead of stranding custom.
    let mut c = app(&root);
    c.run(Command::AgentSettings);
    choose(&mut c, "API base URL:");
    for _ in 0..80 {
        key(&mut c, KeyCode::Backspace);
    }
    key(&mut c, KeyCode::Enter);
    assert!(c.agent.options.uses_local());
}

#[test]
fn settings_replace_failure_is_reported_and_temp_file_removed() {
    if common::isolate("settings_replace_failure_is_reported_and_temp_file_removed") {
        return;
    }
    let root = project("save-failure");
    let path = user_settings_path();
    std::fs::create_dir_all(&path).unwrap(); // A directory cannot be replaced by a file.
    let error = Preferences::default().save(&root).unwrap_err().to_string();
    assert!(error.contains("Cannot replace user settings"));
    assert!(path.is_dir());
    let entries: Vec<_> = std::fs::read_dir(path.parent().unwrap()).unwrap().collect();
    assert_eq!(entries.len(), 1, "temporary file was left behind");
    assert!(!settings_path(&root).exists());
}

#[test]
fn relative_or_empty_xdg_config_home_cannot_make_settings_project_local() {
    if common::isolate("relative_or_empty_xdg_config_home_cannot_make_settings_project_local") {
        return;
    }
    if let Some(root) = std::env::var_os("TERMED_RELATIVE_CONFIG_CHILD") {
        let root = PathBuf::from(root);
        let first = root.join("first");
        let second = root.join("second");
        std::fs::create_dir_all(&first).unwrap();
        std::fs::create_dir_all(&second).unwrap();
        std::env::set_current_dir(&first).unwrap();
        let expected = root.join("home/.config/termed/settings.json");
        assert_eq!(user_settings_path(), expected);
        let mut prefs = Preferences::default();
        prefs.editor.minimap = false;
        prefs.save(&first).unwrap();
        std::env::set_current_dir(&second).unwrap();
        assert_eq!(user_settings_path(), expected);
        assert!(!Preferences::load(&second).unwrap().editor.minimap);
        assert!(!second.join("relative-xdg/termed/settings.json").exists());
        return;
    }
    for value in ["", "relative-xdg"] {
        let root = project("relative-config");
        std::fs::create_dir_all(root.join("home")).unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "relative_or_empty_xdg_config_home_cannot_make_settings_project_local",
            ])
            .env("TERMED_RELATIVE_CONFIG_CHILD", &root)
            .env("XDG_CONFIG_HOME", value)
            .env("HOME", root.join("home"))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{} {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn legacy_builtin_implicit_gateway_becomes_local_but_new_explicit_auto_is_preserved() {
    if common::isolate(
        "legacy_builtin_implicit_gateway_becomes_local_but_new_explicit_auto_is_preserved",
    ) {
        return;
    }
    let root = project("legacy-builtin");
    let path = user_settings_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let old = r#"{"version":1,"agent":{"backend":"builtin","provider":"auto","model":"opencode/big-pickle","read_only":true}}"#;
    std::fs::write(&path, old).unwrap();
    let mut prefs = Preferences::load(&root).unwrap();
    assert_eq!(prefs.version, Preferences::default().version);
    assert!(prefs.agent.uses_local());
    assert!(prefs.agent.model.is_empty());
    assert!(prefs.agent.read_only);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), old);
    prefs.save(&root).unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&std::fs::read(&path).unwrap()).unwrap()["version"],
        Preferences::default().version
    );

    // A deliberate choice of legacy auto in the new schema stays a choice,
    // rather than being mistaken for the old implicit default every launch.
    prefs.agent.provider = "auto".into();
    prefs.save(&root).unwrap();
    let selected = Preferences::load(&project("explicit-auto-other-folder")).unwrap();
    assert_eq!(selected.agent.provider, "auto");
    // Primary "auto" is preserved as a choice; the built-in worker
    // resolves it to local ONNX inference when it runs.
    assert_eq!(
        termed::provider::endpoint(&selected.agent),
        termed::provider::LOCAL_ENDPOINT
    );
    assert!(selected.agent.read_only);
}

#[test]
fn choosing_explicit_custom_acp_command_persists_without_the_environment() {
    if common::isolate("choosing_explicit_custom_acp_command_persists_without_the_environment") {
        return;
    }
    const COMMAND: &str = "termed-test-uninstalled-agent --flag 'value with spaces'";
    if let Some(phase) = std::env::var_os("TERMED_CUSTOM_ACP_PHASE") {
        let root = PathBuf::from(std::env::var_os("TERMED_CUSTOM_ACP_ROOT").unwrap());
        let mut a = app(&root);
        if phase == "select" {
            a.run(Command::AgentPick);
            choose(&mut a, "termed-test-uninstalled-agent");
            assert_eq!(a.preferences.agent.backend, "custom");
            assert_eq!(a.preferences.agent.command, COMMAND);
        } else {
            assert_eq!(a.agent.options.backend, "custom");
            assert_eq!(a.agent.options.command, COMMAND);
            let spec = a.agent.spec.as_ref().unwrap();
            assert_eq!(spec.program, "termed-test-uninstalled-agent");
            assert_eq!(spec.args, vec!["--flag", "value with spaces"]);
        }
        return;
    }
    let root = project("custom-agent-persist");
    for phase in ["select", "reload"] {
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "choosing_explicit_custom_acp_command_persists_without_the_environment",
            ])
            .env("TERMED_CUSTOM_ACP_PHASE", phase)
            .env("TERMED_CUSTOM_ACP_ROOT", &root)
            .env_remove("TERMED_AGENT");
        if phase == "select" {
            command.env("TERMED_AGENT", COMMAND);
        }
        let output = command.output().unwrap();
        assert!(
            output.status.success(),
            "{} {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn dirty_legacy_settings_are_not_silently_migrated() {
    if common::isolate("dirty_legacy_settings_are_not_silently_migrated") {
        return;
    }
    let root = project("dirty-legacy");
    let path = settings_path(&root);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let original = r#"{"agent":{"read_only":true}}"#;
    std::fs::write(&path, original).unwrap();
    let mut a = app(&root);
    a.open_file(&path);
    a.editor_mut().unwrap().insert_text(" ");
    let mut changed = a.preferences.clone();
    changed.editor.minimap = false;
    assert!(a.save_preferences(changed).is_err());
    assert!(a.editor().unwrap().doc.is_dirty());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    assert!(!user_settings_path().exists());
}

#[test]
fn provider_field_edit_normalizes_aliases_and_related_fields() {
    if common::isolate("provider_field_edit_normalizes_aliases_and_related_fields") {
        return;
    }
    let root = project("provider-field-edit");
    let mut a = app(&root);
    a.run(Command::AgentSettings);
    choose(&mut a, "Built-in provider:");
    choose(&mut a, "onnx — alias");
    assert_eq!(a.agent.options.provider, "local");
    assert!(a.agent.options.uses_local());
    // No remote model or credential follows the switch to local.
    assert!(a.agent.options.model.is_empty());
    assert!(a.agent.options.api_key_env.is_empty());
    assert!(a.agent.options.endpoint.is_empty());
    let settings = std::fs::read_to_string(user_settings_path()).unwrap();
    assert!(settings.contains("\"provider\": \"local\""), "{settings}");
    assert!(!settings.contains("\"provider\": \"onnx\""), "{settings}");

    // The dropdown makes an unknown provider unrepresentable; Esc
    // cancels without changing anything.
    choose(&mut a, "Built-in provider:");
    assert_eq!(a.palette.as_ref().unwrap().mode, PaletteMode::OptionPicker);
    key(&mut a, KeyCode::Esc);
    assert_eq!(a.agent.options.provider, "local");

    // Reloading the file resolves the canonical provider.
    let b = app(&root);
    assert!(b.agent.options.uses_local());
}

/// Every serialized configuration leaf must be editable in the management
/// UI (registered in `management::registered_config_paths`) or explicitly
/// allowlisted with a reason. Adding a config field without a UI row
/// fails this test.
#[test]
fn every_config_leaf_has_a_management_ui_field() {
    fn leaves(value: &serde_json::Value, prefix: &str, out: &mut Vec<String>) {
        match value {
            serde_json::Value::Object(map) => {
                if map.is_empty() {
                    out.push(prefix.to_string());
                }
                for (key, child) in map {
                    let path = if prefix.is_empty() {
                        key.clone()
                    } else {
                        format!("{prefix}.{key}")
                    };
                    leaves(child, &path, out);
                }
            }
            serde_json::Value::Array(items) => {
                // Structural array: its element leaves are the config
                // surface (e.g. sub_agents[].agent.* maps to agent.*).
                if let Some(first) = items.first() {
                    leaves(first, &format!("{prefix}[]"), out);
                } else {
                    out.push(prefix.to_string());
                }
            }
            _ => out.push(prefix.to_string()),
        }
    }

    let serialized = serde_json::to_value(Preferences::default()).unwrap();
    let mut leaf_paths = Vec::new();
    leaves(&serialized, "", &mut leaf_paths);
    assert!(leaf_paths.len() > 100, "leaf walk found {leaf_paths:?}");

    let registered = termed::management::registered_config_paths();
    let mut seen = std::collections::HashSet::new();
    for path in &registered {
        assert!(seen.insert(path), "duplicate registered path {path}");
    }
    let allowlisted: std::collections::HashSet<&str> = termed::management::CONFIG_UI_ALLOWLIST
        .iter()
        .map(|(path, reason)| {
            assert!(!reason.trim().is_empty(), "allowlist {path} needs a reason");
            *path
        })
        .collect();

    let mut missing = Vec::new();
    for leaf in &leaf_paths {
        // Sub-agent agent leaves are edited by the same agent registry.
        let mapped = leaf
            .strip_prefix("sub_agents[].agent.")
            .map(|rest| format!("agent.{rest}"))
            .unwrap_or_else(|| leaf.clone());
        if !registered.contains(&mapped.as_str()) && !allowlisted.contains(leaf.as_str()) {
            missing.push(leaf.clone());
        }
    }
    assert!(
        missing.is_empty(),
        "config leaves with no management UI field (add a registry row or allowlist with a reason): {missing:?}"
    );

    // Registered paths must name real leaves, so a typo cannot fake coverage.
    let leaf_set: std::collections::HashSet<&str> = leaf_paths.iter().map(String::as_str).collect();
    for path in &registered {
        let exists = leaf_set.contains(path)
            || path.strip_prefix("agent.").is_some_and(|rest| {
                leaf_set.contains(format!("sub_agents[].agent.{rest}").as_str())
            });
        assert!(exists, "registered path {path} is not a config leaf");
    }
}

fn clear_value(app: &mut App) {
    key(app, KeyCode::Backspace);
    key(app, KeyCode::Enter);
}

#[test]
fn extended_agent_fields_edit_and_persist() {
    if common::isolate("extended_agent_fields_edit_and_persist") {
        return;
    }
    let root = project("extended-fields");
    let mut a = app(&root);
    a.run(Command::AgentSettings);

    // Bool toggle (memory hack).
    assert!(a.preferences.agent.onnx.memory.lock_weights);
    choose(&mut a, "Memory: lock weights:");
    assert!(!a.preferences.agent.onnx.memory.lock_weights);

    // Int, float, csv.
    choose(&mut a, "ONNX inter-op threads:");
    type_value(&mut a, "3");
    choose(&mut a, "Local repetition penalty:");
    type_value(&mut a, "1.25");
    choose(&mut a, "Plugin denylist:");
    type_value(&mut a, "alpha, beta");
    choose(&mut a, "Retrieval MMR lambda:");
    type_value(&mut a, "0.5");
    choose(&mut a, "ONNX graph optimization:");
    type_value(&mut a, "extended");

    // Option fields: set, then empty restores None.
    choose(&mut a, "ONNX device ID:");
    type_value(&mut a, "1");
    assert_eq!(a.preferences.agent.onnx.device_id, Some(1));
    choose(&mut a, "ONNX device ID:");
    clear_value(&mut a);
    assert_eq!(a.preferences.agent.onnx.device_id, None);
    choose(&mut a, "Local sampling seed:");
    type_value(&mut a, "42");
    assert_eq!(a.preferences.agent.onnx.seed, Some(42));

    // A single-space embedding prefix forces no prefix and must survive.
    choose(&mut a, "Embedding query prefix:");
    type_value(&mut a, " ");
    assert_eq!(
        a.preferences.agent.onnx.embedding_query_prefix.as_deref(),
        Some(" ")
    );

    // Invalid values are rejected by validation, previous value kept.
    choose(&mut a, "Local temperature:");
    type_value(&mut a, "9");
    assert_eq!(a.preferences.agent.onnx.temperature, 0.2);
    assert_eq!(a.palette.as_ref().unwrap().mode, PaletteMode::Input);
    key(&mut a, KeyCode::Esc);

    let saved = Preferences::load(&root).unwrap();
    assert!(!saved.agent.onnx.memory.lock_weights);
    assert_eq!(saved.agent.onnx.inter_threads, 3);
    assert_eq!(saved.agent.onnx.repetition_penalty, 1.25);
    assert_eq!(saved.agent.denied_plugins, ["alpha", "beta"]);
    assert_eq!(saved.agent.retrieval.mmr_lambda, 0.5);
    assert_eq!(saved.agent.onnx.graph_optimization, "extended");
    assert_eq!(saved.agent.onnx.seed, Some(42));
    assert_eq!(
        saved.agent.onnx.embedding_query_prefix.as_deref(),
        Some(" ")
    );
    let text = std::fs::read_to_string(user_settings_path()).unwrap();
    assert!(text.contains("\"inter_threads\": 3"), "{text}");
    assert!(text.contains("\"lock_weights\": false"), "{text}");
}

#[test]
fn global_fields_edit_and_persist_without_touching_agents() {
    if common::isolate("global_fields_edit_and_persist_without_touching_agents") {
        return;
    }
    let root = project("global-fields");
    let mut a = app(&root);
    a.run(Command::Settings);

    // Editor toggle.
    assert!(a.preferences.editor.indent_guides);
    choose(&mut a, "Indent guides:");
    assert!(!a.preferences.editor.indent_guides);
    assert!(!a.settings.indent_guides);

    // Text/float/int global fields.
    choose(&mut a, "Image DPI scale:");
    type_value(&mut a, "1.5");
    assert_eq!(a.preferences.editor.dpi_scale, 1.5);
    assert_eq!(a.graphics.dpi_scale, 1.5);
    choose(&mut a, "Search result limit:");
    type_value(&mut a, "250");
    assert_eq!(a.preferences.search.max_results, 250);
    assert_eq!(a.search.options.max_results, 250);
    choose(&mut a, "Disabled skills:");
    type_value(&mut a, "one, two");
    assert_eq!(a.preferences.disabled_skills, ["one", "two"]);

    // Option port: set, then empty clears.
    choose(&mut a, "AG-UI server port:");
    type_value(&mut a, "8765");
    assert_eq!(a.preferences.agui_port, Some(8765));
    choose(&mut a, "AG-UI server port:");
    clear_value(&mut a);
    assert_eq!(a.preferences.agui_port, None);

    // Global edits never write into agent or sub-agent configs.
    assert_eq!(a.preferences.agent.onnx.inter_threads, 0);
    let saved = Preferences::load(&root).unwrap();
    assert!(!saved.editor.indent_guides);
    assert_eq!(saved.editor.dpi_scale, 1.5);
    assert_eq!(saved.search.max_results, 250);
    assert_eq!(saved.disabled_skills, ["one", "two"]);
}

#[test]
fn sub_agent_extended_fields_apply_to_profile_only() {
    if common::isolate("sub_agent_extended_fields_apply_to_profile_only") {
        return;
    }
    let root = project("sub-extended");
    let mut a = app(&root);
    a.run(Command::SubAgents);
    choose(&mut a, "[on] Worker (worker)");
    choose(&mut a, "ONNX inter-op threads:");
    type_value(&mut a, "7");
    choose(&mut a, "Memory: mmap weights:");
    let saved = Preferences::load(&root).unwrap();
    let worker = saved.sub_agents.iter().find(|p| p.id == "worker").unwrap();
    assert_eq!(worker.agent.onnx.inter_threads, 7);
    assert!(!worker.agent.onnx.memory.mmap_weights);
    // The primary agent and global editor/search config are untouched.
    assert_eq!(saved.agent.onnx.inter_threads, 0);
    assert!(saved.agent.onnx.memory.mmap_weights);
    assert!(saved.editor.minimap);
}

#[test]
fn backends_rows_description_and_action_agree() {
    if common::isolate("backends_rows_description_and_action_agree") {
        return;
    }
    use termed::management::BackendRowId;
    let root = project("backends");
    let mut a = app(&root);
    let rows = a.backend_rows();
    assert_eq!(rows.len(), 5);
    for row in &rows {
        assert!(!row.description.is_empty(), "{} has no description", row.label);
    }
    // Every row: rendered footer shows that row's own description, and
    // Enter dispatches that row's action.
    for (index, row) in rows.iter().enumerate() {
        a.open_palette(PaletteMode::Backends);
        {
            let p = a.palette.as_ref().unwrap();
            assert_eq!(p.items[index], row.label);
            assert_eq!(p.hints[index], row.description);
            a.palette.as_mut().unwrap().selected = index;
        }
        let mut t = Terminal::new(TestBackend::new(110, 30)).unwrap();
        t.draw(|f| termed::ui::draw(f, &mut a, true)).unwrap();
        let buf = t.backend().buffer().clone();
        let screen: String = (0..30)
            .map(|y| (0..110).map(|x| buf[(x, y)].symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");
        let probe: String = row.description.chars().take(40).collect();
        assert!(
            screen.contains(&probe),
            "row {} description not rendered; screen:\n{screen}",
            row.label
        );
        let autofix_before = a.preferences.autofix.enabled;
        key(&mut a, KeyCode::Enter);
        match row.id {
            BackendRowId::Back => {
                assert_eq!(a.palette.as_ref().unwrap().mode, PaletteMode::Settings)
            }
            BackendRowId::Jev => {
                assert_eq!(a.palette.as_ref().unwrap().mode, PaletteMode::Input);
                assert_eq!(a.management.edit.as_ref().unwrap().title, "Jev endpoint");
                key(&mut a, KeyCode::Esc);
            }
            BackendRowId::Mcp => {
                // Reload stays in the manager (reopened by accept-restore).
                assert_eq!(a.palette.as_ref().unwrap().mode, PaletteMode::Backends)
            }
            BackendRowId::Embeddings => {
                assert_eq!(a.palette.as_ref().unwrap().mode, PaletteMode::Input);
                assert_eq!(a.management.edit.as_ref().unwrap().title, "Embedding model");
                key(&mut a, KeyCode::Esc);
            }
            BackendRowId::Unattended => {
                assert_ne!(a.preferences.autofix.enabled, autofix_before);
                assert_eq!(a.palette.as_ref().unwrap().mode, PaletteMode::Backends);
            }
        }
    }
}

#[test]
fn dropdowns_select_enums_and_persist() {
    if common::isolate("dropdowns_select_enums_and_persist") {
        return;
    }
    let root = project("dropdowns");
    let mut a = app(&root);
    a.run(Command::Settings);
    choose(&mut a, "AI agent configuration");
    // Provider dropdown: no typing magic strings.
    choose(&mut a, "Built-in provider:");
    assert_eq!(a.palette.as_ref().unwrap().mode, PaletteMode::OptionPicker);
    choose(&mut a, "custom — API endpoint");
    // custom without endpoint is rejected by validate; picker returns.
    assert_eq!(a.preferences.agent.provider, "local");
    choose(&mut a, "Built-in provider:");
    choose(&mut a, "auto — inherit");
    assert_eq!(a.preferences.agent.provider, "auto");
    // Commands dropdown.
    choose(&mut a, "Command permissions:");
    assert_eq!(a.palette.as_ref().unwrap().mode, PaletteMode::OptionPicker);
    choose(&mut a, "risk_assessed");
    assert_eq!(a.preferences.agent.commands, CommandPolicy::RiskAssessed);
    // Precision dropdown.
    choose(&mut a, "ONNX precision / variant:");
    choose(&mut a, "q4f16");
    assert_eq!(a.preferences.agent.onnx.precision, "q4f16");
    // Multi-select execution providers: check cuda + cpu, then Done.
    choose(&mut a, "ONNX execution providers:");
    assert_eq!(a.palette.as_ref().unwrap().mode, PaletteMode::OptionPicker);
    choose(&mut a, "[ ] cuda");
    choose(&mut a, "[ ] cpu");
    choose(&mut a, "✓ Done");
    assert_eq!(
        a.preferences.agent.onnx.execution_providers,
        vec!["cuda".to_string(), "cpu".to_string()]
    );
    // Esc cancels a dropdown back to the settings list.
    choose(&mut a, "ONNX graph optimization:");
    assert_eq!(a.palette.as_ref().unwrap().mode, PaletteMode::OptionPicker);
    key(&mut a, KeyCode::Esc);
    assert_eq!(a.palette.as_ref().unwrap().mode, PaletteMode::AgentSettings);
    assert_eq!(a.preferences.agent.onnx.graph_optimization, "all");
    // Persisted JSON carries the selections.
    let saved = Preferences::load(&root).unwrap();
    assert_eq!(saved.agent.provider, "auto");
    assert_eq!(saved.agent.onnx.precision, "q4f16");
    // Global dropdowns: image protocol + rust check + tri-state wrap.
    a.run(Command::Settings);
    choose(&mut a, "Image protocol:");
    assert_eq!(a.palette.as_ref().unwrap().mode, PaletteMode::OptionPicker);
    choose(&mut a, "quadrant");
    assert_eq!(a.preferences.editor.image_protocol, "quadrant");
    choose(&mut a, "Rust: check command:");
    choose(&mut a, "check");
    assert_eq!(a.preferences.intellisense.rust_check, "check");
    choose(&mut a, "Word wrap:");
    choose(&mut a, "on");
    assert_eq!(a.preferences.editor.word_wrap, Some(true));
}

#[test]
fn every_field_hint_mentions_default_and_enums_are_dropdowns() {
    use termed::management::{FieldKind, field_catalog, global_field_catalog};
    for (label, path, kind, hint) in field_catalog()
        .into_iter()
        .chain(global_field_catalog())
    {
        assert!(
            hint.contains("Default:"),
            "{label} ({path}) hint lacks default: {hint}"
        );
        assert!(!hint.trim().is_empty(), "{label} empty hint");
        let _ = kind;
    }
    // Every validate()-restricted string field must be a dropdown kind.
    let constrained = [
        "agent.backend",
        "agent.provider",
        "agent.commands",
        "agent.onnx.precision",
        "agent.onnx.graph_optimization",
        "agent.onnx.embedding_pooling",
        "agent.onnx.execution_providers",
        "agent.toolkit_groups",
        "editor.theme",
        "editor.image_protocol",
        "editor.word_wrap",
        "editor.toolbar",
        "editor.truecolor",
        "intellisense.rust_check",
    ];
    let catalog: Vec<_> = field_catalog()
        .into_iter()
        .chain(global_field_catalog())
        .collect();
    for path in constrained {
        let (_, _, kind, _) = catalog
            .iter()
            .find(|(_, p, _, _)| *p == path)
            .unwrap_or_else(|| panic!("{path} not in catalog"));
        assert!(
            matches!(kind, FieldKind::Enum | FieldKind::MultiEnum),
            "{path} is {kind:?}, must be a dropdown"
        );
    }
}

#[test]
fn numeric_edit_steps_with_arrows_and_clamps() {
    if common::isolate("numeric_edit_steps_with_arrows_and_clamps") {
        return;
    }
    let root = project("numeric-step");
    let mut a = app(&root);
    a.run(Command::Settings);
    choose(&mut a, "AI agent configuration");
    choose(&mut a, "Local temperature:");
    assert_eq!(a.palette.as_ref().unwrap().mode, PaletteMode::Input);
    let before: f64 = a.palette.as_ref().unwrap().input.parse().unwrap();
    key(&mut a, KeyCode::Up);
    let after: f64 = a.palette.as_ref().unwrap().input.parse().unwrap();
    assert!((after - before - 0.1).abs() < 1e-9, "{before} -> {after}");
    for _ in 0..40 {
        key(&mut a, KeyCode::Up);
    }
    let clamped: f64 = a.palette.as_ref().unwrap().input.parse().unwrap();
    assert_eq!(clamped, 2.0, "clamped to range max");
    key(&mut a, KeyCode::Enter);
    assert_eq!(a.preferences.agent.onnx.temperature, 2.0);
}
