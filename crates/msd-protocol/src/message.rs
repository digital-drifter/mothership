//! JSON messages carried in type-0 frames.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub id: u64,
    #[serde(flatten)]
    pub op: Op,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    Hello {
        protocol: u32,
        client: String,
    },
    Create(CreateParams),
    List,
    SetLabels {
        name: String,
        labels: BTreeMap<String, String>,
    },
    Respawn {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        argv: Option<Vec<String>>,
    },
    Interrupt {
        name: String,
    },
    Resize {
        name: String,
        cols: u16,
        rows: u16,
    },
    Kill {
        name: String,
    },
    Terminate {
        name: String,
    },
    Attach {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cols: Option<u16>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rows: Option<u16>,
    },
    Detach {
        name: String,
    },
    Capture {
        name: String,
        #[serde(default)]
        history: bool,
    },
    Subscribe,
    Shutdown,
}

impl Op {
    /// The `op` value of every request this version understands.
    pub const NAMES: &'static [&'static str] = &[
        "hello",
        "create",
        "list",
        "set_labels",
        "respawn",
        "interrupt",
        "resize",
        "kill",
        "terminate",
        "attach",
        "detach",
        "capture",
        "subscribe",
        "shutdown",
    ];
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CreateParams {
    pub name: String,
    pub cwd: String,
    pub argv: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    pub cols: u16,
    pub rows: u16,
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionInfo {
    pub name: String,
    pub labels: BTreeMap<String, String>,
    pub cwd: String,
    pub argv: Vec<String>,
    pub pid: u32,
    pub created: u64,
    pub last_activity: u64,
    pub cols: u16,
    pub rows: u16,
    #[serde(default)]
    pub exit: Option<ExitInfo>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExitInfo {
    pub code: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Response {
    pub id: u64,
    pub ok: bool,
    #[serde(flatten)]
    pub body: ReplyBody,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorBody>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ReplyBody {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daemon_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<SessionInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sessions: Option<Vec<SessionInfo>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ErrorBody {
    pub code: ErrorCode,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    NotFound,
    Duplicate,
    Invalid,
    SpawnFailed,
    VersionMismatch,
    Internal,
    /// A code this version doesn't know; never sent.
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetachReason {
    Slow,
    Killed,
    Requested,
    /// A reason this version doesn't know; never sent.
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    Exited {
        name: String,
        code: Option<i32>,
    },
    Detached {
        name: String,
        reason: DetachReason,
    },
    SessionCreated {
        session: SessionInfo,
    },
    SessionChanged {
        session: SessionInfo,
    },
    SessionRemoved {
        session: SessionInfo,
    },
    /// An event kind this version doesn't know; never sent. Readers skip it.
    #[serde(other)]
    Unknown,
}

/// Anything the daemon sends in a JSON frame.
#[derive(Debug, Clone, PartialEq)]
pub enum ServerMessage {
    Response(Response),
    Event(Event),
}

impl ServerMessage {
    /// Events carry `"event"`, replies carry `"id"`.
    pub fn parse(json: &[u8]) -> Result<Self, serde_json::Error> {
        let value: serde_json::Value = serde_json::from_slice(json)?;
        if value.get("event").is_some() {
            serde_json::from_value(value).map(ServerMessage::Event)
        } else {
            serde_json::from_value(value).map(ServerMessage::Response)
        }
    }
}

impl Response {
    pub fn ok(id: u64, body: ReplyBody) -> Self {
        Response {
            id,
            ok: true,
            body,
            error: None,
        }
    }

    pub fn err(id: u64, code: ErrorCode, message: impl Into<String>) -> Self {
        Response {
            id,
            ok: false,
            body: ReplyBody::default(),
            error: Some(ErrorBody {
                code,
                message: message.into(),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn to_json<T: Serialize>(v: &T) -> String {
        serde_json::to_string(v).unwrap()
    }

    #[test]
    fn request_json_shape() {
        let r = Request {
            id: 7,
            op: Op::Kill { name: "a".into() },
        };
        assert_eq!(to_json(&r), r#"{"id":7,"op":"kill","name":"a"}"#);
        let r = Request {
            id: 1,
            op: Op::List,
        };
        assert_eq!(to_json(&r), r#"{"id":1,"op":"list"}"#);
        let back: Request = serde_json::from_str(r#"{"id":7,"op":"kill","name":"a"}"#).unwrap();
        assert_eq!(
            back,
            Request {
                id: 7,
                op: Op::Kill { name: "a".into() }
            }
        );
    }

    #[test]
    fn response_ok_shape() {
        let r = Response::ok(
            3,
            ReplyBody {
                text: Some("x".into()),
                ..Default::default()
            },
        );
        assert_eq!(to_json(&r), r#"{"id":3,"ok":true,"text":"x"}"#);
    }

    #[test]
    fn response_err_shape() {
        let r = Response::err(3, ErrorCode::NotFound, "no");
        assert_eq!(
            to_json(&r),
            r#"{"id":3,"ok":false,"error":{"code":"not_found","message":"no"}}"#
        );
    }

    #[test]
    fn event_shape() {
        let e = Event::Exited {
            name: "a".into(),
            code: Some(2),
        };
        assert_eq!(to_json(&e), r#"{"event":"exited","name":"a","code":2}"#);
    }

    #[test]
    fn server_message_parse_distinguishes() {
        let r = Response::ok(
            3,
            ReplyBody {
                text: Some("x".into()),
                ..Default::default()
            },
        );
        let e = Event::Exited {
            name: "a".into(),
            code: Some(2),
        };
        assert_eq!(
            ServerMessage::parse(to_json(&r).as_bytes()).unwrap(),
            ServerMessage::Response(r)
        );
        assert_eq!(
            ServerMessage::parse(to_json(&e).as_bytes()).unwrap(),
            ServerMessage::Event(e)
        );
        let err = Response::err(4, ErrorCode::Duplicate, "dup");
        assert_eq!(
            ServerMessage::parse(to_json(&err).as_bytes()).unwrap(),
            ServerMessage::Response(err)
        );
    }

    #[test]
    fn create_defaults() {
        let json =
            r#"{"id":1,"op":"create","name":"n","cwd":"/","argv":["x"],"cols":80,"rows":24}"#;
        let r: Request = serde_json::from_str(json).unwrap();
        match r.op {
            Op::Create(p) => {
                assert!(p.env.is_empty());
                assert!(p.labels.is_empty());
                assert_eq!((p.cols, p.rows), (80, 24));
            }
            other => panic!("wrong op {other:?}"),
        }
    }

    fn info() -> SessionInfo {
        SessionInfo {
            name: "a".into(),
            labels: BTreeMap::from([("k".to_string(), "v".to_string())]),
            cwd: "/".into(),
            argv: vec!["sh".into()],
            pid: 5,
            created: 1,
            last_activity: 2,
            cols: 80,
            rows: 24,
            exit: Some(ExitInfo { code: Some(0) }),
        }
    }

    #[test]
    fn every_op_and_event_round_trips() {
        let ops = vec![
            Op::Hello {
                protocol: 1,
                client: "t".into(),
            },
            Op::Create(CreateParams {
                name: "n".into(),
                cwd: "/".into(),
                argv: vec!["x".into()],
                env: BTreeMap::from([("A".to_string(), "B".to_string())]),
                cols: 80,
                rows: 24,
                labels: BTreeMap::new(),
            }),
            Op::List,
            Op::SetLabels {
                name: "n".into(),
                labels: BTreeMap::from([("a".to_string(), String::new())]),
            },
            Op::Respawn {
                name: "n".into(),
                cwd: None,
                argv: Some(vec!["y".into()]),
            },
            Op::Interrupt { name: "n".into() },
            Op::Resize {
                name: "n".into(),
                cols: 1,
                rows: 2,
            },
            Op::Kill { name: "n".into() },
            Op::Terminate { name: "n".into() },
            Op::Attach {
                name: "n".into(),
                cols: Some(3),
                rows: None,
            },
            Op::Detach { name: "n".into() },
            Op::Capture {
                name: "n".into(),
                history: true,
            },
            Op::Subscribe,
            Op::Shutdown,
        ];
        assert_eq!(ops.len(), Op::NAMES.len());
        for (i, op) in ops.into_iter().enumerate() {
            let r = Request { id: i as u64, op };
            let value: serde_json::Value = serde_json::to_value(&r).unwrap();
            let name = value["op"].as_str().unwrap();
            assert!(Op::NAMES.contains(&name), "{name} missing from Op::NAMES");
            let back: Request = serde_json::from_str(&to_json(&r)).unwrap();
            assert_eq!(back, r);
        }
        let capture: Request =
            serde_json::from_str(r#"{"id":1,"op":"capture","name":"n"}"#).unwrap();
        assert_eq!(
            capture.op,
            Op::Capture {
                name: "n".into(),
                history: false
            }
        );

        let events = vec![
            Event::Exited {
                name: "a".into(),
                code: None,
            },
            Event::Detached {
                name: "a".into(),
                reason: DetachReason::Slow,
            },
            Event::SessionCreated { session: info() },
            Event::SessionChanged { session: info() },
            Event::SessionRemoved { session: info() },
        ];
        for e in events {
            let back = ServerMessage::parse(to_json(&e).as_bytes()).unwrap();
            assert_eq!(back, ServerMessage::Event(e));
        }
        let body = ReplyBody {
            protocol: Some(1),
            daemon_version: Some("0".into()),
            pid: Some(9),
            session: Some(info()),
            sessions: Some(vec![info()]),
            text: Some("t".into()),
        };
        let r = Response::ok(1, body);
        assert_eq!(
            ServerMessage::parse(to_json(&r).as_bytes()).unwrap(),
            ServerMessage::Response(r)
        );
    }

    #[test]
    fn unknown_event_reason_and_code_parse_as_unknown() {
        let e = ServerMessage::parse(br#"{"event":"from_the_future","x":1}"#).unwrap();
        assert_eq!(e, ServerMessage::Event(Event::Unknown));
        let e =
            ServerMessage::parse(br#"{"event":"detached","name":"a","reason":"newer"}"#).unwrap();
        assert_eq!(
            e,
            ServerMessage::Event(Event::Detached {
                name: "a".into(),
                reason: DetachReason::Unknown
            })
        );
        let r = ServerMessage::parse(
            br#"{"id":4,"ok":false,"error":{"code":"newer_code","message":"m"}}"#,
        )
        .unwrap();
        assert_eq!(
            r,
            ServerMessage::Response(Response::err(4, ErrorCode::Unknown, "m"))
        );
    }

    #[test]
    fn attach_without_size_omits_and_defaults_the_fields() {
        let r = serde_json::from_str::<Request>(r#"{"id":1,"op":"attach","name":"n"}"#).unwrap();
        assert_eq!(
            r.op,
            Op::Attach {
                name: "n".into(),
                cols: None,
                rows: None
            }
        );
        let out = to_json(&r);
        assert!(!out.contains("cols") && !out.contains("rows"), "{out}");
    }
}
