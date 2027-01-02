//! The main window owns capture. A visible page only owns a cursor into the ring.
//! One outstanding read doubles as acknowledgement, so a suspended WebView cannot
//! build an unbounded Tauri channel backlog.
use super::transport::Endpoint;
use futures_util::StreamExt;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::{collections::VecDeque, sync::Arc, time::Duration};
use tokio::sync::{watch, Notify};
use tokio_tungstenite::tungstenite::{Error, Message};

const MAX_ROWS: usize = 1000;
const MAX_BYTES: usize = 512 * 1024;
const MAX_LINE: usize = 4096;
const BATCH: Duration = Duration::from_millis(100);

#[derive(Deserialize)]
struct Wire<'a> {
    #[serde(rename = "type")]
    level: &'a str,
    #[serde(borrow)]
    payload: std::borrow::Cow<'a, str>,
}

#[derive(Clone, Serialize)]
pub struct Entry {
    seq: u64,
    time: i64,
    level: &'static str,
    kind: &'static str,
    payload: Option<String>,
    reason: Option<&'static str>,
}

impl Entry {
    fn bytes(&self) -> usize {
        std::mem::size_of::<Self>() + self.payload.as_ref().map_or(0, String::capacity)
    }
}

fn clean_payload(line: &str) -> Option<String> {
    let mut end = line.len().min(MAX_LINE);
    while end > 0 && !line.is_char_boundary(end) {
        end -= 1;
    }
    let cleaned: String = line[..end]
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        None
    } else if trimmed.len() == cleaned.len() {
        Some(cleaned)
    } else {
        Some(trimmed.to_owned())
    }
}

fn parse_entry(bytes: &[u8]) -> Option<(Entry, bool)> {
    let wire = serde_json::from_slice::<Wire>(bytes).ok()?;
    let level = match wire.level {
        "debug" => "debug",
        "info" => "info",
        "warning" | "warn" => "warning",
        "error" => "error",
        "fatal" => "fatal",
        _ => return None,
    };
    let line = wire.payload.as_ref();
    let kind = match line.split_ascii_whitespace().next() {
        Some("[TCP]") => "TCP",
        Some("[UDP]") => "UDP",
        Some("[DNS]") => "DNS",
        Some("[Rule]") => "Rule",
        Some("[Provider]") => "Provider",
        Some("[Sniffer]") => "Sniffer",
        Some("[TUN]") => "TUN",
        _ => "Mihomo",
    };
    let truncated = line.len() > MAX_LINE;
    let payload = clean_payload(line);
    let reason = if !truncated && !line.contains(['\n', '\r']) {
        [
            "connection refused",
            "connection reset by peer",
            "no such host",
            "network is unreachable",
            "context deadline exceeded",
            "i/o timeout",
            "address already in use",
            "permission denied",
            "using DIRECT",
            "using REJECT",
        ]
        .into_iter()
        .find(|reason| line.ends_with(reason))
    } else {
        None
    };
    Some((
        Entry {
            seq: 0,
            time: chrono::Utc::now().timestamp_millis(),
            level,
            kind,
            payload,
            reason,
        },
        truncated,
    ))
}

#[derive(Default, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
enum Status {
    #[default]
    Off,
    Waiting,
    Connecting,
    Live,
    Retrying,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    Start,
    Stop,
    Clear,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
pub struct Cursor {
    epoch: u64,
    view: u64,
    revision: u64,
    seq: u64,
}

#[derive(Serialize)]
pub struct Batch {
    pub cursor: Cursor,
    status: Status,
    first: u64,
    snapshot: bool,
    dropped: u64,
    truncated: u64,
    entries: Vec<Entry>,
}

#[derive(Default)]
struct State {
    active_view: Option<u64>,
    next_view: u64,
    revision: u64,
    seq: u64,
    status: Status,
    rows: VecDeque<Entry>,
    bytes: usize,
    dropped: u64,
    truncated: u64,
    private: bool,
    epoch: u64,
    worker: Option<tokio::task::JoinHandle<()>>,
}

impl State {
    fn clear(&mut self) {
        self.rows.clear();
        self.bytes = 0;
        self.dropped = 0;
        self.truncated = 0;
    }

    fn stop(&mut self) {
        self.epoch += 1;
        self.status = Status::Off;
        if let Some(task) = self.worker.take() {
            task.abort();
        }
    }

