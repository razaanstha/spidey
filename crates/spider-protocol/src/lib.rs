#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

pub const PROTOCOL_VERSION: &str = "spider.v31";
pub const MAX_MESSAGE_BYTES: usize = 1_048_576;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LinkTarget {
    pub raw_target: String,
    pub normalized_url: String,
    pub fragment: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ResourceTarget {
    pub raw_target: String,
    pub normalized_url: String,
    pub fragment: Option<String>,
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RedirectHop {
    pub hop: u8,
    pub from_url: String,
    pub to_url: String,
    pub status: u16,
    #[serde(default)]
    pub headers: Vec<(String, String)>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CommandEnvelope {
    pub version: String,
    pub request_id: String,
    pub command: String,
    pub payload: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EventEnvelope {
    pub version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    pub event: String,
    pub payload: Value,
}

#[derive(Debug, Error, PartialEq)]
pub enum ProtocolError {
    #[error("message exceeds {MAX_MESSAGE_BYTES} byte limit")]
    MessageTooLarge,
    #[error("unsupported protocol version: {0}")]
    Version(String),
    #[error("invalid protocol JSON: {0}")]
    Json(String),
}

impl CommandEnvelope {
    pub fn parse(line: &str) -> Result<Self, ProtocolError> {
        if line.len() > MAX_MESSAGE_BYTES {
            return Err(ProtocolError::MessageTooLarge);
        }
        let message: Self =
            serde_json::from_str(line).map_err(|error| ProtocolError::Json(error.to_string()))?;
        if message.version != PROTOCOL_VERSION {
            return Err(ProtocolError::Version(message.version));
        }
        Ok(message)
    }
}

pub fn event(
    request_id: Option<String>,
    event: impl Into<String>,
    payload: Value,
) -> EventEnvelope {
    EventEnvelope {
        version: PROTOCOL_VERSION.to_owned(),
        request_id,
        event: event.into(),
        payload,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn accepts_versioned_command() {
        let command = CommandEnvelope::parse(r#"{"version":"spider.v31","requestId":"1","command":"url.normalize","payload":{"url":"https://example.com"}}"#).unwrap();
        assert_eq!(command.command, "url.normalize");
    }

    #[test]
    fn rejects_version_mismatch() {
        let error = CommandEnvelope::parse(
            r#"{"version":"spider.v0","requestId":"1","command":"x","payload":{}}"#,
        )
        .unwrap_err();
        assert_eq!(error, ProtocolError::Version("spider.v0".to_owned()));
    }

    #[test]
    fn serializes_event() {
        assert_eq!(
            event(Some("1".into()), "runtime.ready", json!({})).version,
            PROTOCOL_VERSION
        );
    }
}
