//! Pairing: letting a phone, a tablet or another computer with a Rex app reach this computer's Rex without a network
//! of their own between them. Rex does all of it; these are its calls. Only its own local socket may make them.

use crate::rex::{Link, default_socket};
use crate::{Error, Tuning};
use serde_json::{Value, json};

/// A device that may reach this computer's Rex.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub connected: bool,
}

/// One that asks to. It shows the same `code` if it is the one in hand; its name it chose itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub id: String,
    pub name: String,
    pub code: String,
}

/// How pairing stands.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pairing {
    /// Whether a new device can ask now.
    pub open: bool,
    pub request: Option<Request>,
    pub devices: Vec<Device>,
}

/// What can be done about pairing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pair {
    Look,
    /// Makes a link one device can use, for five minutes. Whoever sees it can ask, so it is never logged or kept.
    Open,
    Confirm(String),
    Reject(String),
    Close,
    Remove(String),
}

fn read(v: &Value) -> Pairing {
    let text = |v: &Value, k: &str| v[k].as_str().unwrap_or_default().to_owned();
    let r = &v["request"];
    Pairing {
        open: v["open_until"].is_string(),
        request: r["device_id"].is_string().then(|| Request {
            id: text(r, "device_id"),
            name: text(r, "name"),
            code: text(r, "code"),
        }),
        devices: (v["devices"].as_array().into_iter().flatten())
            .map(|d| Device {
                id: text(d, "id"),
                name: text(d, "name"),
                connected: d["connected"].as_bool().unwrap_or(false),
            })
            .collect(),
    }
}

/// Asks this computer's Rex: how pairing stands then, and the link when one was made. `None` when this Rex can't pair.
pub async fn pair(ask: Pair, tuning: &Tuning) -> Result<Option<(Pairing, Option<String>)>, Error> {
    let socket = default_socket().ok_or(Error::Unreachable("no Rex here".into()))?;
    let link = Link::get(&socket, tuning)?;
    let device = |id: String| json!({"device_id": id});
    let (method, payload) = match ask {
        Pair::Look => ("server.status", json!({})),
        Pair::Open => ("server.pairing.open", json!({})),
        Pair::Close => ("server.pairing.close", json!({})),
        Pair::Confirm(id) => ("server.pairing.confirm", device(id)),
        Pair::Reject(id) => ("server.pairing.reject", device(id)),
        Pair::Remove(id) => ("server.pairing.remove", device(id)),
    };
    let answer = link.call(method, payload).await?;
    let link = answer["link"].as_str().map(str::to_owned);
    Ok((answer["pairing"].is_object()).then(|| (read(&answer["pairing"]), link)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_status_is_read() {
        let device = json!({"id": "nodekey:7a", "name": "phone", "connected": true});
        let asks = json!({"device_id": "nodekey:2d", "name": "tablet", "code": "123456"});
        // (what, Rex's words, (open, who asks, devices))
        for (what, v, want) in [
            ("off", json!({"state": "off"}), (false, None, 0)),
            (
                "open",
                json!({"state": "on", "open_until": "2026"}),
                (true, None, 0),
            ),
            (
                "asked",
                json!({"state": "on", "open_until": "2026", "request": asks, "devices": [device]}),
                (true, Some("123456"), 1),
            ),
        ] {
            let p = read(&v);
            let code = p.request.as_ref().map(|r| r.code.as_str());
            assert_eq!((p.open, code, p.devices.len()), want, "{what}");
        }
    }
}
