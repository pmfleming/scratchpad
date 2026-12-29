use crate::app::diagnostics;
use crate::app::domain::buffer::{BufferTextMetadata, SavedText};
use crate::app::domain::{
    BufferState, DiskFileState, DocumentSnapshot, EncodingSource, TextDocument, TextFormatMetadata,
};
use encoding_rs::Encoding;
use std::io;
use std::path::Path;
use std::time::UNIX_EPOCH;

mod compare;
pub(crate) use compare::COMPARE_LIMIT;
mod document_write;
pub(crate) use document_write::{ExpectedFile, is_changed_on_disk};
mod free_name;
mod observation;
mod read;
pub(crate) use read::ChosenEncoding;
#[cfg(test)]
mod tests;
mod write;

#[derive(Clone, Copy)]
pub(crate) struct EncodingOption {
    pub(crate) canonical_name: &'static str,
    pub(crate) label: &'static str,
}

pub(crate) const COMMON_TEXT_ENCODINGS: &[EncodingOption] = &[
    EncodingOption {
        canonical_name: "UTF-8",
        label: "UTF-8",
    },
    EncodingOption {
        canonical_name: "UTF-16LE",
        label: "UTF-16LE",
    },
    EncodingOption {
        canonical_name: "UTF-16BE",
        label: "UTF-16BE",
    },
    EncodingOption {
        canonical_name: "windows-1252",
        label: "Windows-1252 (ANSI)",
    },
    EncodingOption {
        canonical_name: "windows-1251",
        label: "Windows-1251",
    },
    EncodingOption {
        canonical_name: "windows-1250",
        label: "Windows-1250",
    },
    EncodingOption {
        canonical_name: "Shift_JIS",
        label: "Shift_JIS",
    },
    EncodingOption {
        canonical_name: "EUC-JP",
        label: "EUC-JP",
    },
    EncodingOption {
        canonical_name: "GBK",
        label: "GBK",
    },
    EncodingOption {
        canonical_name: "Big5",
        label: "Big5",
    },
    EncodingOption {
        canonical_name: "EUC-KR",
        label: "EUC-KR",
    },
];

pub struct FileService;

pub struct FileContent {
    pub document: TextDocument,
    pub format: TextFormatMetadata,
    pub(crate) text_metadata: BufferTextMetadata,
    pub(crate) decoded_digest: Option<String>,
    pub(crate) metadata_exact: bool,
}

/// A bounded, decoded prefix used to make the first editor viewport available
/// without ingesting the complete file into the piece tree.
pub struct FileVisibleWindow {
    pub text: String,
    pub file_size_bytes: u64,
    pub loaded_bytes: usize,
    pub(crate) encoding_name: String,
    pub(crate) has_bom: bool,
    #[cfg(test)]
    pub(crate) complete: bool,
}

