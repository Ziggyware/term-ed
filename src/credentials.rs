//! User-local secrets. Never serialized into workspace preferences or prompts.
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

pub const MAX_KEY_BYTES: usize = 4096;

/// Where a saved API key from earlier versions may still live. The file is
/// no longer read; it stays private from agent file/context tools until the
/// user removes it (Settings → AI agent configuration).
pub fn path() -> PathBuf {
    crate::config::config_dir().join("credentials.json")
}

/// Avoid accidentally sending credentials through the agent's file/context APIs,
/// including when the user opens their home directory as a workspace.
pub fn is_private_path(candidate: &Path) -> bool {
    let secret = path();
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let (Ok(a), Ok(b)) = (fs::metadata(candidate), fs::metadata(&secret)) {
            if a.dev() == b.dev() && a.ino() == b.ino() {
                return true;
            }
        }
    }
    crate::search::absolute_path(candidate) == crate::search::absolute_path(&secret)
        || candidate
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with(".credentials-"))
}

pub fn validate_key(key: &str) -> Result<&str> {
    let key = key.trim();
    if key.is_empty() || key.len() > MAX_KEY_BYTES || key.chars().any(char::is_control) {
        bail!("Enter a nonempty API key of at most 4096 bytes, without control characters");
    }
    Ok(key)
}

/// Never derives Debug/Serialize: a resolved key must not appear in settings or logs.
pub struct Secret(String);
impl Secret {
    pub fn expose(&self) -> &str {
        &self.0
    }
}
impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret([REDACTED])")
    }
}

pub fn secret_from_environment(value: &str) -> Result<Secret> {
    Ok(Secret(validate_key(value)?.into()))
}

/// Whether a saved key file from an earlier version is still on disk.
pub fn saved_key_exists() -> bool {
    path().is_file()
}

/// Remove the saved key file. Refuses symlinks, like every other path that
/// touches this file.
pub fn remove_saved() -> Result<()> {
    let file = path();
    match fs::symlink_metadata(&file) {
        Ok(m) if m.file_type().is_symlink() || !m.is_file() => {
            bail!("Saved credential path is not a regular file; remove it by hand")
        }
        Ok(_) => fs::remove_file(&file).context("Cannot remove saved API key"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).context("Cannot inspect saved credential file"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_never_prints_its_value() {
        let key = secret_from_environment("test-local-key").unwrap();
        assert_eq!(key.expose(), "test-local-key");
        assert!(!format!("{key:?}").contains("test-local-key"));
        assert!(secret_from_environment("bad\r\nheader").is_err());
        assert!(secret_from_environment("   ").is_err());
    }
}
