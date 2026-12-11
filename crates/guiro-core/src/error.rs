use std::fmt;

use serde::{Deserialize, Serialize};

use crate::node::Node;
use crate::render::label;
use crate::wire::wire_enum;

/// Error codes and exit statuses of contracts.md §6.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    Internal,
    Usage,
    NotFound,
    Ambiguous,
    Unsupported,
    PermissionDenied,
    Timeout,
    Stale,
    Disabled,
    PortInUse,
    /// HTTP only (§10.2); the CLI never produces it, hence the shared exit 1.
    Forbidden,
}

impl ErrorCode {
    #[must_use]
    pub fn exit_code(self) -> i32 {
        match self {
            ErrorCode::Internal => 1,
            ErrorCode::Usage => 2,
            ErrorCode::NotFound => 3,
            ErrorCode::Ambiguous => 4,
            ErrorCode::Unsupported => 5,
            ErrorCode::PermissionDenied => 6,
            ErrorCode::Timeout => 7,
            ErrorCode::Stale => 8,
            ErrorCode::Disabled => 9,
            ErrorCode::PortInUse => 10,
            ErrorCode::Forbidden => 1,
        }
    }
}

wire_enum!(ErrorCode);

/// The single error type of hangui. Serializes to the §6 JSON body
/// (`{"error":…,"message":…,"fix":…}`); `Display` is the one-line form.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Error {
    #[serde(rename = "error")]
    pub code: ErrorCode,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix: Option<String>,
    /// `ambiguous`: §5-style paths of everything that matched.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub candidates: Option<Vec<String>>,
    /// `timeout`: the last error seen before the deadline (§10.4).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cause: Option<Box<Error>>,
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            fix: None,
            candidates: None,
            cause: None,
        }
    }

    #[must_use]
    pub fn with_fix(mut self, fix: impl Into<String>) -> Self {
        self.fix = Some(fix.into());
        self
    }

    #[must_use]
    pub fn with_cause(mut self, cause: Error) -> Self {
        self.cause = Some(Box::new(cause));
        self
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Internal, message)
    }

    pub fn usage(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Usage, message)
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::NotFound, message)
    }

    pub fn ambiguous(message: impl Into<String>, candidates: Vec<String>) -> Self {
        let mut err = Self::new(ErrorCode::Ambiguous, message);
        err.candidates = Some(candidates);
        err
    }

    pub fn unsupported(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Unsupported, message)
    }

    pub fn stale(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Stale, message)
    }

    /// §4/§9: acting on a node without `enabled` is an error, never "ok" (D9).
    pub fn disabled(node: &Node, action: &str) -> Self {
        Self::new(
            ErrorCode::Disabled,
            format!(
                "{} is not enabled, `{action}` was not performed",
                label(node.role, node.name.as_deref())
            ),
        )
        .with_fix("wait for the element to become enabled, or pick another one")
    }

    #[must_use]
    pub fn exit_code(&self) -> i32 {
        self.code.exit_code()
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for Error {}

impl From<serde_json::Error> for Error {
    fn from(err: serde_json::Error) -> Self {
        Self::internal(err.to_string())
    }
}
