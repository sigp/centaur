//! Operator-defined, on-demand Hands. The client can only select a name.
use centaur_sandbox_core::ResourceRequirements;
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DockerSidecarProfile {
    pub image: String,
    pub resources: ResourceRequirements,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HandProfile {
    pub role: String,
    pub workload_type: String,
    pub image: String,
    pub resources: ResourceRequirements,
    pub max_concurrent: i32,
    pub max_starts_per_day: i32,
    pub max_seconds: i32,
    #[serde(default)]
    pub docker: Option<DockerSidecarProfile>,
    /// Optional per-profile egress restriction: when `Some(false)`, the Hand
    /// pod is labeled `centaur.ai/hand-egress=offline` so chart NetworkPolicies
    /// deny direct public internet egress even when deployment hands allow it.
    #[serde(default)]
    pub allow_public_egress: Option<bool>,
}

pub type Profiles = BTreeMap<String, HandProfile>;

fn has_cpu_and_memory(resources: &ResourceRequirements) -> bool {
    ["cpu", "memory"]
        .iter()
        .all(|k| resources.requests.contains_key(*k) && resources.limits.contains_key(*k))
}

pub fn parse_profiles(raw: &str) -> Result<Profiles, String> {
    let profiles: Profiles = serde_json::from_str(raw).map_err(|e| e.to_string())?;
    for (name, p) in &profiles {
        for value in [name, &p.workload_type] {
            if value.is_empty()
                || value.len() > 63
                || value.starts_with('-')
                || value.ends_with('-')
                || !value
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            {
                return Err("invalid hand profile or workload label".into());
            }
        }
        if p.role.trim().is_empty()
            || p.image.trim().is_empty()
            || p.max_concurrent < 1
            || p.max_starts_per_day < 0
            || !(60..=604800).contains(&p.max_seconds)
            || !has_cpu_and_memory(&p.resources)
        {
            return Err(format!(
                "invalid role, image, resources or budget for hand profile {name}"
            ));
        }
        if let Some(docker) = &p.docker
            && (docker.image.trim().is_empty() || !has_cpu_and_memory(&docker.resources))
        {
            return Err(format!(
                "invalid docker sidecar image or resources for hand profile {name}"
            ));
        }
    }
    Ok(profiles)
}

#[cfg(test)]
pub(crate) fn example() -> HandProfile {
    parse_profiles(r#"{"perf":{"role":"builder","image":"registry.k8s.io/pause:3.10","workloadType":"hand-performance",
    "resources":{"requests":{"cpu":"50m","memory":"32Mi"},"limits":{"cpu":"50m","memory":"32Mi"}},
    "maxConcurrent":1,"maxStartsPerDay":1,"maxSeconds":600}}"#).unwrap().remove("perf").unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_optional_docker_sidecar_and_rejects_incomplete_config() {
        let ok = parse_profiles(
            r#"{"dind":{"role":"runner","image":"registry.k8s.io/pause:3.10","workloadType":"hand-performance",
            "resources":{"requests":{"cpu":"2","memory":"4Gi"},"limits":{"cpu":"4","memory":"8Gi"}},
            "docker":{"image":"docker:28-dind","resources":{"requests":{"cpu":"2","memory":"4Gi"},"limits":{"cpu":"4","memory":"8Gi"}}},
            "maxConcurrent":1,"maxStartsPerDay":2,"maxSeconds":3600}}"#,
        )
        .unwrap();
        let docker = ok["dind"].docker.as_ref().unwrap();
        assert_eq!(docker.image, "docker:28-dind");

        let bad_image = parse_profiles(
            r#"{"dind":{"role":"runner","image":"registry.k8s.io/pause:3.10","workloadType":"hand-performance",
            "resources":{"requests":{"cpu":"2","memory":"4Gi"},"limits":{"cpu":"4","memory":"8Gi"}},
            "docker":{"image":" ","resources":{"requests":{"cpu":"2","memory":"4Gi"},"limits":{"cpu":"4","memory":"8Gi"}}},
            "maxConcurrent":1,"maxStartsPerDay":2,"maxSeconds":3600}}"#,
        );
        assert!(bad_image.is_err());

        let bad_resources = parse_profiles(
            r#"{"dind":{"role":"runner","image":"registry.k8s.io/pause:3.10","workloadType":"hand-performance",
            "resources":{"requests":{"cpu":"2","memory":"4Gi"},"limits":{"cpu":"4","memory":"8Gi"}},
            "docker":{"image":"docker:28-dind","resources":{"requests":{"cpu":"2"},"limits":{"cpu":"4","memory":"8Gi"}}},
            "maxConcurrent":1,"maxStartsPerDay":2,"maxSeconds":3600}}"#,
        );
        assert!(bad_resources.is_err());
    }

    #[test]
    fn parses_optional_allow_public_egress() {
        let parsed = parse_profiles(
            r#"{"offline":{"role":"runner","image":"registry.k8s.io/pause:3.10","workloadType":"agents",
            "resources":{"requests":{"cpu":"1","memory":"2Gi"},"limits":{"cpu":"4","memory":"8Gi"}},
            "allowPublicEgress":false,"maxConcurrent":4,"maxStartsPerDay":20,"maxSeconds":3600},
            "default":{"role":"runner","image":"registry.k8s.io/pause:3.10","workloadType":"agents",
            "resources":{"requests":{"cpu":"1","memory":"2Gi"},"limits":{"cpu":"4","memory":"8Gi"}},
            "maxConcurrent":4,"maxStartsPerDay":20,"maxSeconds":3600}}"#,
        )
        .unwrap();
        assert_eq!(parsed["offline"].allow_public_egress, Some(false));
        assert_eq!(parsed["default"].allow_public_egress, None);
    }

    #[test]
    fn allows_zero_max_starts_per_day_for_unlimited_and_rejects_negative() {
        let unlimited = parse_profiles(
            r#"{"perf":{"role":"runner","image":"registry.k8s.io/pause:3.10","workloadType":"hand-performance",
            "resources":{"requests":{"cpu":"1","memory":"2Gi"},"limits":{"cpu":"4","memory":"8Gi"}},
            "maxConcurrent":1,"maxStartsPerDay":0,"maxSeconds":3600}}"#,
        )
        .unwrap();
        assert_eq!(unlimited["perf"].max_starts_per_day, 0);

        let negative = parse_profiles(
            r#"{"perf":{"role":"runner","image":"registry.k8s.io/pause:3.10","workloadType":"hand-performance",
            "resources":{"requests":{"cpu":"1","memory":"2Gi"},"limits":{"cpu":"4","memory":"8Gi"}},
            "maxConcurrent":1,"maxStartsPerDay":-1,"maxSeconds":3600}}"#,
        );
        assert!(negative.is_err());
    }
}
