use std::collections::{BTreeMap, HashSet};

use oxap_protocol::{
    ToolSourceAttachment, ToolSourceDescriptor, TOOL_SOURCE_MCP, TOOL_SOURCE_PROCESS,
    TOOL_SOURCE_REMOTE,
};

use super::{Bridge, ServerConfig, Session};

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("tool source {source_id:?}: {detail}")]
pub struct AttachmentRefusal {
    pub source_id: String,
    pub field: Option<String>,
    pub detail: &'static str,
}

impl Bridge {
    pub fn from_attachments(
        attachments: &[ToolSourceAttachment],
        allowed_environment: &BTreeMap<String, String>,
        configured_remotes: &[ServerConfig],
    ) -> Result<(Self, Vec<ToolSourceDescriptor>), AttachmentRefusal> {
        let mut bridge = Self::default();
        let mut sources = Vec::with_capacity(attachments.len());
        let mut ids = HashSet::from(["oapx"]);
        for attachment in attachments {
            let refuse = |detail| AttachmentRefusal {
                source_id: attachment.id.clone(),
                field: None,
                detail,
            };
            if attachment.id.is_empty() || attachment.id == "oapx" {
                return Err(refuse("invalid tool source id"));
            }
            if !ids.insert(attachment.id.as_str()) {
                return Err(refuse("duplicate tool source id"));
            }
            if !attachment.protocol.is_empty() && attachment.protocol != TOOL_SOURCE_MCP {
                return Err(refuse("only MCP sources are supported"));
            }
            if attachment.credential_ref.is_some() {
                return Err(refuse(
                    "MCP attachments do not resolve credential references",
                ));
            }
            let mut environment_names = HashSet::new();
            for entry in &attachment.environment {
                let name = entry
                    .split_once('=')
                    .map_or(entry.as_str(), |(name, _)| name);
                if !environment_names.insert(name) {
                    return Err(AttachmentRefusal {
                        field: Some(name.into()),
                        ..refuse("duplicate environment variable name")
                    });
                }
            }
            let server = match attachment.kind.as_str() {
                TOOL_SOURCE_REMOTE => {
                    remote_config(attachment, configured_remotes).map_err(refuse)?
                }
                TOOL_SOURCE_PROCESS => process_config(attachment, allowed_environment)?,
                _ => return Err(refuse("only process and remote MCP sources are supported")),
            };
            bridge.sessions.push(Session::new(server));
            sources.push(attachment.descriptor());
        }
        Ok((bridge, sources))
    }
}

fn remote_config(
    attachment: &ToolSourceAttachment,
    configured_remotes: &[ServerConfig],
) -> Result<ServerConfig, &'static str> {
    let configured = configured_remotes
        .iter()
        .find(|remote| {
            remote.name == attachment.id
                && remote.endpoint.as_deref() == Some(attachment.endpoint.as_str())
        })
        .ok_or("no matching remote tool source is configured")?;
    if !attachment.endpoint.starts_with("http://") && !attachment.endpoint.starts_with("https://") {
        return Err("remote MCP source needs an HTTP endpoint");
    }
    Ok(ServerConfig {
        name: attachment.id.clone(),
        endpoint: configured.endpoint.clone(),
        headers: configured.headers.clone(),
        ..ServerConfig::default()
    })
}

fn process_config(
    attachment: &ToolSourceAttachment,
    allowed_environment: &BTreeMap<String, String>,
) -> Result<ServerConfig, AttachmentRefusal> {
    if attachment.command.is_empty() {
        return Err(AttachmentRefusal {
            source_id: attachment.id.clone(),
            field: Some("command".into()),
            detail: "process tool source needs a command",
        });
    }
    let mut env = BTreeMap::new();
    for entry in &attachment.environment {
        let (name, value) = match entry.split_once('=') {
            Some(pair) => pair,
            None => (
                entry.as_str(),
                allowed_environment
                    .get(entry)
                    .map(String::as_str)
                    .ok_or_else(|| AttachmentRefusal {
                        source_id: attachment.id.clone(),
                        field: Some(entry.clone()),
                        detail: "environment variable is not allowed",
                    })?,
            ),
        };
        env.insert(name.to_owned(), value.to_owned());
    }
    Ok(ServerConfig {
        name: attachment.id.clone(),
        command: attachment.command.clone(),
        args: attachment.args.clone(),
        env: env.into_iter().collect(),
        ..ServerConfig::default()
    })
}
