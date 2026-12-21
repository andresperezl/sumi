//! Stable error codes. Every error on the wire carries a code, a message, a fix hint, whether
//! retrying the same call can succeed, and optional structured details.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    ParseError,
    ProtocolMismatch,
    UnknownCommand,
    ValidationError,
    Unsupported,
    NotFound,
    AlreadyExists,
    InvalidState,
    PermissionDenied,
    HostError,
    HostCrashed,
    HostUnavailable,
    Timeout,
    ScriptError,
    ResourceLimit,
    IoError,
    SessionStopping,
    InternalError,
}

pub const EXIT_OK: i32 = 0;
pub const EXIT_FAILURE: i32 = 1;
pub const EXIT_USAGE: i32 = 2;
pub const EXIT_NOT_FOUND: i32 = 3;
pub const EXIT_PERMISSION: i32 = 4;
pub const EXIT_STATE: i32 = 5;
pub const EXIT_HOST: i32 = 6;

pub const EXIT_CODES: [(i32, &str); 7] = [
    (EXIT_OK, "ok"),
    (
        EXIT_FAILURE,
        "failure (script error, timeout, I/O, internal)",
    ),
    (
        EXIT_USAGE,
        "usage (bad JSON, unknown command, invalid params)",
    ),
    (EXIT_NOT_FOUND, "not found"),
    (EXIT_PERMISSION, "permission denied (confinement)"),
    (EXIT_STATE, "state or conflict"),
    (
        EXIT_HOST,
        "GIMP or Inkscape failed, crashed or is unavailable",
    ),
];

