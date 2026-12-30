//! Provider selection: on-device ONNX inference by default, or the user's
//! own OpenAI-compatible endpoint when explicitly selected.
use crate::config::AgentConfig;
use crate::credentials::Secret;

/// Default base URL of the on-device ONNX inference server
/// (`local_inference/onnx_server.py`). Loopback only: prompts never leave
/// the machine, and no API key is involved.
pub const LOCAL_ENDPOINT: &str = "http://127.0.0.1:8080/v1";
/// Model id reported when the local server has not advertised one yet.
pub const LOCAL_MODEL: &str = "local-onnx";
/// Environment overrides for the local endpoint, in priority order.
pub const LOCAL_ENDPOINT_ENVS: [&str; 2] = ["TERMED_LOCAL_ENDPOINT", "TERMED_ONNX_ENDPOINT"];

/// Accept the root URLs OpenAI-compatible servers print at launch. A bare
/// origin (`https://host`, `http://host:port`, loopback included) gets the
/// conventional `/v1`; any URL with a path is used verbatim, so a
/// deliberately unversioned API or a proxy path keeps working.
pub fn custom_endpoint(input: &str) -> String {
    let base = input.trim().trim_end_matches('/');
    let base = base.strip_suffix("/chat/completions").unwrap_or(base);
    if let Some(authority) = base
        .strip_prefix("http://")
        .or_else(|| base.strip_prefix("https://"))
    {
        let pathless = authority
            .split_once('/')
            .is_none_or(|(_, path)| path.is_empty());
        let (host, port) = if let Some(rest) = authority.strip_prefix("[::1]") {
            ("[::1]", rest)
        } else {
            let host = authority.split(':').next().unwrap_or("");
            (host, &authority[host.len()..])
        };
        if pathless
            && !host.is_empty()
            && (port.is_empty()
                || port
                    .strip_prefix(':')
                    .is_some_and(|p| p.parse::<u16>().is_ok()))
        {
            return format!("{base}/v1");
        }
    }
    base.into()
}

/// Resolve the local ONNX server base URL: the configured local endpoint,
/// then the environment overrides, then the loopback default. A bare host
/// gets `/v1`, exactly like a custom endpoint.
pub fn local_endpoint(options: &AgentConfig) -> String {
    let configured = if !options.local_endpoint.trim().is_empty() {
        custom_endpoint(&options.local_endpoint)
    } else if let Some(value) = LOCAL_ENDPOINT_ENVS
        .iter()
        .filter_map(|name| std::env::var(name).ok())
        .find(|value| !value.trim().is_empty())
    {
        custom_endpoint(&value)
    } else {
        LOCAL_ENDPOINT.into()
    };
    // When the configured loopback port was occupied by another app, the
    // server auto-started on a shifted port; every consumer (chat,
    // embeddings, retrieval) resolves through here so they all agree.
    crate::local_server::resolved_endpoint(&configured).unwrap_or(configured)
}

/// The base URL requests go to. Local inference is the default; `auto`
/// (inheritance, unresolved) also lands on the local server.
pub fn endpoint(options: &AgentConfig) -> String {
    if options.uses_custom() && !options.endpoint.trim().is_empty() {
        custom_endpoint(&options.endpoint)
    } else {
        local_endpoint(options)
    }
}

pub fn authorization(options: &AgentConfig, _endpoint: &str) -> Result<Option<Secret>, String> {
    // Local inference needs no key, and no credential must ever be sent to
    // it, even if settings still name one from a custom configuration.
    if !options.uses_custom() || options.api_key_env.is_empty() {
        return Ok(None);
    }
    let value = std::env::var(&options.api_key_env).map_err(|_| {
        format!(
            "Set the {} environment variable for this provider",
            options.api_key_env
        )
    })?;
    let key = crate::credentials::secret_from_environment(&value).map_err(|e| e.to_string())?;
    Ok(Some(key))
}

