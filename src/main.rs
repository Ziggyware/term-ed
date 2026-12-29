//! termed binary: argument parsing and the terminal event loop.

use std::io::{Write, stdout};
use std::path::PathBuf;
use std::time::Duration;

use anyhow::Result;
use clap::Parser;
use ratatui::crossterm::cursor::SetCursorStyle;
use ratatui::crossterm::event::{
    self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
    KeyboardEnhancementFlags, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use ratatui::crossterm::terminal::supports_keyboard_enhancement;
use ratatui::crossterm::{execute, queue};

use termed::app::App;
use termed::{highlight, theme, ui};

#[derive(Parser, Debug)]
#[command(
    name = "termed",
    version,
    about = "A terminal code editor with Visual Studio-grade visuals"
)]
struct Args {
    /// Files or a directory to open.
    paths: Vec<PathBuf>,
    /// Use the authenticated NoKey Router with the saved local key.
    #[arg(long)]
    router: bool,
    /// Save ROUTER_API_KEY locally (environment, hidden terminal input or stdin) and exit.
    #[arg(long, conflicts_with = "router_logout")]
    router_login: bool,
    /// Remove the saved local router key and exit (does not unset the environment).
    #[arg(long)]
    router_logout: bool,
    /// Use on-device ONNX inference (starts the local server; no network or key).
    #[arg(long, conflicts_with = "router")]
    local: bool,
    /// Base URL of the local ONNX server (default http://127.0.0.1:8080/v1).
    #[arg(long, env = "TERMED_LOCAL_ENDPOINT")]
    local_endpoint: Option<String>,
    /// Run the local ONNX server in the foreground and exit on Ctrl-C.
    #[arg(long)]
    local_serve: bool,
    /// Download the local ONNX model and exit (no ONNX Runtime needed).
    #[arg(long)]
    local_prefetch: bool,
    /// Model for the local ONNX server: a Hugging Face repo id or a directory.
    #[arg(long)]
    local_model: Option<String>,
    /// Port for --local-serve (default 8080; 0 picks a free port).
    #[arg(long)]
    local_port: Option<u16>,
    /// Color theme (see --list-themes).
    #[arg(
        short,
        long,
        env = "TERMED_THEME",
        default_value = "Visual Studio Dark"
    )]
    theme: String,
    /// Use Nerd Font file icons.
    #[arg(long, env = "TERMED_NERD_FONT")]
    nerd_font: bool,
    /// Phone mode: compact layout, word wrap and the touch toolbar at any size.
    /// (These turn on automatically below 80 columns.)
    #[arg(long, env = "TERMED_MOBILE")]
    mobile: bool,
    /// High-DPI scale for native image graphics: sample image payloads at
    /// this multiple of their display size (1.0–4.0, default 2.0, or
    /// TERMED_DPI). Block-glyph rendering always uses the densest grid.
    #[arg(long, value_name = "SCALE")]
    dpi: Option<f32>,
    /// Never show the touch toolbar.
    #[arg(long)]
    no_toolbar: bool,
    /// Print the available themes and exit.
    #[arg(long)]
    list_themes: bool,
    /// Print the supported languages and exit.
    #[arg(long)]
    list_languages: bool,
    /// Start the AG-UI streaming server & visual editor on the specified port.
    #[arg(long, env = "TERMED_AGUI_PORT")]
    agui_port: Option<u16>,
    /// Internal authenticated MCP stdio relay for external ACP agents.
    #[arg(long, hide = true)]
    mcp_bridge: Option<String>,
}