impl ErrorCode {
    pub const ALL: [ErrorCode; 18] = [
        Self::ParseError,
        Self::ProtocolMismatch,
        Self::UnknownCommand,
        Self::ValidationError,
        Self::Unsupported,
        Self::NotFound,
        Self::AlreadyExists,
        Self::InvalidState,
        Self::PermissionDenied,
        Self::HostError,
        Self::HostCrashed,
        Self::HostUnavailable,
        Self::Timeout,
        Self::ScriptError,
        Self::ResourceLimit,
        Self::IoError,
        Self::SessionStopping,
        Self::InternalError,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::ParseError => "PARSE_ERROR",
            Self::ProtocolMismatch => "PROTOCOL_MISMATCH",
            Self::UnknownCommand => "UNKNOWN_COMMAND",
            Self::ValidationError => "VALIDATION_ERROR",
            Self::Unsupported => "UNSUPPORTED",
            Self::NotFound => "NOT_FOUND",
            Self::AlreadyExists => "ALREADY_EXISTS",
            Self::InvalidState => "INVALID_STATE",
            Self::PermissionDenied => "PERMISSION_DENIED",
            Self::HostError => "HOST_ERROR",
            Self::HostCrashed => "HOST_CRASHED",
            Self::HostUnavailable => "HOST_UNAVAILABLE",
            Self::Timeout => "TIMEOUT",
            Self::ScriptError => "SCRIPT_ERROR",
            Self::ResourceLimit => "RESOURCE_LIMIT",
            Self::IoError => "IO_ERROR",
            Self::SessionStopping => "SESSION_STOPPING",
            Self::InternalError => "INTERNAL_ERROR",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.as_str() == s)
    }

    pub fn meaning(self) -> &'static str {
        match self {
            Self::ParseError => {
                "Malformed request: invalid JSON, a non-object payload or a frame over 32 MiB."
            }
            Self::ProtocolMismatch => "Client and daemon speak different protocol versions.",
            Self::UnknownCommand => "No command with that name is registered.",
            Self::ValidationError => {
                "Params failed the command's schema, or a handler rejected a value."
            }
            Self::Unsupported => {
                "The command exists but not for this session's backend (gimp vs inkscape) or not in this context (inside script.run)."
            }
            Self::NotFound => {
                "A named layer, element, snapshot, session, procedure or file does not exist."
            }
            Self::AlreadyExists => {
                "An output file or snapshot name already exists and overwrite was not requested."
            }
            Self::InvalidState => {
                "The session does not allow this now (no document open, nothing to undo, document busy)."
            }
            Self::PermissionDenied => {
                "Confinement refused the call: a path outside root, a refused PDB procedure or Inkscape action, an external reference."
            }
            Self::HostError => "GIMP or Inkscape reported an error while running the operation.",
            Self::HostCrashed => {
                "The GIMP or Inkscape process died. details.recovered says whether the document was restored from the last checkpoint."
            }
            Self::HostUnavailable => {
                "GIMP or Inkscape could not be started (missing binary, wrong version, startup timeout)."
            }
            Self::Timeout => {
                "The operation exceeded its time budget; script edits were rolled back."
            }
            Self::ScriptError => {
                "The script threw; its edits and file writes were rolled back (details.rolled_back). When a sumi command failed inside the script, details.cause holds that error and the CLI exits with the cause's status (e.g. NOT_FOUND -> 3); error.code stays SCRIPT_ERROR."
            }
            Self::ResourceLimit => "A memory, size or count limit was exceeded.",
            Self::IoError => "Reading or writing a file failed.",
            Self::SessionStopping => {
                "The session daemon is shutting down; the command did not run."
            }
            Self::InternalError => "A bug in sumi.",
        }
    }

    pub fn default_fix_hint(self) -> &'static str {
        match self {
            Self::ParseError => {
                "Send a JSON object; on the CLI pass --json '{...}' or --key value pairs."
            }
            Self::ProtocolMismatch => {
                "Save, then `sumi --session NAME session.close` and retry so a new daemon starts."
            }
            Self::UnknownCommand => "Run `sumi search <words>` or `sumi describe <command>`.",
            Self::ValidationError => "Run `sumi describe <command>` for the parameter schema.",
            Self::Unsupported => {
                "Check session.info backend; `sumi describe <command>` shows which backend it needs."
            }
            Self::NotFound => {
                "Run doc.inspect (or snapshot.list / session.list) to see what exists."
            }
            Self::AlreadyExists => "Choose a new path or name, or pass overwrite:true.",
            Self::InvalidState => {
                "Run session.info; open or create a document first with session.open or session.new."
            }
            Self::PermissionDenied => {
                "Keep paths under the script root; use the allowlisted commands listed by `sumi describe`."
            }
            Self::HostError => "Read details.host_message; check parameters against doc.inspect.",
            Self::HostCrashed => {
                "Run session.info; if details.recovered is false reopen your last saved file."
            }
            Self::HostUnavailable => "Run `sumi doctor`.",
            Self::Timeout => "Raise timeout_ms or split the work into smaller rounds.",
            Self::ScriptError => {
                "Fix the script using details.stack and details.logs; the document is unchanged."
            }
            Self::ResourceLimit => "Return less data or raise the named limit.",
            Self::IoError => "Check the path exists and is writable.",
            Self::SessionStopping => {
                "Retry after the session has stopped; it will start a new daemon."
            }
            Self::InternalError => "Report the error with the daemon log (session.info log_path).",
        }
    }

    pub fn default_retryable(self) -> bool {
        matches!(self, Self::SessionStopping | Self::HostCrashed)
    }

    pub fn exit_code(self) -> i32 {
        match self {
            Self::ParseError | Self::UnknownCommand | Self::ValidationError => EXIT_USAGE,
            Self::NotFound => EXIT_NOT_FOUND,
            Self::PermissionDenied => EXIT_PERMISSION,
            Self::Unsupported
            | Self::AlreadyExists
            | Self::InvalidState
            | Self::SessionStopping
            | Self::ProtocolMismatch => EXIT_STATE,
            Self::HostError | Self::HostCrashed | Self::HostUnavailable => EXIT_HOST,
            Self::Timeout
            | Self::ScriptError
            | Self::ResourceLimit
            | Self::IoError
            | Self::InternalError => EXIT_FAILURE,
        }
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The one error type used everywhere: on the wire, in the Backend trait and in scripts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SumiError {
    pub code: ErrorCode,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fix_hint: Option<String>,
    #[serde(default)]
    pub retryable: bool,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub details: Value,
}

pub type SumiResult<T> = Result<T, SumiError>;

impl SumiError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            fix_hint: Some(code.default_fix_hint().to_string()),
            retryable: code.default_retryable(),
            details: Value::Null,
        }
    }
    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.fix_hint = Some(hint.into());
        self
    }
    pub fn with_details(mut self, details: Value) -> Self {
        self.details = details;
        self
    }
    /// Merge one key into details (turning Null into an object).
    pub fn with_detail(mut self, key: &str, value: Value) -> Self {
        if !self.details.is_object() {
            self.details = Value::Object(Default::default());
        }
        self.details
            .as_object_mut()
            .unwrap()
            .insert(key.to_string(), value);
        self
    }
    pub fn retryable(mut self, r: bool) -> Self {
        self.retryable = r;
        self
    }

    pub fn parse(m: impl Into<String>) -> Self {
        Self::new(ErrorCode::ParseError, m)
    }
    pub fn validation(m: impl Into<String>) -> Self {
        Self::new(ErrorCode::ValidationError, m)
    }
    pub fn unknown_command(name: &str) -> Self {
        Self::new(
            ErrorCode::UnknownCommand,
            format!("unknown command '{name}'"),
        )
    }
    pub fn unsupported(m: impl Into<String>) -> Self {
        Self::new(ErrorCode::Unsupported, m)
    }
    pub fn not_found(m: impl Into<String>) -> Self {
        Self::new(ErrorCode::NotFound, m)
    }
    pub fn already_exists(m: impl Into<String>) -> Self {
        Self::new(ErrorCode::AlreadyExists, m)
    }
    pub fn invalid_state(m: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidState, m)
    }
    pub fn permission(m: impl Into<String>) -> Self {
        Self::new(ErrorCode::PermissionDenied, m)
    }
    pub fn host(m: impl Into<String>) -> Self {
        Self::new(ErrorCode::HostError, m)
    }
    pub fn host_crashed(m: impl Into<String>) -> Self {
        Self::new(ErrorCode::HostCrashed, m)
    }
    pub fn host_unavailable(m: impl Into<String>) -> Self {
        Self::new(ErrorCode::HostUnavailable, m)
    }
    pub fn timeout(m: impl Into<String>) -> Self {
        Self::new(ErrorCode::Timeout, m)
    }
    pub fn script(m: impl Into<String>) -> Self {
        Self::new(ErrorCode::ScriptError, m)
    }
    pub fn resource(m: impl Into<String>) -> Self {
        Self::new(ErrorCode::ResourceLimit, m)
    }
    pub fn io(m: impl Into<String>) -> Self {
        Self::new(ErrorCode::IoError, m)
    }
    pub fn internal(m: impl Into<String>) -> Self {
        Self::new(ErrorCode::InternalError, m)
    }
    /// Placeholder returned by scaffold stubs until their work package lands.
    pub fn not_implemented(what: &str) -> Self {
        Self::new(
            ErrorCode::InternalError,
            format!("not implemented yet: {what}"),
        )
    }
}

impl fmt::Display for SumiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for SumiError {}

impl From<std::io::Error> for SumiError {
    fn from(e: std::io::Error) -> Self {
        SumiError::io(e.to_string())
    }
}
