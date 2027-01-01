//! Agent Card, discovery, and roster integration.
#[allow(unused_imports)]
use super::*;

// ---------------------------------------------------------------------
// Agent Card + discovery
// ---------------------------------------------------------------------
/// One advertised skill on an Agent Card.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentSkill {
    pub id: String,
    pub name: String,
    pub description: String,
    pub tags: Vec<String>,
    pub examples: Vec<String>,
    pub input_modes: Vec<String>,
    pub output_modes: Vec<String>,
}
impl AgentSkill {
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        description: impl Into<String>,
    ) -> Self {
        AgentSkill {
            id: id.into(),
            name: name.into(),
            description: description.into(),
            ..AgentSkill::default()
        }
    }
    pub fn with_tags(mut self, tags: Vec<String>) -> Self {
        self.tags = tags;
        self
    }
    pub(super) fn from_json(value: &Value) -> Option<AgentSkill> {
        let obj = value.as_object()?;
        Some(AgentSkill {
            id: str_field(obj, "id")?.to_string(),
            name: str_field(obj, "name").unwrap_or_default().to_string(),
            description: str_field(obj, "description")
                .unwrap_or_default()
                .to_string(),
            tags: str_vec(obj, "tags"),
            examples: str_vec(obj, "examples"),
            input_modes: str_vec(obj, "inputModes"),
            output_modes: str_vec(obj, "outputModes"),
        })
    }
    pub(super) fn to_json(&self) -> Value {
        json!({
            "id": self.id, "name": self.name, "description": self.description,
            "tags": self.tags, "examples": self.examples,
            "inputModes": self.input_modes, "outputModes": self.output_modes,
        })
    }
}
/// Card capabilities block.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AgentCapabilities {
    pub streaming: bool,
    pub push_notifications: bool,
    pub state_transition_history: bool,
}
/// One declared security scheme, kept generic: enough to know what
/// credential to attach, without pretending to run OAuth flows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AuthScheme {
    pub name: String,
    pub kind: String,
    pub scheme: String,
    pub bearer_format: String,
    pub description: String,
}
impl AuthScheme {
    pub fn is_bearer(&self) -> bool {
        self.kind.eq_ignore_ascii_case("http") && self.scheme.eq_ignore_ascii_case("bearer")
    }
    pub fn is_api_key(&self) -> bool {
        self.kind.eq_ignore_ascii_case("apiKey")
    }
}
/// An A2A Agent Card: identity, endpoint, capabilities, skills, auth.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentCard {
    pub name: String,
    pub description: String,
    pub url: String,
    pub version: String,
    pub protocol_version: String,
    pub provider_organization: String,
    pub documentation_url: String,
    pub capabilities: AgentCapabilities,
    pub default_input_modes: Vec<String>,
    pub default_output_modes: Vec<String>,
    pub skills: Vec<AgentSkill>,
    pub auth_schemes: Vec<AuthScheme>,
    pub supports_authenticated_extended_card: bool,
}
impl AgentCard {
    /// Tolerant parse: unknown fields ignored, missing optional
    /// fields defaulted; name + endpoint are mandatory. Accepts
    /// both the classic `url` and `supportedInterfaces[0].url`.
    pub fn from_json(value: &Value) -> Result<AgentCard, A2aError> {
        let obj = value
            .as_object()
            .ok_or_else(|| A2aError::Protocol("agent card is not a JSON object".into()))?;
        let name = str_field(obj, "name")
            .unwrap_or_default()
            .trim()
            .to_string();
        if name.is_empty() {
            return Err(A2aError::Protocol("agent card has no name".into()));
        }
        let mut url = str_field(obj, "url").unwrap_or_default().trim().to_string();
        if url.is_empty() {
            if let Some(interfaces) = obj.get("supportedInterfaces").and_then(Value::as_array) {
                for interface in interfaces {
                    if let Some(found) = interface.get("url").and_then(Value::as_str) {
                        url = found.trim().to_string();
                        break;
                    }
                }
            }
        }
        if url.is_empty() {
            return Err(A2aError::Protocol(format!(
                "agent card {name:?} has no endpoint url"
            )));
        }
        let caps = obj.get("capabilities").and_then(Value::as_object);
        let capabilities = AgentCapabilities {
            streaming: caps.map(|c| bool_field(c, "streaming")).unwrap_or(false),
            push_notifications: caps
                .map(|c| bool_field(c, "pushNotifications"))
                .unwrap_or(false),
            state_transition_history: caps
                .map(|c| bool_field(c, "stateTransitionHistory"))
                .unwrap_or(false),
        };
        let skills = obj
            .get("skills")
            .and_then(Value::as_array)
            .map(|items| items.iter().filter_map(AgentSkill::from_json).collect())
            .unwrap_or_default();
        let mut auth_schemes = Vec::new();
        if let Some(schemes) = obj.get("securitySchemes").and_then(Value::as_object) {
            for (scheme_name, scheme_value) in schemes {
                if let Some(scheme_obj) = scheme_value.as_object() {
                    auth_schemes.push(AuthScheme {
                        name: scheme_name.clone(),
                        kind: str_field(scheme_obj, "type")
                            .unwrap_or_default()
                            .to_string(),
                        scheme: str_field(scheme_obj, "scheme")
                            .unwrap_or_default()
                            .to_string(),
                        bearer_format: str_field(scheme_obj, "bearerFormat")
                            .unwrap_or_default()
                            .to_string(),
                        description: str_field(scheme_obj, "description")
                            .unwrap_or_default()
                            .to_string(),
                    });
                }
            }
        }
        auth_schemes.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(AgentCard {
            name,
            description: str_field(obj, "description")
                .unwrap_or_default()
                .to_string(),
            url,
            version: str_field(obj, "version").unwrap_or_default().to_string(),
            protocol_version: str_field(obj, "protocolVersion")
                .unwrap_or_default()
                .to_string(),
            provider_organization: obj
                .get("provider")
                .and_then(|p| p.get("organization"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            documentation_url: str_field(obj, "documentationUrl")
                .unwrap_or_default()
                .to_string(),
            capabilities,
            default_input_modes: str_vec(obj, "defaultInputModes"),
            default_output_modes: str_vec(obj, "defaultOutputModes"),
            skills,
            auth_schemes,
            supports_authenticated_extended_card: bool_field(
                obj,
                "supportsAuthenticatedExtendedCard",
            ),
        })
    }
    pub fn from_json_text(text: &str) -> Result<AgentCard, A2aError> {
        let value: Value = serde_json::from_str(text)
            .map_err(|e| A2aError::Protocol(format!("agent card is not valid JSON: {e}")))?;
        AgentCard::from_json(&value)
    }
    pub fn to_json(&self) -> Value {
        let mut schemes = Map::new();
        for scheme in &self.auth_schemes {
            schemes.insert(
                scheme.name.clone(),
                json!({
                    "type": scheme.kind, "scheme": scheme.scheme,
                    "bearerFormat": scheme.bearer_format,
                    "description": scheme.description,
                }),
            );
        }
        json!({
            "name": self.name,
            "description": self.description,
            "url": self.url,
            "version": self.version,
            "protocolVersion": self.protocol_version,
            "provider": { "organization": self.provider_organization },
            "documentationUrl": self.documentation_url,
            "capabilities": {
                "streaming": self.capabilities.streaming,
                "pushNotifications": self.capabilities.push_notifications,
                "stateTransitionHistory": self.capabilities.state_transition_history,
            },
            "defaultInputModes": self.default_input_modes,
            "defaultOutputModes": self.default_output_modes,
            "skills": self.skills.iter().map(AgentSkill::to_json).collect::<Vec<_>>(),
            "securitySchemes": Value::Object(schemes),
            "supportsAuthenticatedExtendedCard": self.supports_authenticated_extended_card,
        })
    }
    pub fn skill_ids(&self) -> Vec<String> {
        self.skills.iter().map(|s| s.id.clone()).collect()
    }
    /// All capability tags across skills, deduplicated, sorted.
    pub fn capability_tags(&self) -> Vec<String> {
        let mut tags: Vec<String> = Vec::new();
        for skill in &self.skills {
            for tag in &skill.tags {
                if !tags.iter().any(|t| t.eq_ignore_ascii_case(tag)) {
                    tags.push(tag.clone());
                }
            }
        }
        tags.sort();
        tags
    }
    pub fn has_skill(&self, skill: &str) -> bool {
        self.skills.iter().any(|s| {
            s.id.eq_ignore_ascii_case(skill) || s.tags.iter().any(|t| t.eq_ignore_ascii_case(skill))
        })
    }
    pub fn requires_auth(&self) -> bool {
        !self.auth_schemes.is_empty()
    }
    /// Protocol compatibility: same major version. An undeclared
    /// version is tolerated (early peers omitted it); a different
    /// major is a hard schema mismatch, never a silent downgrade.
    pub fn check_compatible(&self) -> Result<(), A2aError> {
        if self.protocol_version.trim().is_empty() {
            return Ok(());
        }
        let major = |version: &str| {
            version
                .trim()
                .trim_start_matches('v')
                .split('.')
                .next()
                .unwrap_or("")
                .to_string()
        };
        if major(&self.protocol_version) == major(PROTOCOL_VERSION) {
            Ok(())
        } else {
            Err(A2aError::SchemaVersionMismatch {
                expected: PROTOCOL_VERSION.to_string(),
                found: self.protocol_version.clone(),
            })
        }
    }
    /// Stable roster id derived from endpoint + name.
    pub fn roster_id(&self) -> String {
        let slug: String = self
            .name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '-'
                }
            })
            .collect();
        let slug = slug.trim_matches('-');
        format!(
            "a2a-{}-{:08x}",
            if slug.is_empty() { "agent" } else { slug },
            fnv1a64(self.url.as_bytes()) as u32
        )
    }
    pub fn summary_line(&self) -> String {
        format!(
            "{} v{} (protocol {}) at {} skills=[{}] streaming={} auth={}",
            self.name,
            if self.version.is_empty() {
                "?"
            } else {
                &self.version
            },
            if self.protocol_version.is_empty() {
                "undeclared"
            } else {
                &self.protocol_version
            },
            self.url,
            self.skill_ids().join(","),
            self.capabilities.streaming,
            if self.requires_auth() {
                "required"
            } else {
                "none"
            },
        )
    }
}
/// Discovery URL for a base (origin or full card URL both accepted).
pub fn discovery_url(base_url: &str) -> String {
    let base = base_url.trim().trim_end_matches('/');
    if base.ends_with(AGENT_CARD_PATH) || base.ends_with(LEGACY_AGENT_CARD_PATH) {
        base.to_string()
    } else {
        format!("{base}{AGENT_CARD_PATH}")
    }
}
/// term-ed's own Agent Card for `endpoint`, advertising the editor
/// agent skills both surfaces actually provide.
pub fn term_ed_agent_card(endpoint: &str, version: &str) -> AgentCard {
    let skill = |id: &str, name: &str, description: &str, tags: &[&str]| {
        let mut skill = AgentSkill::new(id, name, description)
            .with_tags(tags.iter().map(|t| t.to_string()).collect());
        skill.input_modes = vec!["text/plain".into(), "application/json".into()];
        skill.output_modes = vec!["text/plain".into(), "application/json".into()];
        skill
    };
    AgentCard {
        name: "term-ed".to_string(),
        description: "Ultra-modern terminal/desktop editor agent: code editing, review, \
                      testing and research under explicit delegation contracts."
            .to_string(),
        url: endpoint.trim().trim_end_matches('/').to_string(),
        version: version.to_string(),
        protocol_version: PROTOCOL_VERSION.to_string(),
        provider_organization: "term-ed".to_string(),
        documentation_url: String::new(),
        capabilities: AgentCapabilities {
            streaming: true,
            push_notifications: false,
            state_transition_history: true,
        },
        default_input_modes: vec!["text/plain".into(), "application/json".into()],
        default_output_modes: vec!["text/plain".into(), "application/json".into()],
        skills: vec![
            skill(
                "code-edit",
                "Code editing",
                "Edit and refactor code inside an agreed scope",
                &["code", "edit", "refactor"],
            ),
            skill(
                "code-review",
                "Code review",
                "Adversarial review of a diff with severity findings",
                &["code", "review", "verify"],
            ),
            skill(
                "test-verify",
                "Test and verify",
                "Run builds/tests and report evidence",
                &["test", "verify", "build"],
            ),
            skill(
                "research",
                "Research",
                "Search and summarize code and docs",
                &["search", "read", "summarize"],
            ),
            skill(
                "delegate",
                "Delegation",
                "Accept contracted subtasks and subdelegate within depth/budget limits",
                &["delegate", "coordinate"],
            ),
        ],
        auth_schemes: Vec::new(),
        supports_authenticated_extended_card: false,
    }
}

