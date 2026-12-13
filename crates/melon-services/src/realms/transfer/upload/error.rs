//! `RealmsUploadException` and its subclasses, `ContentV2UploadException` among them.

use crate::realms::message::RealmsMessage;
use crate::realms::unit::Unit;
use std::fmt;

/// `ContentV2UploadException.Error`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ContentV2Error {
    /// `SESSION_CREATE_FAILED`.
    SessionCreateFailed,
    /// `INVALID_SESSION_RESPONSE`.
    InvalidSessionResponse,
    /// `INVALID_ARCHIVE`.
    InvalidArchive,
    /// `FILE_TOO_LARGE`.
    FileTooLarge,
    /// `UNSUPPORTED_ARCHIVE_FORMAT`.
    UnsupportedArchiveFormat,
    /// `BLOCK_UPLOAD_UNSUPPORTED`.
    BlockUploadUnsupported,
    /// `SINGLE_UPLOAD_FAILED`.
    SingleUploadFailed,
    /// `BLOCK_UPLOAD_FAILED`.
    BlockUploadFailed,
    /// `BLOCK_LIST_FAILED`.
    BlockListFailed,
    /// `COMPLETE_FAILED`.
    CompleteFailed,
    /// `RENEW_FAILED`.
    RenewFailed,
    /// `PROCESSING_FAILED`.
    ProcessingFailed,
    /// `UNEXPECTED_PROCESSING_STATUS`.
    UnexpectedProcessingStatus,
}

impl ContentV2Error {
    /// `name()`, the exception's message.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::SessionCreateFailed => "SESSION_CREATE_FAILED",
            Self::InvalidSessionResponse => "INVALID_SESSION_RESPONSE",
            Self::InvalidArchive => "INVALID_ARCHIVE",
            Self::FileTooLarge => "FILE_TOO_LARGE",
            Self::UnsupportedArchiveFormat => "UNSUPPORTED_ARCHIVE_FORMAT",
            Self::BlockUploadUnsupported => "BLOCK_UPLOAD_UNSUPPORTED",
            Self::SingleUploadFailed => "SINGLE_UPLOAD_FAILED",
            Self::BlockUploadFailed => "BLOCK_UPLOAD_FAILED",
            Self::BlockListFailed => "BLOCK_LIST_FAILED",
            Self::CompleteFailed => "COMPLETE_FAILED",
            Self::RenewFailed => "RENEW_FAILED",
            Self::ProcessingFailed => "PROCESSING_FAILED",
            Self::UnexpectedProcessingStatus => "UNEXPECTED_PROCESSING_STATUS",
        }
    }

    /// `translationKey`.
    #[must_use]
    pub fn translation_key(self) -> &'static str {
        match self {
            Self::SessionCreateFailed => "mco.upload.error.session_create_failed",
            Self::InvalidSessionResponse => "mco.upload.error.invalid_session_response",
            Self::InvalidArchive => "mco.upload.error.invalid_archive",
            Self::FileTooLarge => "mco.upload.error.file_too_large",
            Self::UnsupportedArchiveFormat => "mco.upload.error.unsupported_archive_format",
            Self::BlockUploadUnsupported => "mco.upload.error.block_upload_unsupported",
            Self::SingleUploadFailed => "mco.upload.error.single_upload_failed",
            Self::BlockUploadFailed => "mco.upload.error.block_upload_failed",
            Self::BlockListFailed => "mco.upload.error.block_list_failed",
            Self::CompleteFailed => "mco.upload.error.complete_failed",
            Self::RenewFailed => "mco.upload.error.renew_failed",
            Self::ProcessingFailed => "mco.upload.error.processing_failed",
            Self::UnexpectedProcessingStatus => "mco.upload.error.unexpected_processing_status",
        }
    }
}

/// `RealmsUploadException`: why a world upload stopped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RealmsUploadError {
    /// `RealmsUploadCanceledException`.
    Canceled,
    /// `RealmsUploadFailedException`: the service's error or another failure's message.
    Failed(RealmsMessage),
    /// `RealmsUploadTooLargeException`: the packed world passed `size_limit` bytes.
    TooLarge {
        /// `sizeLimit`.
        size_limit: u64,
    },
    /// `RealmsUploadWorldNotClosedException`.
    WorldNotClosed,
    /// `ContentV2UploadException`.
    ContentV2(ContentV2Error),
}

impl RealmsUploadError {
    /// `RealmsUploadFailedException(String)`.
    #[must_use]
    pub fn failed(message: impl Into<String>) -> Self {
        Self::Failed(RealmsMessage::literal(message))
    }

    /// `getStatusMessage`: the line under the upload screen's title, if any.
    #[must_use]
    pub fn status_message(&self) -> Option<RealmsMessage> {
        match self {
            Self::Canceled => Some(RealmsMessage::translatable("mco.upload.cancelled")),
            Self::Failed(message) => Some(RealmsMessage::translatable_with(
                "mco.upload.failed",
                vec![message.clone()],
            )),
            Self::TooLarge { .. } => None,
            Self::WorldNotClosed => Some(RealmsMessage::translatable("mco.upload.close.failure")),
            Self::ContentV2(error) => Some(RealmsMessage::translatable_with(
                "mco.upload.failed",
                vec![RealmsMessage::translatable(error.translation_key())],
            )),
        }
    }

    /// `getErrorMessages`: the error screen's lines, if any.
    #[must_use]
    pub fn error_messages(&self) -> Option<Vec<RealmsMessage>> {
        match self {
            Self::TooLarge { size_limit } => Some(vec![
                RealmsMessage::translatable("mco.upload.failed.too_big.title"),
                RealmsMessage::translatable_with(
                    "mco.upload.failed.too_big.description",
                    vec![RealmsMessage::literal(Unit::human_readable_in(
                        *size_limit,
                        Unit::largest(*size_limit),
                    ))],
                ),
            ]),
            _ => None,
        }
    }

    /// Whether this is [`Self::Canceled`].
    #[must_use]
    pub fn is_canceled(&self) -> bool {
        matches!(self, Self::Canceled)
    }
}

impl From<ContentV2Error> for RealmsUploadError {
    fn from(error: ContentV2Error) -> Self {
        Self::ContentV2(error)
    }
}

impl fmt::Display for RealmsUploadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Canceled => f.write_str("upload cancelled"),
            Self::Failed(message) => write!(f, "upload failed: {message}"),
            Self::TooLarge { size_limit } => write!(f, "world is larger than {size_limit} bytes"),
            Self::WorldNotClosed => f.write_str("the Realm's world wasn't closed"),
            Self::ContentV2(error) => f.write_str(error.name()),
        }
    }
}

impl std::error::Error for RealmsUploadError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages() {
        let error = RealmsUploadError::from(ContentV2Error::RenewFailed);
        assert_eq!(error.to_string(), "RENEW_FAILED");
        assert_eq!(
            error.status_message(),
            Some(RealmsMessage::translatable_with(
                "mco.upload.failed",
                vec![RealmsMessage::translatable("mco.upload.error.renew_failed")]
            ))
        );
        let too_large = RealmsUploadError::TooLarge {
            size_limit: 5_368_709_120,
        };
        assert_eq!(too_large.status_message(), None);
        let lines = too_large.error_messages().unwrap();
        assert_eq!(
            lines[1],
            RealmsMessage::translatable_with(
                "mco.upload.failed.too_big.description",
                vec![RealmsMessage::literal("5.0 GB")]
            )
        );
        assert!(RealmsUploadError::Canceled.is_canceled());
    }
}