pub fn sanitize(message: &str, key: Option<&Secret>) -> String {
    let text = match key {
        Some(k) => message.replace(k.expose(), "[REDACTED]"),
        None => message.to_string(),
    };
    // Provider errors can echo request excerpts or credentials.  Apply the
    // runtime redaction pass in addition to exact-key replacement and keep
    // the existing bounded error size.
    let text = crate::ai::redact_text(&text, &[]).text;
    crate::supervision::excerpt(&text, 2000)
}

/// Models offered before the local server has advertised its own list.
pub fn local_models() -> Vec<(String, String)> {
    vec![(LOCAL_MODEL.into(), "Local ONNX (this machine)".into())]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepts_bare_origins_and_strips_chat_completions() {
        for (input, expected) in [
            ("http://127.0.0.1:8080/", "http://127.0.0.1:8080/v1"),
            ("http://[::1]:8080", "http://[::1]:8080/v1"),
            (
                "http://localhost:8080/v1/chat/completions",
                "http://localhost:8080/v1",
            ),
            // A LAN llama.cpp or Ollama box and a bare HTTPS provider both
            // need `/v1`; a path is used verbatim.
            ("http://192.168.1.20:8080", "http://192.168.1.20:8080/v1"),
            ("https://api.example.com", "https://api.example.com/v1"),
            ("https://example.com/proxy", "https://example.com/proxy"),
            ("http://localhost:11434/api", "http://localhost:11434/api"),
        ] {
            assert_eq!(custom_endpoint(input), expected);
        }
    }

    #[test]
    fn local_is_the_default_provider_and_endpoint() {
        let options = AgentConfig::default();
        assert_eq!(options.provider, "local");
        assert!(options.uses_local());
        assert_eq!(endpoint(&options), LOCAL_ENDPOINT);
        assert!(local_models().iter().any(|(id, _)| id == LOCAL_MODEL));
    }

    #[test]
    fn local_endpoint_resolves_default_env_and_explicit_values() {
        // SAFETY: single test in this binary touching these variables.
        unsafe {
            std::env::remove_var("TERMED_LOCAL_ENDPOINT");
            std::env::remove_var("TERMED_ONNX_ENDPOINT");
        }
        let options = AgentConfig {
            provider: "local".into(),
            ..Default::default()
        };
        assert_eq!(local_endpoint(&options), LOCAL_ENDPOINT);
        assert_eq!(endpoint(&options), LOCAL_ENDPOINT);

        let explicit = AgentConfig {
            provider: "local".into(),
            local_endpoint: "http://127.0.0.1:9090".into(),
            ..Default::default()
        };
        assert_eq!(local_endpoint(&explicit), "http://127.0.0.1:9090/v1");

        unsafe {
            std::env::set_var("TERMED_LOCAL_ENDPOINT", "http://localhost:7000/v1");
        }
        assert_eq!(local_endpoint(&options), "http://localhost:7000/v1");
        unsafe {
            std::env::remove_var("TERMED_LOCAL_ENDPOINT");
        }
    }

    #[test]
    fn local_provider_never_sends_credentials() {
        let options = AgentConfig {
            provider: "local".into(),
            api_key_env: "SOME_API_KEY".into(),
            ..Default::default()
        };
        // Even with a key variable named, local inference gets no header.
        assert!(authorization(&options, LOCAL_ENDPOINT).unwrap().is_none());
        assert!(options.uses_local());
        assert!(!options.uses_custom());
    }

    #[test]
    fn custom_provider_uses_its_own_endpoint() {
        let options = AgentConfig {
            provider: "custom".into(),
            endpoint: "http://example.invalid/v1/".into(),
            ..Default::default()
        };
        assert_eq!(endpoint(&options), "http://example.invalid/v1");
        assert!(
            authorization(&options, "http://example.invalid/v1")
                .unwrap()
                .is_none()
        );
    }
}
