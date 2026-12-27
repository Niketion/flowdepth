//! Error and result types for the persistent market-data cache.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CacheEnqueueError {
    Full,
    BudgetFull,
    Closed,
    StaleEpoch,
}

/// Classification of a stored cache record that exists but cannot be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CacheInvalidKind {
    /// Malformed header, checksum mismatch, decode failure, or trailing bytes.
    Corrupt,
    /// Stored payload or record schema does not match `CACHE_SCHEMA`.
    SchemaMismatch { found: u64, expected: u64 },
    /// Stored dataset key does not match the requested key.
    KeyMismatch,
    /// Stored bucket start does not match the requested bucket.
    BucketMismatch { found: u64, expected: u64 },
}

impl CacheInvalidKind {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Corrupt => "Corrupt",
            Self::SchemaMismatch { .. } => "SchemaMismatch",
            Self::KeyMismatch => "KeyMismatch",
            Self::BucketMismatch { .. } => "BucketMismatch",
        }
    }
}

/// Result of one validated cache record lookup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CacheRecord<T> {
    Found(T),
    Missing,
    Invalid { kind: CacheInvalidKind },
}

/// A real redb/storage failure. It is never converted into `Missing` or `Invalid`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CacheStorageError {
    operation: &'static str,
    message: String,
}

impl CacheStorageError {
    pub(crate) fn new(operation: &'static str, message: impl Into<String>) -> Self {
        Self {
            operation,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for CacheStorageError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}: {}", self.operation, self.message)
    }
}

/// Typed failure modes for asynchronous cache reads so callers can tell an
/// empty result from a storage, queue, or worker failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CacheReadError {
    QueueSaturated,
    WorkerUnavailable,
    WorkerFailed,
    CacheUnavailable,
    Storage(CacheStorageError),
}

impl CacheReadError {
    pub(crate) fn label(&self) -> &'static str {
        match self {
            Self::QueueSaturated => "QueueSaturated",
            Self::WorkerUnavailable => "WorkerUnavailable",
            Self::WorkerFailed => "WorkerFailed",
            Self::CacheUnavailable => "CacheUnavailable",
            Self::Storage(_) => "Storage",
        }
    }
}
