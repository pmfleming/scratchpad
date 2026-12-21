use std::fmt;

#[derive(Debug)]
pub(super) struct UnsupportedSchema {
    pub(crate) version: i64,
    pub(crate) application: i64,
}

impl fmt::Display for UnsupportedSchema {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "This session uses format version {}; this build needs version {} (application ID {:#x}).",
            self.version,
            super::SCHEMA_VERSION,
            self.application
        )
    }
}
impl std::error::Error for UnsupportedSchema {}
