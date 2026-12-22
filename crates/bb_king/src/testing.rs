//! Support for tests, here and in host applications.

use crate::{Dialect, parse};

/// The number of steps parsing `source` takes.
///
/// The count depends only on the arguments, so a test can check that parsing is linear
/// without measuring time.
#[must_use]
pub fn parse_steps(source: &str, dialect: &Dialect) -> usize {
    parse(source, dialect).0.steps
}