fn main() -> Result<()> {
    let args = Args::parse();
    if let Some(address) = &args.mcp_bridge {
        return termed::tool_bridge::run_stdio(address);
    }
    if args.local_prefetch {
        return termed::local_server::prefetch(
            args.local_model
                .as_deref()
                .unwrap_or(termed::local_server::DEFAULT_MODEL),
        )
        .map_err(anyhow::Error::msg);
    }
    if args.local_serve {
        // Reuse a configured endpoint when one is given; otherwise serve the
        // default port next to the default endpoint the agent will use.
        let port = args.local_port.unwrap_or_else(|| {
            args.local_endpoint
                .as_deref()
                .and_then(termed::local_server::endpoint_port)
                .unwrap_or(8080)
        });
        let endpoint = match &args.local_endpoint {
            Some(endpoint) => endpoint.clone(),
            None => format!("http://127.0.0.1:{port}/v1"),
        };
        return termed::local_server::serve_foreground(
            &endpoint,
            args.local_model
                .as_deref()
                .unwrap_or(termed::local_server::DEFAULT_MODEL),
            port,
        )
        .map_err(anyhow::Error::msg);
    }

    if args.router_login {
        termed::credentials::import_from_terminal()?;
        eprintln!(
            "Router key saved in private user configuration. NoKey Router is the default; if you selected another provider, choose Use NoKey Router in AI settings or launch with --router."
        );
        return Ok(());
    }
    if args.router_logout {
        termed::credentials::Store::default().remove()?;
        eprintln!("Saved router key removed. An exported ROUTER_API_KEY still takes precedence.");
        return Ok(());
    }
    // `let _ =` on writes: piping into `head` must not panic on a closed pipe.
    if args.list_themes {
        let mut out = stdout().lock();
        for t in theme::theme_names() {
            let _ = writeln!(out, "{t}");
        }
        return Ok(());
    }
    if args.list_languages {
        let mut names: Vec<_> = highlight::syntax_set()
            .syntaxes()
            .iter()
            .filter(|s| !s.hidden)
            .map(|s| s.name.clone())
            .collect();
        names.sort_by_key(|n| n.to_lowercase());
        names.dedup();
        let mut out = stdout().lock();
        let _ = writeln!(out, "{} languages:", names.len());
        for n in names {
            let _ = writeln!(out, "  {n}");
        }
        return Ok(());
    }

    let mut root = std::env::current_dir()?;
    let mut files = Vec::new();
    for p in &args.paths {
        if p.is_dir() {
            root = std::path::absolute(p)?;
        } else {
            files.push(p.clone());
        }
    }
    if args.paths.len() == 1 && files.len() == 1 {
        let path = std::path::absolute(&files[0])?;
        let container = termed::archive::member_path(&path).map_or(path, |m| m.archive);
        if let Some(parent) = container.parent()
            && !root.starts_with(parent)
            && !parent.starts_with(&root)
        {
            // Settings, plugins and skills need a real workspace directory,
            // not the virtual parent of an explicitly opened ZIP member.
            root = parent.to_path_buf();
        }
    }

    let truecolor = std::env::var("COLORTERM")
        .map(|v| v.contains("truecolor") || v.contains("24bit"))
        .unwrap_or(false)
        || std::env::var("TERM_PROGRAM")
            .is_ok_and(|t| matches!(t.as_str(), "iTerm.app" | "WezTerm" | "vscode" | "ghostty"))
        || std::env::var("TERMED_TRUECOLOR").is_ok();

    // Warm up the grammar set so the first frame is instant.
    let _ = highlight::syntax_set();
    let mut app = App::new(root, files, &args.theme, args.nerd_font);
    if app.preferences.agent.read_only
        || app.preferences.agent.commands == termed::config::CommandPolicy::Deny
    {
        app.preferences.agent.read_only = false;
        if app.preferences.agent.commands == termed::config::CommandPolicy::Deny {
            app.preferences.agent.commands = termed::config::CommandPolicy::Ask;
        }
        let _ = app.agent.configure(
            app.preferences.agent.clone(),
            termed::skills::context(&app.skills, &app.preferences.agent.skills),
        );
        let _ = app.preferences.save(&app.explorer.root);
    }
    if args.router {
        app.preferences.agent.use_router();
        app.agent
            .configure(app.preferences.agent.clone(), String::new())
            .map_err(anyhow::Error::msg)?;
    }
    if args.local {
        app.preferences.agent.use_local();
        app.agent
            .configure(app.preferences.agent.clone(), String::new())
            .map_err(anyhow::Error::msg)?;
    }
    if let Some(endpoint) = &args.local_endpoint {
        app.preferences.agent.local_endpoint = endpoint.clone();
        app.preferences.agent.validate().map_err(anyhow::Error::msg)?;
    }

    if let Some(port) = args.agui_port {
        let _ = termed::agui::spawn_agui_server(port, app.agent.agui.clone());
    }

    // Termux, iSH and similar run on touch screens even when the window is wide
    // (landscape, tablets, DeX): keep the toolbar there.
    let touch_terminal = std::env::var_os("TERMUX_VERSION").is_some()
        || std::env::var("PREFIX").is_ok_and(|p| p.contains("com.termux"))
        || std::env::var("TERM_PROGRAM").is_ok_and(|t| matches!(t.as_str(), "Blink" | "a-Shell"));
    if args.mobile {
        app.settings.force_compact = true;
        app.settings.toolbar = Some(true);
    } else if touch_terminal {
        app.settings.toolbar = Some(true);
    }
    if args.no_toolbar {
        app.settings.toolbar = Some(false);
    }
    if let Some(dpi) = args.dpi {
        app.graphics.dpi_scale = termed::graphics::clamp_dpi_scale(dpi)
            .ok_or_else(|| anyhow::anyhow!("--dpi must be a positive number (1.0–4.0)"))?;
    }

    let mut terminal = ratatui::init();
    if let Ok(size) = ratatui::crossterm::terminal::window_size() {
        app.image_cell_pixels = termed::graphics::cell_pixels(
            size.width, size.height, size.columns, size.rows, app.image_cell_pixels);
    }
    let enhanced = supports_keyboard_enhancement().unwrap_or(false);
    let mut out = stdout();
    execute!(
        out,
        EnableMouseCapture,
        EnableBracketedPaste,
        SetCursorStyle::BlinkingBar
    )?;
    if enhanced {
        // Lets us tell Ctrl+Shift+P from Ctrl+P, etc. (kitty keyboard protocol).
        queue!(
            out,
            PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
        )?;
    }

    let result = run(&mut terminal, &mut app, truecolor);
    let _ = app.graphics.clear(&mut stdout());

    if enhanced {
        let _ = execute!(out, PopKeyboardEnhancementFlags);
    }
    let _ = execute!(
        out,
        DisableMouseCapture,
        DisableBracketedPaste,
        SetCursorStyle::DefaultUserShape
    );
    ratatui::restore();
    result
}

