//! termed — a terminal code editor with a Visual Studio-grade look and feel.

pub mod a2a;
pub mod aep;
pub mod agent;
pub mod agui;
pub mod ai;
pub mod app;
pub mod archive;
pub mod autodiscover;
pub mod autofix;
pub mod avant;
pub mod automation;
pub mod builtin_agent;
pub mod clipboard;
pub mod code_intel;
pub mod commands;
pub mod config;
pub mod credentials;
pub mod decisions;
pub mod document;
pub mod editor;
pub mod embeddings;
pub mod explorer;
pub mod fuzzy;
pub mod generated_tools;
pub mod graphics;
pub mod highlight;
pub mod icons;
pub mod image_view;
pub mod dock;
pub mod local_server;
pub mod ludicrous;
#[allow(clippy::all)]
pub mod ludicrous_memory;
#[allow(clippy::all)]
pub mod ludicrous_ops;
#[allow(clippy::all)]
pub mod ludicrous_plan;
#[allow(clippy::all)]
pub mod ludicrous_repo;
pub mod cargo_intel;
pub mod intellisense;
pub mod lsp;
pub mod management;
pub mod mcp;
mod model_response;
pub mod neon;
pub mod plugin;
pub mod terminal;
pub mod process_guard;
pub mod provider;
pub mod search;
pub mod shell;
pub mod skills;
pub mod supervision;
pub mod theme;
pub mod text_encoding;
pub mod tool_bridge;
pub mod toolkit;
pub mod ui;

#[cfg(test)]
mod test_support;