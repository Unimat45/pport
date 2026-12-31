//! The JSON messages exchanged over the WebSocket. See API.md.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::model::{Port, Timing, on_off};

/// Client -> server.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "action", rename_all = "camelCase")]
pub enum Request {
    Show,
    Set { pin: u8, state: bool },
    Toggle { pin: u8 },
    Label { pin: u8, label: String },
    SetEnabled { pin: u8, enabled: bool },
    AddTiming { pin: u8, timing: Timing },
    DeleteTiming { pin: u8, timing: Timing },
    SetTimings { pin: u8, timings: Vec<Timing> },
    ClearTimings { pin: u8 },
    NextTrigger { pin: u8 },
}

/// Parse a text frame. Returns the request's `id` (if any) even when the
/// request itself is invalid, so the error can carry it.
pub fn parse(text: &str) -> (Option<Value>, Result<Request, String>) {
    let value: Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(e) => return (None, Err(format!("invalid JSON: {e}"))),
    };
    let id = value.get("id").cloned();
    if !value.is_object() {
        return (id, Err("a request must be a JSON object".into()));
    }
    if value.get("action").is_none() {
        return (id, Err("missing field `action`".into()));
    }
    let req = Request::deserialize(value).map_err(|e| e.to_string());
    (id, req)
}

/// Server -> client.
#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Response<'a> {
    /// The whole port (same shape as the config file).
    State {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<Value>,
        port: &'a Port,
    },
    NextTrigger {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<Value>,
        pin: u8,
        next: Option<NextTrigger>,
    },
    Error {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<Value>,
        message: String,
    },
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct NextTrigger {
    pub hour: u8,
    pub minute: u8,
    pub state: bool,
}

impl Response<'_> {
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("responses always serialize")
    }
}

/// For the log, in the spirit of the C version ("SET PIN 2 ON").
impl std::fmt::Display for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Request::Show => write!(f, "SHOW"),
            Request::Set { pin, state } => write!(f, "SET PIN {pin} {}", on_off(*state)),
            Request::Toggle { pin } => write!(f, "TOGGLE PIN {pin}"),
            Request::Label { pin, label } => write!(f, "LABEL PIN {pin} {label:?}"),
            Request::SetEnabled { pin, enabled } => {
                write!(
                    f,
                    "{} PIN {pin}",
                    if *enabled { "ENABLE" } else { "DISABLE" }
                )
            }
            Request::AddTiming { pin, timing } => write!(f, "ADD TIMING PIN {pin} {timing}"),
            Request::DeleteTiming { pin, timing } => {
                write!(f, "DELETE TIMING PIN {pin} {timing}")
            }
            Request::SetTimings { pin, timings } => {
                write!(f, "SET {} TIMINGS PIN {pin}", timings.len())
            }
            Request::ClearTimings { pin } => write!(f, "CLEAR TIMINGS PIN {pin}"),
            Request::NextTrigger { pin } => write!(f, "NEXT TRIGGER PIN {pin}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::MonthDay;
    use serde_json::json;

    #[test]
    fn parses_requests() {
        let (id, req) = parse(r#"{"action":"set","pin":2,"state":true,"id":7}"#);
        assert_eq!(id, Some(json!(7)));
        assert_eq!(
            req,
            Ok(Request::Set {
                pin: 2,
                state: true
            })
        );

        let (id, req) = parse(r#"{"action":"show"}"#);
        assert_eq!(id, None);
        assert_eq!(req, Ok(Request::Show));

        let (_, req) = parse(
            r#"{"action":"setTimings","pin":3,"timings":[
                {"from":{"day":22,"month":5},"to":{"day":15,"month":10},
                 "hour":8,"minute":30,"state":true,"extra":"ignored"}]}"#,
        );
        assert_eq!(
            req,
            Ok(Request::SetTimings {
                pin: 3,
                timings: vec![Timing {
                    from: MonthDay::new(22, 5),
                    to: MonthDay::new(15, 10),
                    hour: 8,
                    minute: 30,
                    state: true,
                }],
            })
        );
    }

    #[test]
    fn bad_requests_explain_themselves() {
        let (id, req) = parse(r#"{"action":"set","pin":2,"id":"a"}"#);
        assert_eq!(id, Some(json!("a")));
        assert!(req.unwrap_err().contains("state"));

        let (_, req) = parse(r#"{"action":"explode","pin":2}"#);
        assert!(req.unwrap_err().contains("explode"));

        let (_, req) = parse(r#"{"pin":2}"#);
        assert!(req.unwrap_err().contains("action"));

        let (_, req) = parse(r#"{"action":"set","pin":300,"state":true}"#);
        assert!(req.is_err());

        let (_, req) = parse("[1,2]");
        assert!(req.is_err());

        let (_, req) = parse("{nope");
        assert!(req.unwrap_err().starts_with("invalid JSON"));
    }

    #[test]
    fn response_shapes() {
        let port = Port::default();
        let s = Response::State {
            id: None,
            port: &port,
        }
        .to_json();
        let v: Value = serde_json::from_str(&s).unwrap();
        assert_eq!(v["type"], "state");
        assert_eq!(v["port"]["version"], 3);
        assert_eq!(v["port"]["pins"][0]["pin"], 2);
        assert!(v.get("id").is_none());

        let s = Response::NextTrigger {
            id: Some(json!(1)),
            pin: 2,
            next: Some(NextTrigger {
                hour: 7,
                minute: 5,
                state: true,
            }),
        }
        .to_json();
        assert_eq!(
            serde_json::from_str::<Value>(&s).unwrap(),
            json!({"type":"nextTrigger","id":1,"pin":2,"next":{"hour":7,"minute":5,"state":true}})
        );

        let s = Response::NextTrigger {
            id: None,
            pin: 2,
            next: None,
        }
        .to_json();
        assert_eq!(
            serde_json::from_str::<Value>(&s).unwrap(),
            json!({"type":"nextTrigger","pin":2,"next":null})
        );

        let s = Response::Error {
            id: Some(json!("x")),
            message: "nope".into(),
        }
        .to_json();
        assert_eq!(
            serde_json::from_str::<Value>(&s).unwrap(),
            json!({"type":"error","id":"x","message":"nope"})
        );
    }
}
