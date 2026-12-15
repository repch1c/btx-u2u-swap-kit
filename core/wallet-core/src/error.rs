use std::fmt;

/// A stable, non-sensitive error code (same codes as the Python reference's `reject`).
/// Never carries an untrusted payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Reject(pub &'static str);

impl fmt::Display for Reject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for Reject {}
