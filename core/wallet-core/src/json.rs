//! JSON form of the quorum input and output, as the vector files and native bindings use it.
//!
//! Request: `{txid, vout, script_hex, min_value, min_depth}`. Answer: `{operator, unavailable}`
//! or `{operator, tip_height, tx_hex, status, outspend, merkle, header_hex, hash_at_height}`
//! (missing fields count as null). Verdict: `{ok, code, depth, block_hash, height, tip_max, votes}`
//! or `{error}`.

use std::fmt;

use serde::de::{Deserialize, Deserializer, Error, MapAccess, SeqAccess, Visitor};
use serde_json::{json, Map, Number, Value};

use crate::quorum::{decide, Answer, LockRequest, Observation, Verdict};
use crate::Reject;

const BAD: Reject = Reject("INDEX_JSON");

/// Strict JSON: what `serde_json::from_str::<Value>` gives, except that an object with the same key
/// twice (at any depth, compared after unescaping) is refused. serde_json alone keeps the last one,
/// so two readers of the same text could see two different values (bonuz review, 28.11.2026).
/// Every JSON input of the core goes through this.
pub fn parse(text: &str) -> Option<Value> {
    let mut de = serde_json::Deserializer::from_str(text);
    let Strict(v) = Strict::deserialize(&mut de).ok()?;
    de.end().ok()?;
    Some(v)
}

struct Strict(Value);

impl<'de> Deserialize<'de> for Strict {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(StrictVisitor).map(Strict)
    }
}

struct StrictVisitor;

/// The same values as serde_json's own `Value` visitor (no `arbitrary_precision`), plus the
/// duplicate check in `visit_map`. Depth stays limited by serde_json's recursion limit.
impl<'de> Visitor<'de> for StrictVisitor {
    type Value = Value;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON value")
    }
    fn visit_bool<E: Error>(self, b: bool) -> Result<Value, E> {
        Ok(Value::Bool(b))
    }
    fn visit_i64<E: Error>(self, n: i64) -> Result<Value, E> {
        Ok(Value::Number(n.into()))
    }
    fn visit_u64<E: Error>(self, n: u64) -> Result<Value, E> {
        Ok(Value::Number(n.into()))
    }
    fn visit_f64<E: Error>(self, n: f64) -> Result<Value, E> {
        Ok(Number::from_f64(n).map_or(Value::Null, Value::Number))
    }
    fn visit_str<E: Error>(self, s: &str) -> Result<Value, E> {
        Ok(Value::String(s.to_owned()))
    }
    fn visit_string<E: Error>(self, s: String) -> Result<Value, E> {
        Ok(Value::String(s))
    }
    fn visit_none<E: Error>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_unit<E: Error>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Value, A::Error> {
        let mut out = Vec::new();
        while let Some(Strict(x)) = a.next_element()? {
            out.push(x);
        }
        Ok(Value::Array(out))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Value, A::Error> {
        let mut out = Map::new();
        while let Some(k) = a.next_key::<String>()? {
            if out.contains_key(&k) {
                return Err(A::Error::custom("duplicate key"));
            }
            let Strict(x) = a.next_value()?;
            out.insert(k, x);
        }
        Ok(Value::Object(out))
    }
}

/// A request from its JSON form.
pub fn request(v: &Value) -> Result<LockRequest, Reject> {
    let s = |k| {
        v.get(k)
            .and_then(Value::as_str)
            .ok_or(Reject("INDEX_REQUEST"))
    };
    let n = |k| {
        v.get(k)
            .and_then(Value::as_u64)
            .ok_or(Reject("INDEX_REQUEST"))
    };
    LockRequest::new(
        s("txid")?,
        n("vout")?,
        s("script_hex")?,
        n("min_value")?,
        n("min_depth")?,
    )
}

/// An answer from its JSON form.
pub fn answer(v: &Value) -> Result<Answer, Reject> {
    let o = v.as_object().ok_or(BAD)?;
    let operator = o
        .get("operator")
        .and_then(Value::as_str)
        .ok_or(BAD)?
        .to_owned();
    if let Some(reason) = o.get("unavailable") {
        let reason = reason.as_str().ok_or(BAD)?.to_owned();
        return Ok(Answer::Unavailable { operator, reason });
    }
    let f = |k: &str| o.get(k).cloned().unwrap_or(Value::Null);
    Ok(Answer::Seen(Observation {
        operator,
        tip_height: f("tip_height"),
        tx_hex: f("tx_hex"),
        status: f("status"),
        outspend: f("outspend"),
        merkle: f("merkle"),
        header_hex: f("header_hex"),
        hash_at_height: f("hash_at_height"),
    }))
}

/// A verdict as JSON.
pub fn verdict(v: &Verdict) -> Value {
    let votes: Vec<Value> = v
        .votes
        .iter()
        .map(|x| {
            json!({"operator": x.operator, "outcome": x.outcome.as_str(), "tip": x.tip,
                   "block_hash": x.block_hash, "height": x.height, "detail": x.detail,
                   "proven": x.proven})
        })
        .collect();
    json!({"ok": v.ok, "code": v.code, "depth": v.depth, "block_hash": v.block_hash,
           "height": v.height, "tip_max": v.tip_max, "votes": votes})
}

/// The whole decision in JSON: `{request, answers, quorum}` in, verdict or `{error}` out.
/// This is the one call a native binding (e.g. React Native) needs.
pub fn decide_json(input: &str) -> String {
    let run = || -> Result<Value, Reject> {
        let v = parse(input).ok_or(BAD)?;
        let req = request(v.get("request").ok_or(BAD)?)?;
        let answers = v
            .get("answers")
            .and_then(Value::as_array)
            .ok_or(BAD)?
            .iter()
            .map(answer)
            .collect::<Result<Vec<_>, _>>()?;
        let quorum = v.get("quorum").and_then(Value::as_u64).unwrap_or(2);
        let quorum = usize::try_from(quorum).map_err(|_| BAD)?;
        Ok(verdict(&decide(&req, &answers, quorum)?))
    };
    match run() {
        Ok(v) => v.to_string(),
        Err(e) => {
            let mut m = Map::new();
            m.insert("error".into(), Value::String(e.0.into()));
            Value::Object(m).to_string()
        }
    }
}