// ---------------------------------------------------------------------
// Roster integration
// ---------------------------------------------------------------------
/// Mirror a discovered card into the external roster (capability
/// tags + skill ids for routing) and the delegation roster.
/// Returns the roster agent id.
pub fn register_card(
    card: &AgentCard,
    external: &mut ExternalRoster,
    roster: &mut Roster,
    parent: Option<&str>,
    latency_ms: Option<u64>,
    now_unix: i64,
) -> Result<String, A2aError> {
    card.check_compatible()?;
    let agent_id = card.roster_id();
    let mut entry = ExternalAgentEntry::new(agent_id.clone(), card.name.clone(), card.url.clone())
        .with_role(AgentRole::Researcher)
        .with_tags(card.capability_tags())
        .with_skills(card.skill_ids());
    entry.protocol_version = card.protocol_version.clone();
    external
        .upsert(entry)
        .map_err(|e| A2aError::Protocol(e.to_string()))?;
    if let Some(stored) = external.get_mut(&agent_id) {
        stored.record_probe(true, latency_ms, now_unix);
    }
    external
        .sync_into_roster(roster, parent)
        .map_err(|e| A2aError::Protocol(e.to_string()))?;
    Ok(agent_id)
}
/// Route a skill to the best external agent (health, then latency).
pub fn route_by_skill<'a>(
    external: &'a ExternalRoster,
    skill: &str,
) -> Option<&'a ExternalAgentEntry> {
    external.route(skill)
}
/// Discover a peer over HTTP and register it in both rosters in one
/// call; the surface-facing entry point for "add A2A agent by URL".
pub fn discover_and_register(
    base_url: &str,
    bearer_token: Option<&str>,
    external: &mut ExternalRoster,
    roster: &mut Roster,
    parent: Option<&str>,
    now_unix: i64,
) -> Result<(AgentCard, String), A2aError> {
    let mut client = A2aClient::new_http(base_url);
    if let Some(token) = bearer_token {
        client = client.with_bearer_token(token);
    }
    let card = client.discover()?;
    let agent_id = register_card(&card, external, roster, parent, None, now_unix)?;
    Ok((card, agent_id))
}

