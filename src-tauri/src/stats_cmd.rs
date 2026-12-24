//! Server Stats for an SSH Session (ADR 0012, M4-07): one sampling loop per Session, paused
//! while its Pane is hidden, gone with the Session.

use std::collections::HashMap;
use std::sync::Mutex;

use tauri::State;
use tauri::ipc::Channel;
use terminax_core::ssh::{self, Link};
use terminax_core::stats::{self, Event};
use tokio::sync::oneshot;

use crate::Sessions;
use crate::vault_cmd::CmdResult;

struct Run {
    link: Link,
    events: Channel<Event>,
    /// Set while the loop runs; taken to stop it.
    stop: Option<oneshot::Sender<()>>,
}

impl Run {
    fn start(&mut self) {
        let (tx, rx) = oneshot::channel();
        let events = self.events.clone();
        ssh::runtime().spawn(stats::run(self.link.clone(), rx, move |e| {
            let _ = events.send(e);
        }));
        self.stop = Some(tx);
    }

    fn pause(&mut self) {
        if let Some(s) = self.stop.take() {
            let _ = s.send(());
        }
    }
}

/// By SSH Session id.
#[derive(Default)]
pub struct StatsRuns(Mutex<HashMap<u32, Run>>);

impl StatsRuns {
    pub fn stop(&self, session_id: u32) {
        if let Some(mut r) = self.0.lock().unwrap().remove(&session_id) {
            r.pause();
        }
    }
}

/// Start sampling the Session's server; events arrive on `on_event`. Replaces a loop already
/// running for it.
#[tauri::command]
pub fn stats_start(
    sessions: State<'_, Sessions>,
    runs: State<'_, StatsRuns>,
    session_id: u32,
    on_event: Channel<Event>,
) -> CmdResult<()> {
    let link = sessions
        .links
        .lock()
        .unwrap()
        .get(&session_id)
        .map(|(l, _)| l.clone())
        .ok_or("Server Stats need an SSH Session")?;
    runs.stop(session_id);
    let mut run = Run {
        link,
        events: on_event,
        stop: None,
    };
    run.start();
    runs.0.lock().unwrap().insert(session_id, run);
    Ok(())
}

/// Stop the loop on the server, keeping what is needed to resume it.
#[tauri::command]
pub fn stats_pause(runs: State<'_, StatsRuns>, session_id: u32) {
    if let Some(r) = runs.0.lock().unwrap().get_mut(&session_id) {
        r.pause();
    }
}

#[tauri::command]
pub fn stats_resume(runs: State<'_, StatsRuns>, session_id: u32) {
    if let Some(r) = runs.0.lock().unwrap().get_mut(&session_id)
        && r.stop.is_none()
    {
        r.start();
    }
}

/// The Pane closed or turned Server Stats off: nothing is kept.
#[tauri::command]
pub fn stats_stop(runs: State<'_, StatsRuns>, session_id: u32) {
    runs.stop(session_id);
}
