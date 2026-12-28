use crate::i18n::tr;
use std::io::{Error, ErrorKind};

/// A short, translated explanation of a system error.
pub fn io_error(e: &Error) -> String {
    match e.kind() {
        ErrorKind::NotFound => tr("file or folder not found").into(),
        ErrorKind::PermissionDenied => tr("permission denied").into(),
        ErrorKind::AlreadyExists => tr("it already exists").into(),
        ErrorKind::StorageFull => tr("the disk is full").into(),
        ErrorKind::ReadOnlyFilesystem => tr("the disk is read-only").into(),
        _ => e.to_string(),
    }
}