#[cfg(test)]
mod tests {
    use super::super::*;

    #[test]
    fn card_parse_generate_discovery_and_compat() {
        let card = AgentCard::from_json_text(&peer_card_json("0.3.0")).expect("card");
        assert_eq!(card.name, "Review Bot");
        assert!(card.capabilities.streaming && card.requires_auth());
        assert!(card.auth_schemes[0].is_bearer());
        assert!(card.has_skill("CODE-REVIEW") && card.has_skill("review"));
        assert_eq!(
            card.capability_tags(),
            vec!["code".to_string(), "review".to_string()]
        );
        card.check_compatible().expect("compatible");
        let future = AgentCard::from_json_text(&peer_card_json("2.0.0")).expect("future card");
        assert!(matches!(
            future.check_compatible(),
            Err(A2aError::SchemaVersionMismatch { .. })
        ));
        assert!(AgentCard::from_json_text("{}").is_err());
        assert!(AgentCard::from_json_text("not json").is_err());
        assert_eq!(
            discovery_url("https://x.example/"),
            "https://x.example/.well-known/agent-card.json"
        );
        assert_eq!(
            discovery_url("https://x.example/.well-known/agent-card.json"),
            "https://x.example/.well-known/agent-card.json"
        );
        let own = term_ed_agent_card("https://me.example/a2a/", "0.1.0");
        assert_eq!(own.url, "https://me.example/a2a");
        assert!(own.has_skill("code-edit") && own.capabilities.streaming);
        let round_tripped = AgentCard::from_json(&own.to_json()).expect("round-trip");
        assert_eq!(round_tripped.skill_ids(), own.skill_ids());
        assert!(own.summary_line().contains("term-ed"));
    }

    #[test]
    fn roster_registration_and_skill_routing() {
        let card = AgentCard::from_json_text(&peer_card_json("0.3.0")).expect("card");
        let mut external = ExternalRoster::new();
        let mut roster = Roster::new();
        roster
            .add(super::super::agent_roster::AgentNode::new(
                "root",
                "Root",
                AgentRole::Root,
            ))
            .expect("root");
        let agent_id = register_card(
            &card,
            &mut external,
            &mut roster,
            Some("root"),
            Some(120),
            1_000,
        )
        .expect("register");
        assert!(agent_id.starts_with("a2a-review-bot-"));
        assert!(roster.contains(&agent_id));
        let routed = route_by_skill(&external, "code-review").expect("route");
        assert_eq!(routed.agent_id, agent_id);
        assert_eq!(routed.latency_ms, Some(120));
        assert!(route_by_skill(&external, "vision").is_none());
        let node = roster.get(&agent_id).expect("node");
        assert_eq!(node.parent.as_deref(), Some("root"));
        assert!(node.permissions.contains(&"review".to_string()));
    }
}
