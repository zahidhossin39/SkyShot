//! xdg-desktop-portal calls shared by the Wayland hotkeys (`portal_keys`) and the screen
//! recorder (`recorder::linux`): a request answers through a Request object's Response signal.

use std::{collections::HashMap, sync::{atomic::Ordering, mpsc}, time::Duration};
use zbus::{
    blocking::{Connection, Proxy},
    zvariant::OwnedValue,
};

pub const DEST: &str = "org.freedesktop.portal.Desktop";
pub const PATH: &str = "/org/freedesktop/portal/desktop";

pub enum PortalError {
    Cancelled,
    Other(String),
}

pub type Results = HashMap<String, OwnedValue>;

pub fn portal_err_string(e: PortalError) -> String {
    match e {
        PortalError::Cancelled => "cancelled by the user".into(),
        PortalError::Other(s) => s,
    }
}

pub fn new_token() -> String {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    format!("skyshot{}_{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed))
}

/// Portal calls answer through a Request object's Response signal. Subscribe on the path the
/// portal will use before calling, then wait with a bounded timeout and Close on expiry.
pub fn request(
    conn: &Connection,
    what: &str,
    timeout: Duration,
    call: impl FnOnce(&str) -> Result<(), String>,
) -> Result<Results, PortalError> {
    let token = new_token();
    let sender = conn
        .unique_name()
        .ok_or_else(|| PortalError::Other("no bus name".into()))?
        .trim_start_matches(':')
        .replace('.', "_");
    let path = format!("{PATH}/request/{sender}/{token}");

    let (ready_tx, ready_rx) = mpsc::channel();
    let (reply_tx, reply_rx) = mpsc::channel();
    let conn2 = conn.clone();
    let path2 = path.clone();
    let what_owned = what.to_string();
    std::thread::spawn(move || {
        let setup = (|| -> Result<zbus::blocking::proxy::SignalIterator<'static>, String> {
            let req = Proxy::new(&conn2, DEST, path2, "org.freedesktop.portal.Request")
                .map_err(|e| e.to_string())?;
            req.receive_signal("Response").map_err(|e| e.to_string())
        })();
        match setup {
            Ok(mut replies) => {
                let _ = ready_tx.send(Ok(()));
                let res = replies.next().ok_or_else(|| format!("{what_owned}: no answer"));
                let _ = reply_tx.send(res);
            }
            Err(e) => {
                let _ = ready_tx.send(Err(e));
            }
        }
    });

    match ready_rx.recv_timeout(timeout) {
        Ok(Ok(())) => {}
        Ok(Err(e)) => return Err(PortalError::Other(e)),
        Err(_) => return Err(PortalError::Other(format!("{what}: timed out subscribing for response"))),
    }

    call(&token).map_err(PortalError::Other)?;

    let reply = match reply_rx.recv_timeout(timeout) {
        Ok(Ok(msg)) => msg,
        Ok(Err(e)) => return Err(PortalError::Other(e)),
        Err(mpsc::RecvTimeoutError::Timeout) => {
            if let Ok(req) = Proxy::new(conn, DEST, path, "org.freedesktop.portal.Request") {
                let _: Result<(), _> = req.call_method("Close", &()).map(drop);
            }
            return Err(PortalError::Other(format!("{what}: timed out after {}s", timeout.as_secs())));
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            return Err(PortalError::Other(format!("{what}: no answer")));
        }
    };

    let (code, results): (u32, Results) = reply
        .body()
        .deserialize()
        .map_err(|e| PortalError::Other(e.to_string()))?;
    match code {
        0 => Ok(results),
        1 => Err(PortalError::Cancelled),
        _ => Err(PortalError::Other(format!("{what}: failed (code {code})"))),
    }
}