    fn append(&mut self, row: Option<(Entry, bool)>) {
        let Some((mut entry, truncated)) = row else {
            self.dropped += 1;
            return;
        };
        self.truncated += u64::from(truncated);
        self.seq += 1;
        entry.seq = self.seq;
        self.bytes += entry.bytes();
        self.rows.push_back(entry);
        while self.rows.len() > MAX_ROWS || self.bytes > MAX_BYTES {
            self.bytes -= self.rows.pop_front().unwrap().bytes();
            self.dropped += 1;
        }
    }

    fn batch(&self, after: Option<u64>) -> Batch {
        let first = self.rows.front().map_or(self.seq + 1, |row| row.seq);
        let snapshot = after.is_none_or(|seq| seq < first - 1 || seq > self.seq);
        let skip = if snapshot {
            0
        } else {
            (after.unwrap() + 1 - first) as usize
        };
        Batch {
            cursor: Cursor {
                epoch: self.epoch,
                view: self.next_view,
                revision: self.revision,
                seq: self.seq,
            },
            status: self.status,
            first,
            snapshot,
            dropped: self.dropped,
            truncated: self.truncated,
            entries: self
                .rows
                .range(skip..)
                .map(|row| {
                    let mut entry = row.clone();
                    if self.private {
                        entry.payload = None;
                    }
                    entry
                })
                .collect(),
        }
    }
}

#[derive(Default)]
pub struct Logs {
    state: Mutex<State>,
    changed: Notify,
    cancel_batch: Notify,
    // abort() schedules cancellation. Do not open a replacement until the old
    // socket has actually been dropped, including a rapid stop/start.
    exclusive: tokio::sync::Mutex<()>,
}

impl Logs {
    pub fn new(private: bool) -> Arc<Self> {
        let logs = Arc::new(Self::default());
        logs.state.lock().private = private;
        logs
    }

    pub fn privacy(&self, private: bool) {
        let mut state = self.state.lock();
        if state.private != private {
            state.private = private;
            state.revision += 1;
            self.changed.notify_waiters();
        }
    }

    pub fn open_view(&self) -> Batch {
        let mut state = self.state.lock();
        state.next_view += 1;
        state.active_view = Some(state.next_view);
        self.invalidate_reads();
        state.batch(None)
    }

    pub fn detach(&self, view: Option<u64>) {
        let mut state = self.state.lock();
        if view.is_none() || state.active_view == view {
            state.active_view = None;
            self.invalidate_reads();
        }
    }

    pub fn close(&self) {
        let mut state = self.state.lock();
        state.stop();
        state.clear();
        state.active_view = None;
        self.invalidate_reads();
    }

    fn invalidate_reads(&self) {
        self.cancel_batch.notify_waiters();
        self.changed.notify_waiters();
    }

    pub fn control(
        self: &Arc<Self>,
        cursor: Cursor,
        action: Action,
        endpoint: &watch::Sender<Option<Endpoint>>,
    ) -> Option<Batch> {
        let rt = tokio::runtime::Handle::current();
        self.control_on(&rt, cursor, action, endpoint)
    }

    pub fn control_on(
        self: &Arc<Self>,
        rt: &tokio::runtime::Handle,
        cursor: Cursor,
        action: Action,
        endpoint: &watch::Sender<Option<Endpoint>>,
    ) -> Option<Batch> {
        let mut state = self.state.lock();
        if state.active_view != Some(cursor.view) {
            return None;
        }
        match action {
            Action::Start if state.worker.is_none() => {
                state.epoch += 1;
                state.status = Status::Connecting;
                state.worker = Some(rt.spawn(self.clone().run(state.epoch, endpoint.subscribe())));
            }
            Action::Start => {}
            Action::Stop => {
                state.stop();
                self.cancel_batch.notify_waiters();
            }
            Action::Clear => state.clear(),
        }
        state.revision += 1;
        self.changed.notify_waiters();
        Some(state.batch(Some(cursor.seq)))
    }

    pub async fn next(&self, cursor: Cursor) -> Option<Batch> {
        let cancelled = self.cancel_batch.notified();
        tokio::pin!(cancelled);
        cancelled.as_mut().enable();
        loop {
            let notified = self.changed.notified();
            tokio::pin!(notified);
            {
                let state = self.state.lock();
                if state.active_view != Some(cursor.view)
                    || state.epoch != cursor.epoch
                    || state.status == Status::Off
                {
                    return None;
                }
                if state.revision != cursor.revision {
                    break;
                }
                notified.as_mut().enable();
            }
            notified.await;
        }
        tokio::select! {
            _ = cancelled => return None,
            _ = tokio::time::sleep(BATCH) => {}
        }
        let state = self.state.lock();
        (state.active_view == Some(cursor.view) && state.epoch == cursor.epoch)
            .then(|| state.batch(Some(cursor.seq)))
    }

