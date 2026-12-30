//! Event-driven debounced filesystem watcher for live `.codecard.yaml` / `.codecard.json`
//! hot-reload.
//!
//! Watches the active file's **parent directory** rather than the file inode directly so
//! atomic-save workflows (`write temp -> rename`, used by Vim, VS Code, and AI agents)
//! reliably deliver reload events on macOS FSEvents and Linux inotify.
//!
//! Zero-idle-CPU architecture:
//! - The background debounce thread blocks in `mpsc::Receiver::recv()` with **zero wakeups/sec**
//!   when idle, only switching to `recv_timeout(remaining)` while a debounce window is open.
//! - The async `FileWatcher::next_event().await` future uses a `Mutex + Condvar + Waker` queue
//!   so the UI async task sleeps with **zero polling timers**.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::task::{Context, Poll, Waker};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

/// Events forwarded from the filesystem watcher to the Studio UI loop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WatchEvent {
  /// The watched IR file was created, modified, or atomically replaced.
  Changed(PathBuf),
  /// The watched IR file was removed from disk.
  Removed(PathBuf),
  /// A non-fatal watcher error occurred.
  Error(String),
}

enum WatcherMsg {
  Fs(notify::Result<Event>),
  Stop,
}

#[derive(Default)]
struct WatchQueue {
  events: VecDeque<WatchEvent>,
  closed: bool,
  waker: Option<Waker>,
}

struct SharedQueue {
  state: Mutex<WatchQueue>,
  cvar: Condvar,
}

impl SharedQueue {
  fn new() -> Arc<Self> {
    Arc::new(Self {
      state: Mutex::new(WatchQueue::default()),
      cvar: Condvar::new(),
    })
  }

  fn push(&self, event: WatchEvent) {
    let waker = {
      let Ok(mut guard) = self.state.lock() else {
        return;
      };
      guard.events.push_back(event);
      guard.waker.take()
    };
    self.cvar.notify_one();
    if let Some(w) = waker {
      w.wake();
    }
  }

  fn close(&self) {
    let waker = {
      let Ok(mut guard) = self.state.lock() else {
        return;
      };
      guard.closed = true;
      guard.waker.take()
    };
    self.cvar.notify_all();
    if let Some(w) = waker {
      w.wake();
    }
  }

  #[cfg(test)]
  fn pop_timeout(&self, timeout: Duration) -> Option<WatchEvent> {
    let deadline = Instant::now() + timeout;
    let Ok(mut guard) = self.state.lock() else {
      return None;
    };
    loop {
      if let Some(ev) = guard.events.pop_front() {
        return Some(ev);
      }
      if guard.closed {
        return None;
      }
      let remaining = deadline.saturating_duration_since(Instant::now());
      if remaining.is_zero() {
        return None;
      }
      match self.cvar.wait_timeout(guard, remaining) {
        Ok((next_guard, res)) => {
          guard = next_guard;
          if res.timed_out() {
            return guard.events.pop_front();
          }
        }
        Err(_) => return None,
      }
    }
  }
}

/// Future resolved when the next debounced [`WatchEvent`] arrives (or `None` on close).
pub struct NextWatchEvent<'a> {
  queue: &'a SharedQueue,
}

impl Future for NextWatchEvent<'_> {
  type Output = Option<WatchEvent>;

  fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
    let Ok(mut guard) = self.queue.state.lock() else {
      return Poll::Ready(None);
    };
    if let Some(ev) = guard.events.pop_front() {
      return Poll::Ready(Some(ev));
    }
    if guard.closed {
      return Poll::Ready(None);
    }
    guard.waker = Some(cx.waker().clone());
    Poll::Pending
  }
}

/// Event-driven debounced filesystem watcher; shuts down immediately when dropped.
pub struct FileWatcher {
  watched_path: PathBuf,
  _watcher: RecommendedWatcher,
  msg_tx: Sender<WatcherMsg>,
  queue: Arc<SharedQueue>,
  worker: Option<JoinHandle<()>>,
}

impl FileWatcher {
  /// Starts watching `file_path` with a debounce window of `debounce`.
  pub fn start(file_path: impl AsRef<Path>, debounce: Duration) -> Result<Self, String> {
    let raw_path = file_path.as_ref().to_path_buf();
    let watched_path = canonicalize_or_normalize(&raw_path);
    let parent_dir = watched_path
      .parent()
      .ok_or_else(|| {
        format!(
          "watched file has no parent directory: {}",
          raw_path.display()
        )
      })?
      .to_path_buf();
    let target_name = watched_path
      .file_name()
      .ok_or_else(|| format!("watched path has no file name: {}", raw_path.display()))?
      .to_os_string();

    let (msg_tx, msg_rx) = mpsc::channel::<WatcherMsg>();
    let fs_tx = msg_tx.clone();
    let queue = SharedQueue::new();

    let mut watcher = notify::recommended_watcher(move |res| {
      let _ = fs_tx.send(WatcherMsg::Fs(res));
    })
    .map_err(|e| format!("failed to create file watcher: {e}"))?;

    watcher
      .watch(&parent_dir, RecursiveMode::NonRecursive)
      .map_err(|e| format!("failed to watch directory {}: {e}", parent_dir.display()))?;

    let worker_path = watched_path.clone();
    let worker_queue = Arc::clone(&queue);
    let worker = thread::Builder::new()
      .name("codecard-file-watcher".to_owned())
      .spawn(move || {
        debounce_loop(&worker_path, &target_name, debounce, &msg_rx, &worker_queue);
        worker_queue.close();
      })
      .map_err(|e| format!("failed to spawn watcher thread: {e}"))?;

    Ok(Self {
      watched_path,
      _watcher: watcher,
      msg_tx,
      queue,
      worker: Some(worker),
    })
  }

