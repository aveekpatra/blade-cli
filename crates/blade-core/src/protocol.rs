//! Messages on the engine socket: JSON objects, one per line.
//! See docs/spec/08-protocol.md.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::model::Author;

/// Bumped when a message changes shape. Client and engine must agree.
pub const PROTOCOL: u32 = 1;

/// First line a client sends: `{"hello": {...}}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientHello {
    pub hello: ClientInfo,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientInfo {
    /// `cli` or `app`.
    pub client: String,
    pub version: String,
    pub protocol: u32,
}

/// The engine's answer to hello.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineHello {
    pub hello: EngineInfo,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineInfo {
    pub engine: String,
    pub protocol: u32,
    pub pid: u32,
    /// When the engine's binary was built, as its file time in Unix
    /// seconds. A client of the same version with a later binary replaces
    /// the engine, so a rebuilt CLI never talks to a stale engine.
    #[serde(default)]
    pub built: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub id: u64,
    /// The CLI command name, like `delete`.
    pub cmd: String,
    /// Can be left out when one project is open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    pub by: Author,
    /// The agent's name from `--as` or BLADE_AGENT.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub op_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub if_rev: Option<u64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dry_run: bool,
    /// The command's arguments by name. Times stay strings.
    #[serde(default)]
    pub args: Value,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Response {
    pub id: u64,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorBody>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorBody {
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

impl Response {
    pub fn ok(id: u64, result: Value) -> Response {
        Response {
            id,
            ok: true,
            result: Some(result),
            error: None,
        }
    }

    pub fn error(
        id: u64,
        code: &str,
        message: impl Into<String>,
        hint: Option<String>,
    ) -> Response {
        let error = ErrorBody {
            code: code.into(),
            message: message.into(),
            hint,
        };
        Response {
            id,
            ok: false,
            result: None,
            error: Some(error),
        }
    }
}

impl From<(u64, crate::Error)> for Response {
    fn from((id, error): (u64, crate::Error)) -> Response {
        Response::error(id, error.code(), error.to_string(), None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_matches_the_spec() {
        let line = r#"{"id": 7, "cmd": "delete", "project": "trip", "by": "agent", "agent": "claude", "op_id": "9f2c41d7", "if_rev": 14, "dry_run": false,
            "args": {"ranges": ["0:10..0:12", "m1"]}}"#;
        let request: Request = serde_json::from_str(line).unwrap();
        assert_eq!(request.cmd, "delete");
        assert_eq!(request.by, Author::Agent);
        assert_eq!(request.agent.as_deref(), Some("claude"));
        assert_eq!(request.if_rev, Some(14));
        assert_eq!(request.args["ranges"][1], "m1");
    }

    #[test]
    fn responses_drop_empty_fields() {
        let ok = serde_json::to_string(&Response::ok(1, serde_json::json!({"rev": 2}))).unwrap();
        assert_eq!(ok, r#"{"id":1,"ok":true,"result":{"rev":2}}"#);
        let err = Response::error(2, "rev_conflict", "project is at rev 16, not 14", None);
        assert_eq!(
            serde_json::to_string(&err).unwrap(),
            r#"{"id":2,"ok":false,"error":{"code":"rev_conflict","message":"project is at rev 16, not 14"}}"#
        );
    }
}
