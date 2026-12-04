//! Backend-agnostic bound parameters and query results shared across
//! MySQL, SQLite, and PostgreSQL drivers.

/// Backend-agnostic bound parameter.
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub enum DbParam {
    Null,
    Int(i64),
    Bytes(Vec<u8>),
    Text(String),
}

impl From<&[u8]> for DbParam {
    fn from(b: &[u8]) -> Self {
        Self::Bytes(b.to_vec())
    }
}

impl From<Vec<u8>> for DbParam {
    fn from(b: Vec<u8>) -> Self {
        Self::Bytes(b)
    }
}

impl From<&str> for DbParam {
    fn from(s: &str) -> Self {
        Self::Text(s.to_owned())
    }
}

impl From<String> for DbParam {
    fn from(s: String) -> Self {
        Self::Text(s)
    }
}

impl From<i64> for DbParam {
    fn from(n: i64) -> Self {
        Self::Int(n)
    }
}

/// Backend-agnostic query result matching `RawOutcome`.
#[allow(dead_code)]
#[derive(Debug, Clone, Default)]
pub struct QueryOutcome {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Option<Vec<u8>>>>,
    pub has_result_set: bool,
    pub affected: u64,
    pub insert_id: u64,
    pub found_rows: Option<u64>,
}
