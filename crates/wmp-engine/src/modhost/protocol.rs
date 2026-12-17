//! The helper protocol (module API 1), the host's end: one line of JSON per message over stdin and stdout,
//! optionally followed by a binary blob of the announced size. Sizes are checked before anything is read,
//! because the two sides don't trust each other.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};

pub const MAX_LINE: usize = 1 << 20;
pub const MAX_BLOB: u64 = 128 << 20;

/// The first thing a helper says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    pub module: String,
    pub version: String,
    pub api: u32,
}

#[derive(Serialize)]
struct Request<'a> {
    id: u64,
    method: &'a str,
    #[serde(skip_serializing_if = "Value::is_null")]
    params: &'a Value,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Frame {
    id: u64,
    result: Value,
    error: String,
    code: String,
    blob: i64,
    notify: String,
    params: Value,
}

/// How a call went wrong. A refusal is a working helper saying no (a file it can't read): it says nothing
/// about the helper's health. A failure is the helper itself failing.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CallError {
    #[error("{message}")]
    Refused { code: String, message: String },
    #[error("{0}")]
    Failed(String),
}

impl CallError {
    /// Whether the helper answered no, rather than failing.
    pub fn is_refusal(&self) -> bool {
        matches!(self, CallError::Refused { .. })
    }
}

/// What a call answered: the JSON result and the blob that came after it, if any.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Reply {
    pub json: Value,
    pub blob: Vec<u8>,
}

fn failed(e: impl std::fmt::Display) -> CallError {
    CallError::Failed(e.to_string())
}

fn read_line<R: BufRead>(r: &mut R) -> Result<Vec<u8>, CallError> {
    let mut line = Vec::new();
    loop {
        let buf = r.fill_buf().map_err(failed)?;
        if buf.is_empty() {
            return Err(failed("the helper's output ended"));
        }
        let take = buf.iter().position(|&b| b == b'\n');
        let n = take.map_or(buf.len(), |i| i + 1);
        if line.len() + n > MAX_LINE {
            return Err(failed("a message is too long"));
        }
        line.extend_from_slice(&buf[..n]);
        r.consume(n);
        if take.is_some() {
            return Ok(line);
        }
    }
}

/// The host's end of the protocol. It makes one call at a time.
pub struct Conn<R: Read, W: Write> {
    r: BufReader<R>,
    w: W,
    next: u64,
    on_notify: Option<Box<dyn FnMut(&str, &Value) + Send>>,
}

impl<R: Read, W: Write> Conn<R, W> {
    /// Wraps a helper's stdout and stdin.
    pub fn new(from_helper: R, to_helper: W) -> Self {
        Conn { r: BufReader::with_capacity(64 << 10, from_helper), w: to_helper, next: 0, on_notify: None }
    }

    /// Hears what a helper says unasked. What it is given is untrusted and may arrive at any rate.
    pub fn on_notify(&mut self, f: impl FnMut(&str, &Value) + Send + 'static) {
        self.on_notify = Some(Box::new(f));
    }

    /// Reads what a helper says first.
    pub fn read_hello(&mut self) -> Result<Hello, CallError> {
        let line = read_line(&mut self.r).map_err(|e| failed(format!("the helper didn't say hello: {e}")))?;
        serde_json::from_slice(&line).map_err(|e| failed(format!("the helper's hello is unreadable: {e}")))
    }

    /// Asks the helper one thing.
    pub fn call(&mut self, method: &str, params: &Value) -> Result<Reply, CallError> {
        self.next += 1;
        let id = self.next;
        let mut b = serde_json::to_vec(&Request { id, method, params }).map_err(failed)?;
        if b.len() >= MAX_LINE {
            return Err(failed("a message is too long"));
        }
        b.push(b'\n');
        self.w.write_all(&b).map_err(failed)?;
        self.w.flush().map_err(failed)?;
        loop {
            let line = read_line(&mut self.r)?;
            let f: Frame = serde_json::from_slice(&line).map_err(|e| failed(format!("unreadable answer: {e}")))?;
            if !f.notify.is_empty() {
                if let Some(h) = self.on_notify.as_mut() {
                    h(&f.notify, &f.params);
                }
                continue;
            }
            if f.blob < 0 || f.blob as u64 > MAX_BLOB {
                return Err(failed("the helper announced an impossible size"));
            }
            let mut blob = Vec::new();
            if f.blob > 0 {
                // Grows with what really arrives, so a false size costs nothing.
                let got = (&mut self.r).take(f.blob as u64).read_to_end(&mut blob).map_err(failed)?;
                if got as i64 != f.blob {
                    return Err(failed("the helper's answer ended early"));
                }
            }
            if f.id != id {
                return Err(failed("the helper answered a different call"));
            }
            if !f.error.is_empty() {
                return Err(CallError::Refused { code: f.code, message: f.error });
            }
            return Ok(Reply { json: f.result, blob });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conn(answer: &[u8]) -> Conn<&[u8], Vec<u8>> {
        Conn::new(answer, Vec::new())
    }

    #[test]
    fn answers_blobs_and_notifications_come_through() {
        let mut c = conn(b"{\"module\":\"m\",\"version\":\"1.0.0\",\"api\":6}\n{\"notify\":\"hi\",\"params\":1}\n{\"id\":1,\"result\":{\"a\":2},\"blob\":4}\nblob");
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let s2 = seen.clone();
        c.on_notify(move |m, p| s2.lock().unwrap().push((m.to_string(), p.clone())));
        assert_eq!(c.read_hello().unwrap().version, "1.0.0");
        let r = c.call("x", &Value::Null).unwrap();
        assert_eq!(r.blob, b"blob");
        assert_eq!(r.json["a"], 2);
        assert_eq!(seen.lock().unwrap().len(), 1);
        assert_eq!(c.w, b"{\"id\":1,\"method\":\"x\"}\n");
    }

    #[test]
    fn a_no_is_not_a_failure() {
        let mut c = conn(b"{\"id\":1,\"error\":\"no\",\"code\":\"protected\"}\n");
        let e = c.call("x", &Value::Null).unwrap_err();
        assert!(e.is_refusal());
        assert_eq!(e, CallError::Refused { code: "protected".into(), message: "no".into() });
    }

    #[test]
    fn nonsense_from_a_helper_is_a_failure() {
        for bad in [&b"not json\n"[..], b"{\"id\":9}\n", b"{\"id\":1,\"blob\":-1}\n", b"{\"id\":1,\"blob\":999999999999}\n", b"{\"id\":1,\"blob\":9}\nabc", b""] {
            let e = conn(bad).call("x", &Value::Null).unwrap_err();
            assert!(!e.is_refusal(), "{bad:?}");
        }
        let long = vec![b'a'; MAX_LINE + 10];
        assert!(conn(&long).call("x", &Value::Null).is_err());
    }
}
