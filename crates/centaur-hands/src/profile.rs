//! Operator-defined, on-demand Hands. The client can only select a name.
use centaur_sandbox_core::ResourceRequirements;
use serde::Deserialize;
use std::collections::BTreeMap;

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
}

pub type Profiles = BTreeMap<String, HandProfile>;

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
            || p.max_starts_per_day < 1
            || !(60..=604800).contains(&p.max_seconds)
            || ["cpu", "memory"].iter().any(|k| {
                !p.resources.requests.contains_key(*k) || !p.resources.limits.contains_key(*k)
            })
        {
            return Err(format!(
                "invalid role, image, resources or budget for hand profile {name}"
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
