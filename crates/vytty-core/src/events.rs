//! Messages to the window, and questions the backend asks the user (host
//! key confirmation, passwords) while it waits for the answer.
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::oneshot;

#[derive(Serialize, Clone, Debug)]
#[serde(tag = "t", rename_all = "camelCase")]
pub enum Event {
    /// `total`: bytes read from the connection so far; the window acknowledges
    /// it once the text is drawn (see conn/flow.rs). 0 for our own lines.
    Data { id: String, data: String, total: u64 },
    Status { id: String, state: String, message: String },
    Closed { id: String, reason: String },
    SftpProgress { id: String, p: Value },
    SftpError { message: String },
    DragResult { r: Value },
    /// Folder sync job state: { state, message, files, last, ... }.
    SyncStatus { id: String, s: Value },
    UpdateProgress { got: u64, total: u64, phase: String },
    #[serde(rename_all = "camelCase")]
    Prompt { req_id: u64, kind: String, payload: Value },
    /// Nobody waits for the answer any more (the connection ended).
    #[serde(rename_all = "camelCase")]
    PromptCancel { req_id: u64 },
    OpenUrl { list: Value },
    CloseRequest,
    /// The page answers with win:pong; silence means it hangs (see src-tauri/src/watch.rs).
    Ping,
    /// A message for the user from the backend itself.
    Notice { kind: String, text: String },
    /// Where the logs go, and why they cannot be written right now.
    LogState { dir: String, problem: Option<String> },
    WinState { maximized: bool },
    /// Files dropped on the window (Linux / macOS), in CSS pixels.
    FileDrop { paths: Vec<String>, x: f64, y: f64 },
    /// Paths of dropped File objects, asked for by the page (Windows).
    FilePaths { req: String, paths: Vec<String> },
    /// Test builds only: lines for the end-to-end runner.
    E2e { value: Value },
}

pub type Emit = Arc<dyn Fn(Event) + Send + Sync>;

struct Question {
    /// The connection that asks.
    owner: String,
    tx: oneshot::Sender<Value>,
}

pub struct Ui {
    emit: Emit,
    seq: AtomicU64,
    pending: Mutex<HashMap<u64, Question>>,
}

/// Withdraws a question whose asker went away (its task was aborted).
struct Asked<'a> {
    ui: &'a Ui,
    req_id: u64,
}

impl Drop for Asked<'_> {
    fn drop(&mut self) {
        self.ui.withdraw(|id, _| id == self.req_id);
    }
}

impl Ui {
    pub fn new(emit: Emit) -> Arc<Self> {
        Arc::new(Ui { emit, seq: AtomicU64::new(0), pending: Mutex::new(HashMap::new()) })
    }

    pub fn emit(&self, ev: Event) {
        (self.emit)(ev)
    }

    /// Asks the window and waits for the answer; `None` when the user cancelled
    /// (or the window went away). `owner` is the connection that asks: its
    /// questions go away with it (`cancel_for`).
    pub async fn ask(&self, owner: &str, kind: &str, payload: Value) -> Option<Value> {
        let req_id = self.seq.fetch_add(1, Ordering::SeqCst) + 1;
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(req_id, Question { owner: owner.to_string(), tx });
        let _asked = Asked { ui: self, req_id };
        self.emit(Event::Prompt { req_id, kind: kind.to_string(), payload });
        match rx.await {
            Ok(Value::Null) | Ok(Value::Bool(false)) | Err(_) => None,
            Ok(v) => Some(v),
        }
    }

    pub fn reply(&self, req_id: u64, answer: Value) {
        let q = self.pending.lock().unwrap().remove(&req_id);
        if let Some(q) = q {
            let _ = q.tx.send(answer);
        }
    }

    /// Drops the matching questions and closes their dialogs.
    fn withdraw(&self, which: impl Fn(u64, &str) -> bool) {
        let gone: Vec<u64> = {
            let mut g = self.pending.lock().unwrap();
            let ids: Vec<u64> = g.iter().filter(|(id, q)| which(**id, &q.owner)).map(|(id, _)| *id).collect();
            for id in &ids {
                g.remove(id);
            }
            ids
        };
        for req_id in gone {
            self.emit(Event::PromptCancel { req_id });
        }
    }

    /// A connection ended: nobody waits for the answers to its questions.
    pub fn cancel_for(&self, owner: &str) {
        self.withdraw(|_, o| o == owner);
    }

    /// The page was reloaded: nobody will answer the open questions.
    pub fn cancel_all(&self) {
        self.pending.lock().unwrap().clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::Duration;

    #[tokio::test]
    async fn questions_go_away_with_their_connection() {
        let seen: Arc<Mutex<Vec<Event>>> = Arc::default();
        let s2 = seen.clone();
        let ui = Ui::new(Arc::new(move |e| s2.lock().unwrap().push(e)));
        let ids = |cancelled: bool| -> Vec<u64> {
            seen.lock().unwrap().iter().filter_map(|e| match e {
                Event::Prompt { req_id, .. } if !cancelled => Some(*req_id),
                Event::PromptCancel { req_id } if cancelled => Some(*req_id),
                _ => None,
            }).collect()
        };
        let ask = |owner: &'static str| {
            let ui = ui.clone();
            tokio::spawn(async move { ui.ask(owner, "hostkey", json!({})).await })
        };
        let (a, b, c) = (ask("tab-a"), ask("tab-b"), ask("tab-c"));
        while ids(false).len() < 3 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        ui.cancel_for("tab-a");
        assert_eq!(a.await.unwrap(), None);
        assert_eq!(ids(true).len(), 1, "only the dialog of tab-a is closed");
        // Its task was aborted: the question is withdrawn too.
        b.abort();
        assert!(b.await.is_err());
        assert_eq!(ids(true).len(), 2);
        let last = *ids(false).iter().find(|id| !ids(true).contains(id)).unwrap();
        ui.reply(last, json!({ "value": "x" }));
        assert_eq!(c.await.unwrap(), Some(json!({ "value": "x" })));
        assert_eq!(ids(true).len(), 2, "an answered question is not cancelled");
        assert!(ui.pending.lock().unwrap().is_empty());
    }
}
