//! Background thread running `/check` calls, so the UI loop never blocks on the network.
//!
//! The UI sends [`Request`]s and polls [`Response`]s with `try_recv()` once per frame.
//! Every request carries an `id`; the UI keeps only the response whose id matches its latest
//! request (stale answers are dropped by the caller).

use std::sync::mpsc::{Receiver, Sender};

use crate::api::{CheckOptions, CheckResponse, Client};

#[derive(Debug)]
pub enum Request {
    Check { id: u64, text: String },
}

#[derive(Debug)]
pub enum Response {
    Checked { id: u64, result: Result<CheckResponse, String> },
}

pub struct Worker {
    pub tx: Sender<Request>,
    pub rx: Receiver<Response>,
}

impl Worker {
    /// Spawn the thread. It exits when `tx` is dropped.
    pub fn spawn(client: Client, opts: CheckOptions) -> Self {
        let _ = (client, opts);
        todo!("step 3")
    }
}
