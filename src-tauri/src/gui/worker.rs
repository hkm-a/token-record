//! 后台刷新线程：定时扫描本地会话与网络用量，合并为快照推给 UI，
//! 避免在 UI 线程做磁盘 IO；窗口隐藏时暂停轮询。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use token_record_lib::core::types::SnapshotOutput;

const POLL_INTERVAL: Duration = Duration::from_secs(2);

pub enum WorkerCmd {
    RefreshNow,
    Reset { reply: Sender<Result<(), String>> },
}

pub enum WorkerEvent {
    Snapshot(SnapshotOutput),
    ResetDone(Result<(), String>),
}

pub struct Worker {
    pub tx: Sender<WorkerCmd>,
    pub rx: Receiver<WorkerEvent>,
    pub active: Arc<AtomicBool>,
}

impl Worker {
    pub fn set_active(&self, active: bool) {
        self.active.store(active, Ordering::Relaxed);
    }

    pub fn refresh_now(&self) {
        let _ = self.tx.send(WorkerCmd::RefreshNow);
    }

    pub fn reset(&self, reply: Sender<Result<(), String>>) {
        let _ = self.tx.send(WorkerCmd::Reset { reply });
    }
}

pub fn spawn(ctx: egui::Context) -> Worker {
    let (cmd_tx, cmd_rx) = mpsc::channel::<WorkerCmd>();
    let (evt_tx, evt_rx) = mpsc::channel::<WorkerEvent>();
    let active = Arc::new(AtomicBool::new(true));
    let active_thread = active.clone();

    let _ = std::thread::Builder::new()
        .name("tr-refresh".into())
        .spawn(move || {
            let mut next_refresh = Instant::now();
            loop {
                let active_now = active_thread.load(Ordering::Relaxed);
                let now = Instant::now();
                if active_now && now >= next_refresh {
                    let out = token_record_lib::refresh();
                    let _ = evt_tx.send(WorkerEvent::Snapshot(out));
                    ctx.request_repaint();
                    next_refresh = Instant::now() + POLL_INTERVAL;
                }
                let wait = if active_now {
                    next_refresh.saturating_duration_since(Instant::now())
                } else {
                    Duration::from_millis(400)
                };
                match cmd_rx.recv_timeout(wait) {
                    Ok(WorkerCmd::RefreshNow) => {
                        let out = token_record_lib::refresh();
                        let _ = evt_tx.send(WorkerEvent::Snapshot(out));
                        ctx.request_repaint();
                        next_refresh = Instant::now() + POLL_INTERVAL;
                    }
                    Ok(WorkerCmd::Reset { reply }) => {
                        let result = token_record_lib::reset_recording_baseline();
                        let _ = reply.send(result.clone());
                        let _ = evt_tx.send(WorkerEvent::ResetDone(result));
                        ctx.request_repaint();
                        let out = token_record_lib::refresh();
                        let _ = evt_tx.send(WorkerEvent::Snapshot(out));
                        ctx.request_repaint();
                        next_refresh = Instant::now() + POLL_INTERVAL;
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        });

    Worker {
        tx: cmd_tx,
        rx: evt_rx,
        active,
    }
}
