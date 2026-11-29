use std::path::PathBuf;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum IronProxyConfigError {
    #[error("failed to parse iron-proxy fragment {path}: {source}")]
    ParseFragment {
        path: PathBuf,
        source: serde_yaml::Error,
    },
    #[error("failed to parse CODEX_CUSTOM_PROVIDERS: {source}")]
    ParseCustomProviders { source: serde_json::Error },
    #[error("invalid custom Codex provider {provider:?}: {reason}")]
    InvalidCustomProvider {
        provider: String,
        reason: &'static str,
    },
    #[error("invalid OPENAI_BASE_URL {value:?}: {reason}")]
    InvalidOpenAiBaseUrl { value: String, reason: String },
    #[error("failed to parse CENTAUR_LLM_GATEWAY_CONFIG: {source}")]
    ParseLlmGatewayConfig { source: serde_json::Error },
    #[error("invalid CENTAUR_LLM_GATEWAY_CONFIG: {reason}")]
    InvalidLlmGatewayConfig { reason: &'static str },
    #[error("failed to parse CENTAUR_INFRA_HEADER_GRANTS: {source}")]
    ParseInfraHeaderGrants { source: serde_json::Error },
    #[error("invalid CENTAUR_INFRA_HEADER_GRANTS entry {id:?}: {reason}")]
    InvalidInfraHeaderGrant { id: String, reason: &'static str },
}

pub type Result<T> = std::result::Result<T, IronProxyConfigError>;
