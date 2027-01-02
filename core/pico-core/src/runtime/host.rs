use crate::config::AppSettings;
use crate::core_manager::Status;
use crate::profiles::ChangeEvent as ProfileChangeEvent;
use crate::runtime::tray::TraySnapshot;
use crate::sysproxy_mgr::SysProxyStatus;
use serde::Serialize;
use std::sync::Arc;

/// Non-blocking typed stream sink replacing Tauri `Channel<T>`.
/// Returns `Ok(())` when accepted, `Err(())` when closed/terminated.
pub struct StreamSink<T: Send + 'static> {
    sender: Arc<dyn Fn(T) -> bool + Send + Sync>,
    on_close: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl<T: Send + 'static> Clone for StreamSink<T> {
    fn clone(&self) -> Self {
        Self {
            sender: Arc::clone(&self.sender),
            on_close: self.on_close.clone(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamClosed;

impl<T: Send + 'static> StreamSink<T> {
    pub fn new(sender: impl Fn(T) -> bool + Send + Sync + 'static) -> Self {
        Self {
            sender: Arc::new(sender),
            on_close: None,
        }
    }

    pub fn with_close(
        sender: impl Fn(T) -> bool + Send + Sync + 'static,
        on_close: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        Self {
            sender: Arc::new(sender),
            on_close: Some(Arc::new(on_close)),
        }
    }

    pub fn send(&self, value: T) -> Result<(), StreamClosed> {
        if (self.sender)(value) {
            Ok(())
        } else {
            Err(StreamClosed)
        }
    }

    pub fn close(&self) {
        if let Some(cb) = &self.on_close {
            cb();
        }
    }
}

/// Typed host event stream emitted by `pico-core` to the native macOS shell (or test harness).
/// Never carries secrets, socket paths, or raw credentials.
#[derive(Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum HostEvent {
    CoreStateChanged {
        status: Status,
    },
    ProfilesUpdated {
        change: ProfileChangeEvent,
    },
    SysProxyStateChanged {
        status: SysProxyStatus,
    },
    SettingsChanged {
        settings: AppSettings,
        #[serde(rename = "loginItemIntent")]
        login_item_intent: Option<bool>,
        #[serde(rename = "appearanceChanged")]
        appearance_changed: bool,
    },
    TraySnapshotUpdated {
        snapshot: TraySnapshot,
    },
    IconCacheInvalidated {
        epoch: u64,
    },
    ShutdownVetoed {
        reason: String,
        #[serde(rename = "sysproxyRestored")]
        sysproxy_restored: bool,
        #[serde(rename = "tunReleased")]
        tun_released: bool,
    },
}

pub type HostEventSink = Arc<dyn Fn(HostEvent) + Send + Sync>;

pub fn noop_host_sink() -> HostEventSink {
    Arc::new(|_| {})
}
