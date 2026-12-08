//! Background thread running `/check` calls, so the UI loop never blocks on the network.
//!
//! The UI sends [`Request`]s and polls [`Response`]s with `try_recv()` once per frame.
//! Every request carries an `id`; the UI keeps only the response whose id matches its latest
//! request (stale answers are dropped by the caller).

use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use crate::api::{CheckOptions, CheckResponse, Client};

#[derive(Debug)]
pub enum Request {
    Check { id: u64, text: String },
}

#[derive(Debug)]
pub enum Response {
    Checked {
        id: u64,
        result: Result<CheckResponse, String>,
    },
}

pub struct Worker {
    pub tx: Sender<Request>,
    pub rx: Receiver<Response>,
}

impl Worker {
    /// Spawn the thread. It exits when `tx` is dropped.
    pub fn spawn(client: Client, opts: CheckOptions) -> Self {
        let (req_tx, req_rx) = mpsc::channel::<Request>();
        let (resp_tx, resp_rx) = mpsc::channel::<Response>();
        thread::spawn(move || {
            run(req_rx, resp_tx, |text| {
                client.check(text, &opts).map_err(|e| format!("{e:#}"))
            });
        });
        Worker {
            tx: req_tx,
            rx: resp_rx,
        }
    }
}

/// Request loop, separated from [`Worker::spawn`] so it can be tested with a fake `check`.
///
/// Before each check, pending requests are drained and only the newest one is kept: older
/// requests are stale. Returns when the request sender is dropped or the response receiver is gone.
fn run<F>(rx: Receiver<Request>, tx: Sender<Response>, mut check: F)
where
    F: FnMut(&str) -> Result<CheckResponse, String>,
{
    while let Ok(mut req) = rx.recv() {
        while let Ok(newer) = rx.try_recv() {
            req = newer;
        }
        let Request::Check { id, text } = req;
        let result = check(&text);
        if tx.send(Response::Checked { id, result }).is_err() {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> CheckResponse {
        serde_json::from_str(include_str!("../tests/fixtures/check_emoji.json"))
            .expect("fixture parses as CheckResponse")
    }

    fn check(id: u64, text: &str) -> Request {
        Request::Check {
            id,
            text: text.to_string(),
        }
    }

    #[test]
    fn request_yields_response_with_same_id() {
        let (req_tx, req_rx) = mpsc::channel();
        let (resp_tx, resp_rx) = mpsc::channel();
        let handle = thread::spawn(move || run(req_rx, resp_tx, |_| Ok(fixture())));

        req_tx.send(check(7, "hello")).unwrap();
        match resp_rx.recv().unwrap() {
            Response::Checked { id, result } => {
                assert_eq!(id, 7);
                assert!(result.is_ok());
            }
        }
        drop(req_tx);
        handle.join().unwrap();
    }

    #[test]
    fn queued_requests_are_coalesced_to_the_newest() {
        // All three requests are queued before the thread runs, so the first recv sees them all.
        let (req_tx, req_rx) = mpsc::channel();
        let (resp_tx, resp_rx) = mpsc::channel();
        req_tx.send(check(1, "a")).unwrap();
        req_tx.send(check(2, "ab")).unwrap();
        req_tx.send(check(3, "abc")).unwrap();
        drop(req_tx);

        let mut seen = Vec::new();
        run(req_rx, resp_tx, |text| {
            seen.push(text.to_string());
            Ok(fixture())
        });

        assert_eq!(seen, vec!["abc".to_string()]);
        let ids: Vec<u64> = resp_rx
            .try_iter()
            .map(|Response::Checked { id, .. }| id)
            .collect();
        assert_eq!(ids, vec![3]);
    }

    #[test]
    fn dropping_sender_ends_the_thread() {
        let (req_tx, req_rx) = mpsc::channel::<Request>();
        let (resp_tx, _resp_rx) = mpsc::channel();
        let handle = thread::spawn(move || run(req_rx, resp_tx, |_| Ok(fixture())));
        drop(req_tx);
        handle.join().expect("thread exits cleanly");
    }

    #[test]
    fn dropped_response_receiver_ends_the_thread() {
        let (req_tx, req_rx) = mpsc::channel();
        let (resp_tx, resp_rx) = mpsc::channel();
        drop(resp_rx);
        req_tx.send(check(1, "x")).unwrap();
        let handle = thread::spawn(move || run(req_rx, resp_tx, |_| Ok(fixture())));
        handle.join().expect("thread exits cleanly");
        drop(req_tx);
    }
}
