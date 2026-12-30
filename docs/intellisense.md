# IntelliSense (Language Servers + Cargo)

term-ed speaks the Language Server Protocol over stdio. When a server for
the file's language is installed, you get real completion, hover,
diagnostics, navigation, rename, code actions, formatting, inlay hints
and semantic highlighting. When no server is available, everything falls
back silently to the built-in code intelligence (see
[code-intelligence.md](code-intelligence.md)) — never an error dialog,
just a status-bar hint.

Servers start lazily on first use, one per language, rooted at the nearest
project marker (`Cargo.toml`, `package.json`, `pyproject.toml`, `go.mod`,
`compile_commands.json`, `*.sln`/`*.csproj`). A crashed server restarts
with backoff; open documents are re-synced. The UI thread never blocks on
a server: requests are asynchronous, debounced, timed out and capped
(message size, completion items, diagnostics).

## Servers and install commands

| Language | Server(s), in preference order | Install |
|---|---|---|
| Rust | `rust-analyzer` | `rustup component add rust-analyzer` |
| TypeScript / JavaScript | `typescript-language-server` | `npm i -g typescript-language-server typescript` |
| Python | `pyright-langserver`, then `pylsp` | `npm i -g pyright` or `pip install python-lsp-server` |
| Go | `gopls` | `go install golang.org/x/tools/gopls@latest` |
| C / C++ | `clangd` | your LLVM package (`winget install LLVM.LLVM`, `apt install clangd`, `brew install llvm`) |
| C# | `csharp-ls`, then `omnisharp` | `dotnet tool install -g csharp-ls` |
| TOML (incl. Cargo.toml) | `taplo` | `cargo install taplo-cli --locked` |
| JSON | `vscode-json-languageserver` | `npm i -g vscode-langservers-extracted` |
| YAML | `yaml-language-server` | `npm i -g yaml-language-server` |

On Windows the same commands work from PowerShell; make sure the install
directory (`~/.cargo/bin`, npm global bin, `~/.dotnet/tools`) is on `PATH`.

Override any command in Settings → **IntelliSense server commands**, e.g.
`rust=rust-analyzer; python=pylsp`. An empty command (`python=`) disables
that language. Unknown languages are ignored.

## Keys

| Action | Key |
|---|---|
| Completion (also auto while typing) | `Ctrl+Space` |
| Hover | `Ctrl+K` then `Ctrl+I` |
| Quick fix / code actions | `Ctrl+.` |
| Format document | `Shift+Alt+F` |
| Document symbols | `Ctrl+Shift+O` |
| Workspace symbols | `Ctrl+T` |
| Problems list | `Ctrl+Shift+M` |
| Next / previous problem | `Alt+F8` / `Shift+Alt+F8` |
| Go to definition / references / rename / inspect | `F12` / `Shift+F12` / `F2` / `Ctrl+F2` (server first, built-in fallback) |
| Signature help, go to type definition / implementation | Command Palette |

In the completion popup: `↑`/`↓` select (documentation resolves lazily),
`Enter`/`Tab` accept, `Esc` dismiss. Snippet placeholders are stepped
through with `Tab`. Auto-import edits from the server are applied with
the completion. Rename and code-action workspace edits open a preview
list first; applying is a normal undoable editor edit per file.

Diagnostics appear as gutter signs (`✖`/`⚠`), underlined ranges, a
status-bar `✖ n ⚠ m` count (click for the problems list), and in the
problems list itself. Inlay hints render dimmed at end of line; semantic
tokens recolor identifiers over the syntax highlighting.

## Rust and Cargo

rust-analyzer is configured from Settings: all Cargo features or a feature
list, check command (`clippy` / `check` / `none`), proc macros, completion
auto-import and postfix completion. `use` path completion, hover and
diagnostics come from rust-analyzer as usual.

`Cargo.toml` gets built-in intelligence even without taplo:

- **Dependency name completion** from your Cargo.lock, the local registry
  cache (`~/.cargo/registry`), workspace members, and the crates.io
  sparse index (cached on disk, TTL configurable, offline fallback).
- **Version completion** for the crate on that line, newest first,
  yanked versions excluded.
- **Feature completion** inside `features = [...]`.
- **Hover** on a dependency shows versions/features.
- **Diagnostics** for unknown crates, versions and features, computed
  locally (no network on the typing path).

## Configuration

Every value is editable in Settings (the `IntelliSense …` rows) and
stored under `intellisense` in the settings JSON: master switch, server
command overrides, completion auto-trigger / trigger characters / max
items / snippets, hover, diagnostics (master / underline / gutter),
inlay hints, semantic tokens, signature help, format-on-save, the Rust
options above, Cargo.toml completion, and the index-cache TTL in hours.
The configuration-coverage test fails if a new setting ever lacks a UI
row.

## Agent tools

The built-in agent gets three tools (group `code`): `lsp_diagnostics`
(real errors/warnings after an edit), `lsp_definition` and
`lsp_references`. They use the running server when available and fall
back to built-in code intelligence, saying which source answered.