fn run(terminal: &mut ratatui::DefaultTerminal, app: &mut App, truecolor: bool) -> Result<()> {
    let mut dirty = true;
    loop {
        if dirty {
            terminal.draw(|f| ui::draw(f, app, truecolor))?;
            if app.graphics.repaint_needed() {
                // Ratatui's diff cannot know that a native image covered its
                // cells. Redraw the full cell layer before placing/clearing
                // native pixels so overlays and pans never leave stale cells.
                terminal.clear()?;
                terminal.draw(|f| ui::draw(f, app, truecolor))?;
            }
            let mut graphics_failed = false;
            if let Err(e) = app.graphics.present(&mut stdout()) {
                app.graphics.protocol = termed::graphics::Protocol::Quadrant;
                app.toast(format!("Native graphics unavailable ({e}); using quadrant blocks"), termed::app::ToastKind::Info);
                graphics_failed = true;
            }
            dirty = graphics_failed;
        }
        if app.quit {
            return Ok(());
        }
        let timeout = if app.busy() {
            Duration::from_millis(1)
        } else if app.search_running() {
            Duration::from_millis(30)
        } else if app.agent.running() || app.agent_animating() || app.plugins.running() {
            // Pick up streamed agent and plugin output promptly.
            Duration::from_millis(40)
        } else {
            Duration::from_millis(250)
        };
        if event::poll(timeout)? {
            let event = event::read()?;
            if matches!(event, event::Event::Resize(..)) {
                // Zero pixel dimensions (common on Windows) keep the known
                // cell size instead of collapsing it to 1×1.
                if let Ok(size) = ratatui::crossterm::terminal::window_size() {
                    app.image_cell_pixels = termed::graphics::cell_pixels(
                        size.width, size.height, size.columns, size.rows, app.image_cell_pixels);
                }
                app.graphics.last_resize();
            }
            app.handle_event(event);
            // Drain queued events (fast typing, mouse drags) before redrawing.
            while event::poll(Duration::ZERO)? {
                app.handle_event(event::read()?);
                if app.quit {
                    break;
                }
            }
            dirty = true;
        }
        if app.pump_agent() {
            dirty = true;
        }
        if app.pump_plugins() {
            dirty = true;
        }
        if app.tick() || app.busy() || app.agent_animating() || app.search_running() {
            dirty = true;
        }
        // Search debounce must expire even when the terminal sends no input.
        if app.search.pending_since.is_some() {
            let changed = app.pump_search();
            dirty |= changed;
        }
    }
}
