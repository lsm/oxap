use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use oxap_adapter::{Error, SkillCatalog};
use oxap_protocol::{
    MessageSubmitRequest, SkillDescriptor, SkillsListRequest, SkillsListResponse,
    FEATURE_SKILL_SELECTION,
};
use serde::Deserialize;
use serde_json::{json, value::to_raw_value, Value};

use crate::client::Client;
use crate::selection::query;
use crate::session::{hold, Shared};

pub(crate) const REASON: &str = "Reattaches the thread with skill filters. Earlier skill instructions stay in history. A first run's choice must ride the open message.";

pub(crate) fn choice(request: &MessageSubmitRequest) -> Result<Vec<String>, Error> {
    let Some(choice) = &request.skill_choice else {
        return Ok(Vec::new());
    };
    if !request.allows_degraded(FEATURE_SKILL_SELECTION) {
        return Err(Error::DegradedControl(FEATURE_SKILL_SELECTION.into()));
    }
    let mut names = choice.disallowed.clone();
    names.sort_unstable();
    names.dedup();
    Ok(names)
}

pub(crate) fn add_config(
    client: &dyn Client,
    cwd: &str,
    config: &mut BTreeMap<String, Value>,
    excluded: &[String],
) -> Result<(), Error> {
    if excluded.is_empty() {
        return Ok(());
    }
    let params = if cwd.is_empty() {
        json!({})
    } else {
        json!({"cwd": cwd})
    };
    let base = query(client, "config/read", params)?;
    if !base["config"].is_object() {
        return Err(Error::Harness(
            "Codex could not read the base skill filters".into(),
        ));
    }
    let mut entries = base["config"]["skills"]["config"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    entries.retain(|entry| {
        entry["name"]
            .as_str()
            .is_none_or(|name| !excluded.iter().any(|skill| skill == name))
    });
    entries.extend(
        excluded
            .iter()
            .map(|name| json!({"name": name, "enabled": false})),
    );
    config.insert("skills".into(), json!({"config": entries}));
    Ok(())
}

#[derive(Deserialize)]
struct NativeSkills {
    data: Vec<NativeDirectory>,
}

#[derive(Deserialize)]
struct NativeDirectory {
    skills: Vec<SkillDescriptor>,
    #[serde(default)]
    errors: Vec<Value>,
}

impl Shared {
    pub(crate) fn skills(&self, request: SkillsListRequest) -> Result<SkillCatalog, Error> {
        let _listing = hold(&self.listing);
        if self.state()?.session_id != request.session_id {
            return Err(Error::RunNotFound);
        }
        let cwd = if self.route.skill_directory.is_empty() {
            std::env::current_dir()
                .map_err(Error::harness)?
                .to_string_lossy()
                .into_owned()
        } else {
            self.route.skill_directory.clone()
        };
        let unavailable = || Error::Harness("Codex could not list the session's skills".into());
        let params = to_raw_value(&json!({"cwds": [cwd]})).map_err(|_| unavailable())?;
        let reply = self
            .client
            .call_query(
                "skills/list",
                params,
                Instant::now() + Duration::from_secs(5),
            )
            .map_err(|_| unavailable())?;
        let native: NativeSkills = serde_json::from_str(reply.get()).map_err(|_| unavailable())?;
        let [directory] =
            <[NativeDirectory; 1]>::try_from(native.data).map_err(|_| unavailable())?;
        if !directory.errors.is_empty() {
            return Err(unavailable());
        }
        let inner = self.lock();
        if inner.closed {
            return Err(Error::SessionClosed);
        }
        let excluded = inner
            .active
            .as_ref()
            .and_then(|id| inner.runs.get(id))
            .filter(|run| run.started && !run.terminal)
            .map_or(&[][..], |run| run.blocked_skills.as_slice());
        let mut unique = BTreeMap::<String, SkillDescriptor>::new();
        for mut skill in directory.skills {
            if skill.name.is_empty() {
                return Err(Error::Harness("Codex listed an unnamed skill".into()));
            }
            skill.enabled &= !excluded.contains(&skill.name);
            unique
                .entry(skill.name.clone())
                .and_modify(|current| current.enabled |= skill.enabled)
                .or_insert(skill);
        }
        Ok(SkillCatalog {
            revision: self.route.revision.clone(),
            skills: SkillsListResponse {
                session_id: request.session_id,
                skills: unique.into_values().collect(),
            },
        })
    }
}
