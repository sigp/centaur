mod error;
mod fragment;
mod model;
mod source;

pub use error::{IronProxyConfigError, Result};
pub use fragment::{
    InfraHeaderGrantConfig, LlmGatewayConfig, LlmGatewayProviderConfig, bedrock_enabled,
    bedrock_region, bedrock_sandbox_env, custom_provider_auth_fragments, harness_auth_fragment,
    infra_fragment, infra_header_grant_fragments, llm_gateway_auth_fragments, load_fragment_str,
    parse_infra_header_grants, parse_llm_gateway_config, pg_sandbox_dsns, placeholder_env,
};
pub use model::{
    PgDsnSetting, PgDsnSettingValueFrom, PostgresClient, PostgresListener, PostgresUpstream,
    ProxyFragment, SandboxEnv, Secret, SecretReplace, Transform, TransformConfig, pg_foreign_id,
    pg_sandbox_env_var,
};
pub use source::{SourceKind, SourcePolicy};

#[cfg(test)]
mod tests;