    fn update(&self, epoch: u64, change: impl FnOnce(&mut State)) -> bool {
        let mut state = self.state.lock();
        if epoch != state.epoch {
            return false;
        }
        change(&mut state);
        state.revision += 1;
        if state.active_view.is_some() {
            self.changed.notify_waiters();
        }
        true
    }

    async fn run(self: Arc<Self>, epoch: u64, mut endpoints: watch::Receiver<Option<Endpoint>>) {
        let _exclusive = self.exclusive.lock().await;
        loop {
            let endpoint = endpoints.borrow_and_update().clone();
            let session = async {
                let Some(endpoint) = endpoint else {
                    self.update(epoch, |s| s.status = Status::Waiting);
                    return std::future::pending::<()>().await;
                };
                let mut delay = 1;
                loop {
                    if !self.update(epoch, |s| s.status = Status::Connecting) {
                        return;
                    }
                    if let Ok(mut frames) = endpoint.logs().await {
                        if !self.update(epoch, |s| s.status = Status::Live) {
                            return;
                        }
                        let mut count = 0;
                        while let Some(message) = frames.next().await {
                            let bytes = match message {
                                Ok(Message::Text(text)) => text.into_bytes(),
                                Ok(Message::Binary(bytes)) => bytes,
                                Ok(Message::Close(_)) => break,
                                Ok(_) => continue,
                                Err(Error::Capacity(_)) => {
                                    self.update(epoch, |s| s.dropped += 1);
                                    break;
                                }
                                Err(_) => break,
                            };
                            let row = parse_entry(&bytes);
                            if !self.update(epoch, |s| s.append(row)) {
                                return;
                            }
                            delay = 1;
                            count += 1;
                            if count % 64 == 0 {
                                tokio::task::yield_now().await;
                            }
                        }
                    }
                    if !self.update(epoch, |s| s.status = Status::Retrying) {
                        return;
                    }
                    tokio::time::sleep(Duration::from_secs(delay)).await;
                    delay = (delay * 2).min(30);
                }
            };
            tokio::select! {
                biased;
                result = endpoints.changed() => if result.is_err() { return; },
                _ = session => return,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::SinkExt;
    use tokio::{net::TcpListener, time::timeout};

    fn frame(payload: &str) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({"type":"info","payload":payload})).unwrap()
    }

    #[test]
    fn preserves_native_payload_and_redacts_only_while_privacy_mode_is_enabled() {
        let raw = "[TCP] 127.0.0.1:54321(curl) --> test.invalid:80 match DomainSuffix(test.invalid) using Proxy[HK-01]";
        let (entry, truncated) = parse_entry(&frame(raw)).unwrap();
        assert!(!truncated);
        assert_eq!(entry.kind, "TCP");
        assert_eq!(entry.payload.as_deref(), Some(raw));

        let dns = "[DNS] cache hit example.invalid --> [198.51.100.1] A";
        let (dns_entry, _) = parse_entry(&frame(dns)).unwrap();
        assert_eq!(dns_entry.kind, "DNS");
        assert_eq!(dns_entry.payload.as_deref(), Some(dns));

        let (multiline, _) = parse_entry(&frame("[Rule] line1\nline2\tcol")).unwrap();
        assert_eq!(multiline.payload.as_deref(), Some("[Rule] line1 line2 col"));

        let (direct_entry, _) =
            parse_entry(&frame("[TCP] 127.0.0.1:0 --> secret.test:443 using DIRECT")).unwrap();
        assert_eq!(direct_entry.reason, Some("using DIRECT"));

        assert!(parse_entry(b"not json").is_none());
        let (long_entry, truncated) = parse_entry(&frame(&"x".repeat(MAX_LINE + 10))).unwrap();
        assert!(truncated);
        assert_eq!(long_entry.payload.as_ref().map(String::len), Some(MAX_LINE));
    }

    #[test]
    fn slow_consumer_resyncs_at_row_and_byte_limits_and_restores_after_privacy() {
        let logs = Logs::new(false);
        let initial = logs.open_view();
        let mut s = logs.state.lock();
        let data = frame("[UDP] 127.0.0.1:0 --> test.invalid:443 using DIRECT");
        for _ in 0..1200 {
            s.append(parse_entry(&data));
        }
        let full = s.batch(Some(initial.cursor.seq));
        assert!(full.snapshot);
        assert_eq!(full.entries.len(), MAX_ROWS);
        assert_eq!(full.dropped, 200);
        s.append(parse_entry(&data));
        let delta = s.batch(Some(full.cursor.seq));
        assert!(!delta.snapshot);
        assert_eq!(delta.entries.len(), 1);
        assert_eq!(delta.first, full.first + 1);
        let large = frame(&format!(
            "[TCP] 127.0.0.1:0 --> {}invalid:443 using DIRECT",
            "a.".repeat(500)
        ));
        for _ in 0..1200 {
            s.append(parse_entry(&large));
        }
        assert!(s.bytes <= MAX_BYTES && s.rows.len() < MAX_ROWS);
        drop(s);
        logs.privacy(true);
        let redacted = logs.open_view();
        assert!(redacted.entries.iter().all(|row| row.payload.is_none()));
        assert!(!serde_json::to_string(&redacted)
            .unwrap()
            .contains("invalid:443"));
        logs.privacy(false);
        let restored = logs.open_view();
        assert!(restored.entries.iter().all(|row| row.payload.is_some()));
    }

    #[tokio::test]
    async fn stopping_cancels_pending_batch_and_reconnect() {
        let logs = Logs::new(false);
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let endpoint = watch::channel(Some(Endpoint::external(url, String::new()).unwrap())).0;
        let initial = logs.open_view();
        let start = logs
            .control(initial.cursor, Action::Start, &endpoint)
            .unwrap();
        let (socket, _) = timeout(Duration::from_secs(3), listener.accept())
            .await
            .unwrap()
            .unwrap();
        drop(socket);
        timeout(Duration::from_secs(3), async {
            while logs.state.lock().status != Status::Retrying {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        let read = logs.next(start.cursor);
        tokio::pin!(read);
        assert!(timeout(Duration::ZERO, &mut read).await.is_err());
        let stopped = logs.control(start.cursor, Action::Stop, &endpoint).unwrap();
        assert!(read.await.is_none());
        assert!(logs.next(stopped.cursor).await.is_none());
        assert!(timeout(Duration::from_millis(1100), listener.accept())
            .await
            .is_err());
    }

    #[tokio::test]
    async fn window_owns_one_socket_across_views_and_rejects_late_messages() {
        let logs = Logs::new(false);
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let endpoint = watch::channel(Some(Endpoint::external(url, String::new()).unwrap())).0;
        let mut batch = logs.open_view();
        assert!(batch.status == Status::Off && logs.state.lock().worker.is_none());
        for round in 0..20 {
            let cursor = batch.cursor;
            for _ in 0..2 {
                logs.control(cursor, Action::Start, &endpoint).unwrap();
            }
            let epoch = logs.state.lock().epoch;
            let (stream, _) = timeout(Duration::from_secs(3), listener.accept())
                .await
                .unwrap()
                .unwrap();
            let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
            logs.detach(Some(cursor.view));
            socket
                .send(Message::Binary(frame(
                    "[TCP] 127.0.0.1:0 --> test.invalid:443 using DIRECT",
                )))
                .await
                .unwrap();
            timeout(Duration::from_secs(3), async {
                while logs.state.lock().rows.is_empty() {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
            batch = logs.open_view();
            logs.detach(Some(cursor.view));
            assert_eq!(batch.entries.len(), 1);
            assert!(logs.control(cursor, Action::Stop, &endpoint).is_none());
            if round == 0 {
                assert!(timeout(BATCH * 2, logs.next(batch.cursor)).await.is_err());
                socket
                    .send(Message::Binary(frame("[DNS] query")))
                    .await
                    .unwrap();
                let update = timeout(Duration::from_secs(3), logs.next(batch.cursor))
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(update.entries.len(), 1);
                assert!(!update.snapshot);
            }
            let cleared = logs
                .control(batch.cursor, Action::Clear, &endpoint)
                .unwrap();
            assert!(cleared.entries.is_empty() && cleared.status == Status::Live);
            if round % 2 == 0 {
                logs.control(cleared.cursor, Action::Stop, &endpoint)
                    .unwrap();
            } else {
                logs.close();
                assert!(logs
                    .control(cleared.cursor, Action::Start, &endpoint)
                    .is_none());
            }
            assert!(!logs.update(epoch, |s| s.status = Status::Live));
            batch = logs.open_view();
            assert!(batch.status == Status::Off && logs.state.lock().worker.is_none());
            let closed = timeout(Duration::from_secs(2), socket.next())
                .await
                .unwrap();
            assert!(!matches!(
                closed,
                Some(Ok(Message::Text(_) | Message::Binary(_)))
            ));
        }
        assert!(timeout(Duration::from_millis(1100), listener.accept())
            .await
            .is_err());
    }
}
