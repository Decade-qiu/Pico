use serde::Serialize;

#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PicoStatus {
    Ok = 0,
    Accepted = 1,
    InvalidArg = -1,
    InvalidHandle = -2,
    AlreadyInitialized = -3,
    InstanceBusy = -4,
    UseDevIsolated = -5,
    UnsafeDataDir = -6,
    ShuttingDown = -7,
    NotStarted = -8,
    ShutdownRequired = -9,
    BusinessError = -10,
    Cancelled = -11,
    InternalPanic = -12,
    Hidden = -13,
    Stale = -14,
    AbiMismatch = -15,
    RuntimeError = -16,
}

impl PicoStatus {
    pub fn as_i32(self) -> i32 {
        self as i32
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FfiErrorEnvelope {
    pub code: String,
    pub status: i32,
}

/// Map a core business error string into a structured FFI status and canonical code
/// without leaking raw configs, URLs, or credentials.
pub fn classify_core_error(err: &str) -> (PicoStatus, String) {
    let trimmed = err.trim();
    let status = match trimmed {
        "instance_busy" => PicoStatus::InstanceBusy,
        "use_make_dev_isolated" => PicoStatus::UseDevIsolated,
        "unsafe_data_directory" => PicoStatus::UnsafeDataDir,
        "shutting_down" | "already_shutdown" => PicoStatus::ShuttingDown,
        "shutdown_required_before_destroy" => PicoStatus::ShutdownRequired,
        "hidden" => PicoStatus::Hidden,
        "stale" => PicoStatus::Stale,
        "cancelled" => PicoStatus::Cancelled,
        _ => PicoStatus::BusinessError,
    };
    let code = sanitize_error_code(trimmed);
    (status, code)
}

/// Preserve structured short error codes verbatim while bounding/cleaning freeform messages.
pub fn sanitize_error_code(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "unknown_error".to_string();
    }
    let clean: String = trimmed
        .chars()
        .take(256)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    clean
}

pub fn encode_error_payload(status: PicoStatus, code: &str) -> Vec<u8> {
    serde_json::to_vec(&FfiErrorEnvelope {
        code: sanitize_error_code(code),
        status: status.as_i32(),
    })
    .unwrap_or_else(|_| b"{\"code\":\"encode_error\",\"status\":-16}".to_vec())
}