impl FileService {
    pub fn read_disk_state(path: &Path) -> io::Result<DiskFileState> {
        let metadata = std::fs::metadata(path).inspect_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                return;
            }
            diagnostics::record_io_error(
                "read_disk_state",
                Some(path),
                "file_service::read_disk_state",
                &error,
            );
        })?;
        let modified_millis = metadata
            .modified()
            .ok()
            .and_then(|modified| modified.duration_since(UNIX_EPOCH).ok())
            .map(|duration| duration.as_millis() as u64);

        Ok(DiskFileState {
            modified_millis,
            len: metadata.len(),
        })
    }

    pub fn read_file(path: &Path) -> io::Result<FileContent> {
        Self::read_file_with_context(path, &super::chunk_store::ImportContext::default())
    }
    /// Stream a large UTF-8 file into its owning store with bounded pending text.
    pub fn read_file_in_store(
        path: &Path,
        store: super::chunk_store::ChunkStoreHandle,
    ) -> io::Result<FileContent> {
        Self::read_file_with_context(
            path,
            &super::chunk_store::ImportContext {
                store: Some(store),
                cancelled: None,
            },
        )
    }
    pub(crate) fn read_file_with_context(
        path: &Path,
        context: &super::chunk_store::ImportContext,
    ) -> io::Result<FileContent> {
        Self::read_file_in_encoding(path, None, context)
    }

    /// Reads `path` in the encoding chosen for it, or in the one found in it.
    fn read_file_in_encoding(
        path: &Path,
        chosen: Option<&ChosenEncoding>,
        context: &super::chunk_store::ImportContext,
    ) -> io::Result<FileContent> {
        context.check()?;
        let prefix = read::inspect_file_prefix(path, chosen).inspect_err(|error| {
            diagnostics::record_io_error(
                "read_file",
                Some(path),
                "file_service::read_file",
                &error,
            );
        })?;
        read::read_file_content(
            path,
            prefix.encoding,
            prefix.has_bom,
            prefix.encoding_source,
            context,
        )
        .inspect_err(|error| {
            diagnostics::record_io_error(
                "read_file",
                Some(path),
                "file_service::read_file",
                &error,
            );
        })
    }

    /// Decode at most `max_bytes` from the start of a file. This is the staged
    /// open boundary: callers can paint a first viewport while full hydration
    /// continues on a background lane.
    pub fn read_first_visible_window(
        path: &Path,
        max_bytes: usize,
    ) -> io::Result<FileVisibleWindow> {
        let prefix = read::inspect_file_prefix(path, None)?;
        read::read_first_visible_window(path, prefix.encoding, prefix.has_bom, max_bytes)
    }

    pub fn read_file_with_encoding(path: &Path, encoding_name: &str) -> io::Result<FileContent> {
        Self::read_file_with_encoding_context(
            path,
            encoding_name,
            &super::chunk_store::ImportContext::default(),
        )
    }
    pub(crate) fn read_file_with_encoding_context(
        path: &Path,
        encoding_name: &str,
        context: &super::chunk_store::ImportContext,
    ) -> io::Result<FileContent> {
        let prefix = read::inspect_file_prefix(path, None).inspect_err(|error| {
            diagnostics::record_io_error_with_details(
                "read_file_with_encoding",
                Some(path),
                "file_service::read_file_with_encoding",
                &error,
                [("encoding", encoding_name.to_owned())],
            );
        })?;
        read::read_file_content(
            path,
            resolve_encoding(encoding_name)?,
            prefix.has_bom,
            EncodingSource::ExplicitUserChoice,
            context,
        )
        .inspect_err(|error| {
            diagnostics::record_io_error_with_details(
                "read_file_with_encoding",
                Some(path),
                "file_service::read_file_with_encoding",
                &error,
                [("encoding", encoding_name.to_owned())],
            );
        })
    }

    pub(crate) fn canonical_encoding_name(encoding_name: &str) -> io::Result<String> {
        Ok(resolve_encoding(encoding_name)?.name().to_string())
    }

    /// Build the metadata-only representation used for large batches before
    /// inactive files are hydrated.
    #[must_use]
    pub(crate) fn build_cold_file_shell(
        path: &Path,
        disk_state: Option<DiskFileState>,
    ) -> BufferState {
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        let mut buffer = BufferState::new(name, String::new(), Some(path.to_path_buf()));
        buffer.sync_to_disk_state(disk_state);
        buffer
    }

    #[must_use]
    pub fn build_buffer_from_file_content(
        path: &Path,
        file_content: FileContent,
        disk_state: Option<DiskFileState>,
    ) -> BufferState {
        let digest = file_content.decoded_digest.clone().or_else(|| {
            disk_state
                .as_ref()
                .and_then(|_| file_content.document.try_content_digest().ok())
        });
        Self::build_buffer_with_digest(path, file_content, disk_state, digest)
    }

    /// An empty document for `path`, where no file is yet but one can be made.
    pub(crate) fn new_file_buffer(path: &Path) -> Option<BufferState> {
        let absent = std::fs::symlink_metadata(path)
            .is_err_and(|error| error.kind() == io::ErrorKind::NotFound);
        let path = std::path::absolute(path).ok()?;
        let names_a_folder = path
            .as_os_str()
            .to_string_lossy()
            .ends_with(std::path::is_separator);
        if !absent || names_a_folder || !path.parent()?.is_dir() {
            return None;
        }
        let name = path.file_name()?.to_string_lossy().into_owned();
        let mut buffer = BufferState::new(name, String::new(), Some(path));
        buffer.observed_disk_missing = true;
        Some(buffer)
    }

    fn build_buffer_with_digest(
        path: &Path,
        file_content: FileContent,
        disk_state: Option<DiskFileState>,
        digest: Option<String>,
    ) -> BufferState {
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        let FileContent {
            document,
            format,
            text_metadata,
            metadata_exact,
            ..
        } = file_content;
        let bytes = document.piece_tree().len_bytes();
        let mut buffer = BufferState::with_document_text_metadata_refresh_state(
            name,
            document,
            Some(path.to_path_buf()),
            format,
            text_metadata,
            !metadata_exact,
        );
        buffer.disk_state = disk_state;
        buffer.synchronise_with(digest.map(|digest| SavedText::new(digest, Some(bytes))));
        buffer
    }

    pub(crate) fn encoding_supports_bom(encoding_name: &str) -> io::Result<bool> {
        Ok(!write::bom_bytes(resolve_encoding(encoding_name)?).is_empty())
    }

    pub fn write_file_with_format(
        path: &Path,
        content: &str,
        format: &TextFormatMetadata,
    ) -> io::Result<()> {
        let mut bytes = Vec::with_capacity(content.len());
        write::write_content_to_writer(&mut bytes, content, format)?;
        write_document_bytes(path, &bytes).inspect_err(|error| {
            diagnostics::record_io_error_with_details(
                "write_file_with_format",
                Some(path),
                "file_service::write_file_with_format",
                &error,
                [("encoding", format.encoding_name.clone())],
            );
        })
    }

    pub fn write_snapshot_with_format(
        path: &Path,
        snapshot: &DocumentSnapshot,
        format: &TextFormatMetadata,
    ) -> io::Result<()> {
        Self::write_snapshot(path, snapshot, format, &ExpectedFile::Any)
    }

    /// [`Self::write_snapshot_with_format`], unless the file is not the
    /// `expected` one: then it is kept and [`is_changed_on_disk`] tells the
    /// error from others.
    pub(crate) fn write_snapshot(
        path: &Path,
        snapshot: &DocumentSnapshot,
        format: &TextFormatMetadata,
        expected: &ExpectedFile,
    ) -> io::Result<()> {
        // Before the work, and again when the text is ready to replace the file.
        expected.check(path)?;
        let write = |file: &mut std::fs::File| {
            write::write_snapshot_to_writer(file, snapshot, format)?;
            expected.check(path)
        };
        let written = if *expected == ExpectedFile::Missing {
            document_write::write_new_document_with(path, write)
        } else {
            document_write::write_document_with(path, write)
        };
        written.inspect_err(|error| {
            diagnostics::record_io_error_with_details(
                "write_snapshot_with_format",
                Some(path),
                "file_service::write_snapshot_with_format",
                &error,
                [("encoding", format.encoding_name.clone())],
            );
        })
    }

    pub fn write_file_with_bom(
        path: &Path,
        content: &str,
        encoding_name: &str,
        has_bom: bool,
    ) -> io::Result<()> {
        let format = TextFormatMetadata::detected(
            content,
            encoding_name.to_owned(),
            has_bom,
            EncodingSource::ExplicitUserChoice,
            false,
        );
        Self::write_file_with_format(path, content, &format)
    }

    /// Renames a file. Another one that has the name already is not replaced:
    /// the error is `AlreadyExists`.
    pub(crate) fn rename_path(from: &Path, to: &Path) -> io::Result<()> {
        let renamed = if free_name::is_recased(from, to) {
            std::fs::rename(from, to)
        } else {
            free_name::rename_to_free_name(from, to)
        };
        renamed.inspect_err(|error| {
            diagnostics::record_io_error_with_details(
                "rename_path",
                Some(from),
                "file_service::rename_path",
                &error,
                [("target_path", to.display().to_string())],
            );
        })
    }
}

#[cfg(target_os = "linux")]
fn write_document_bytes(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;

    document_write::write_document_with(path, |file| file.write_all(bytes))
}

#[cfg(not(target_os = "linux"))]
fn write_document_bytes(path: &Path, bytes: &[u8]) -> io::Result<()> {
    std::fs::write(path, bytes)
}

fn resolve_encoding(encoding_name: &str) -> io::Result<&'static Encoding> {
    Encoding::for_label(encoding_name.as_bytes()).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("Unsupported text encoding: {encoding_name}"),
        )
    })
}
