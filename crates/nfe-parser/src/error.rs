use thiserror::Error;

/// Per-file errors. The batch continues even when one file fails.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ParseError {
    #[error("malformed XML: {0}")]
    InvalidXml(String),

    #[error("unsupported document type (root <{0}>)")]
    UnsupportedType(String),

    #[error("document has no authorization protocol or is not in authorized status")]
    NotAuthorized,

    #[error("document issued in the test environment, without fiscal value")]
    TestDocument,

    #[error("invalid access key: {0}")]
    InvalidAccessKey(String),

    #[error("missing required field: {0}")]
    MissingField(&'static str),

    #[error("invalid value in field {field}: {value}")]
    InvalidField { field: &'static str, value: String },
}

impl ParseError {
    /// Stable code shown in the import summary.
    pub fn code(&self) -> &'static str {
        match self {
            ParseError::InvalidXml(_) => "INVALID_XML",
            ParseError::UnsupportedType(_) => "UNSUPPORTED_TYPE",
            ParseError::NotAuthorized => "NOT_AUTHORIZED",
            ParseError::TestDocument => "TEST_DOCUMENT",
            ParseError::InvalidAccessKey(_) => "INVALID_ACCESS_KEY",
            ParseError::MissingField(_) => "MISSING_FIELD",
            ParseError::InvalidField { .. } => "INVALID_FIELD",
        }
    }
}