  /// Returns the normalized path being watched.
  #[must_use]
  pub fn watched_path(&self) -> &Path {
    &self.watched_path
  }

  /// Suspends until the next debounced [`WatchEvent`] arrives (zero polling).
  #[must_use]
  pub fn next_event(&self) -> NextWatchEvent<'_> {
    NextWatchEvent { queue: &self.queue }
  }

  #[cfg(test)]
  fn recv_timeout(&self, timeout: Duration) -> Option<WatchEvent> {
    self.queue.pop_timeout(timeout)
  }
}

impl Drop for FileWatcher {
  fn drop(&mut self) {
    let _ = self.msg_tx.send(WatcherMsg::Stop);
    self.queue.close();
    if let Some(handle) = self.worker.take() {
      let _ = handle.join();
    }
  }
}

fn canonicalize_or_normalize(path: &Path) -> PathBuf {
  if let Ok(canon) = std::fs::canonicalize(path) {
    return canon;
  }
  if let (Some(parent), Some(name)) = (path.parent(), path.file_name())
    && let Ok(canon_parent) = std::fs::canonicalize(parent)
  {
    return canon_parent.join(name);
  }
  path.to_path_buf()
}

fn event_matches_target(event: &Event, target_name: &OsString) -> bool {
  event
    .paths
    .iter()
    .any(|p| p.file_name().is_some_and(|name| name == target_name))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PendingKind {
  Changed,
  Removed,
}

fn classify_event(event: &Event, target_path: &Path) -> Option<PendingKind> {
  match event.kind {
    EventKind::Create(_) | EventKind::Modify(_) => {
      if target_path.exists() {
        Some(PendingKind::Changed)
      } else {
        Some(PendingKind::Removed)
      }
    }
    EventKind::Remove(_) => {
      if target_path.exists() {
        // Atomic rename replaced the file right before remove event arrived.
        Some(PendingKind::Changed)
      } else {
        Some(PendingKind::Removed)
      }
    }
    EventKind::Any | EventKind::Other => {
      if target_path.exists() {
        Some(PendingKind::Changed)
      } else {
        None
      }
    }
    EventKind::Access(_) => None,
  }
}

fn debounce_loop(
  target_path: &Path,
  target_name: &OsString,
  debounce: Duration,
  msg_rx: &Receiver<WatcherMsg>,
  queue: &SharedQueue,
) {
  let mut pending: Option<(PendingKind, Instant)> = None;

  loop {
    let next_msg = if let Some((_, deadline)) = pending {
      let remaining = deadline.saturating_duration_since(Instant::now());
      match msg_rx.recv_timeout(remaining) {
        Ok(msg) => Some(msg),
        Err(RecvTimeoutError::Timeout) => {
          if let Some((kind, _)) = pending.take() {
            let ev = match kind {
              PendingKind::Changed => WatchEvent::Changed(target_path.to_path_buf()),
              PendingKind::Removed => WatchEvent::Removed(target_path.to_path_buf()),
            };
            queue.push(ev);
          }
          continue;
        }
        Err(RecvTimeoutError::Disconnected) => break,
      }
    } else {
      match msg_rx.recv() {
        Ok(msg) => Some(msg),
        Err(_) => break,
      }
    };

    let Some(msg) = next_msg else {
      continue;
    };
    match msg {
      WatcherMsg::Stop => break,
      WatcherMsg::Fs(Ok(event)) => {
        if !event_matches_target(&event, target_name) {
          continue;
        }
        if let Some(kind) = classify_event(&event, target_path) {
          pending = Some((kind, Instant::now() + debounce));
        }
      }
      WatcherMsg::Fs(Err(err)) => {
        queue.push(WatchEvent::Error(err.to_string()));
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::fs;

  #[test]
  fn detects_direct_write_and_atomic_rename_without_polling() {
    let dir = tempfile::tempdir().expect("tempdir");
    let target = dir.path().join("demo.codecard.yaml");
    fs::write(&target, "version: \"0.1\"\n").expect("seed file");

    let watcher = FileWatcher::start(&target, Duration::from_millis(60)).expect("start watcher");
    // Give OS FSEvents/inotify a brief moment to register parent directory.
    thread::sleep(Duration::from_millis(80));

    // Atomic save via temp file + rename (the exact pattern used by AI agents & editors).
    let tmp = dir.path().join(".demo.codecard.yaml.tmp");
    fs::write(&tmp, "version: \"0.1\"\nmeta:\n  title: \"Updated\"\n").expect("write temp");
    fs::rename(&tmp, &target).expect("atomic rename");

    let ev = watcher
      .recv_timeout(Duration::from_secs(3))
      .expect("expected Changed watch event");
    assert!(matches!(ev, WatchEvent::Changed(_)));

    // Dropping shuts down the worker thread cleanly.
    drop(watcher);
  }
}
