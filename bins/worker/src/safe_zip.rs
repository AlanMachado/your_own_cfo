//! Defensive ZIP reading: the uploaded file is untrusted.
//!
//! Limits are checked twice: up front against the central directory (cheap, catches most
//! abuse) and again while reading, against the bytes actually decompressed (the directory
//! can lie).

use std::io::{Cursor, Read};

use bytes::Bytes;
use zip::ZipArchive;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ZipLimits {
    /// Size of the ZIP itself.
    pub max_zip_bytes: u64,
    pub max_entries: usize,
    /// Decompressed size of a single file.
    pub max_entry_bytes: u64,
    /// Decompressed size of all files together.
    pub max_total_bytes: u64,
    /// Decompressed ÷ compressed above which an entry is treated as a zip bomb.
    pub max_ratio: u64,
}

impl Default for ZipLimits {
    fn default() -> Self {
        ZipLimits {
            max_zip_bytes: 200 * 1024 * 1024,
            max_entries: 20_000,
            max_entry_bytes: 5 * 1024 * 1024,
            max_total_bytes: 2 * 1024 * 1024 * 1024,
            max_ratio: 200,
        }
    }
}

/// The whole ZIP is refused; nothing in it is imported after this point.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ZipRejected {
    TooLarge(u64),
    NotAZip(String),
    TooManyEntries(usize),
    TotalTooLarge,
    SuspiciousCompression(String),
}

impl ZipRejected {
    pub fn code(&self) -> &'static str {
        match self {
            ZipRejected::NotAZip(_) => "INVALID_ZIP",
            ZipRejected::SuspiciousCompression(_) => "SUSPICIOUS_COMPRESSION",
            ZipRejected::TooLarge(_)
            | ZipRejected::TooManyEntries(_)
            | ZipRejected::TotalTooLarge => "LIMIT_EXCEEDED",
        }
    }

    pub fn message(&self) -> String {
        match self {
            ZipRejected::TooLarge(size) => format!("ZIP has {size} bytes, above the limit"),
            ZipRejected::NotAZip(e) => format!("not a valid ZIP: {e}"),
            ZipRejected::TooManyEntries(n) => format!("ZIP has {n} files, above the limit"),
            ZipRejected::TotalTooLarge => "decompressed content above the limit".into(),
            ZipRejected::SuspiciousCompression(name) => {
                format!("{name}: compression ratio typical of a zip bomb")
            }
        }
    }
}

/// One file inside the ZIP.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZipItem {
    pub name: String,
    pub data: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Next {
    Item(ZipItem),
    /// This file is skipped; the others go on.
    FileError {
        name: String,
        code: &'static str,
        message: String,
    },
    /// Stop: the rest of the ZIP is refused.
    Rejected(ZipRejected),
}

pub struct SafeZip {
    archive: ZipArchive<Cursor<Bytes>>,
    limits: ZipLimits,
    index: usize,
    total_read: u64,
}

impl SafeZip {
    pub fn open(bytes: Bytes, limits: ZipLimits) -> Result<Self, ZipRejected> {
        let size = bytes.len() as u64;
        if size > limits.max_zip_bytes {
            return Err(ZipRejected::TooLarge(size));
        }
        let mut archive =
            ZipArchive::new(Cursor::new(bytes)).map_err(|e| ZipRejected::NotAZip(e.to_string()))?;
        if archive.len() > limits.max_entries {
            return Err(ZipRejected::TooManyEntries(archive.len()));
        }

        let mut declared_total: u64 = 0;
        for i in 0..archive.len() {
            let entry = archive
                .by_index_raw(i)
                .map_err(|e| ZipRejected::NotAZip(e.to_string()))?;
            declared_total = declared_total.saturating_add(entry.size());
            if is_bomb(entry.size(), entry.compressed_size(), &limits) {
                let name = entry
                    .name()
                    .map(|n| n.into_owned())
                    .unwrap_or_else(|_| format!("#{i}"));
                return Err(ZipRejected::SuspiciousCompression(name));
            }
        }
        if declared_total > limits.max_total_bytes {
            return Err(ZipRejected::TotalTooLarge);
        }

        Ok(SafeZip {
            archive,
            limits,
            index: 0,
            total_read: 0,
        })
    }

    /// Next file to import. Directories and operating-system clutter are skipped silently.
    pub fn next_entry(&mut self) -> Option<Next> {
        while self.index < self.archive.len() {
            let i = self.index;
            self.index += 1;

            let mut file = match self.archive.by_index(i) {
                Ok(f) => f,
                Err(e) => {
                    return Some(Next::FileError {
                        name: format!("#{i}"),
                        code: "INVALID_ZIP_ENTRY",
                        message: e.to_string(),
                    });
                }
            };
            let name = match file.name() {
                Ok(n) => n.into_owned(),
                Err(e) => {
                    return Some(Next::FileError {
                        name: format!("#{i}"),
                        code: "INVALID_ZIP_ENTRY",
                        message: e.to_string(),
                    });
                }
            };
            if file.is_dir() || is_clutter(&name) {
                continue;
            }

            let mut data = Vec::new();
            let read = (&mut file)
                .take(self.limits.max_entry_bytes + 1)
                .read_to_end(&mut data);
            if let Err(e) = read {
                return Some(Next::FileError {
                    name,
                    code: "INVALID_ZIP_ENTRY",
                    message: e.to_string(),
                });
            }

            self.total_read += data.len() as u64;
            if self.total_read > self.limits.max_total_bytes {
                return Some(Next::Rejected(ZipRejected::TotalTooLarge));
            }
            if data.len() as u64 > self.limits.max_entry_bytes {
                return Some(Next::FileError {
                    name,
                    code: "LIMIT_EXCEEDED",
                    message: "file above the per-file size limit".into(),
                });
            }
            return Some(Next::Item(ZipItem { name, data }));
        }
        None
    }
}

fn is_bomb(size: u64, compressed: u64, limits: &ZipLimits) -> bool {
    const SMALL: u64 = 1024 * 1024;
    size > SMALL && size > compressed.max(1).saturating_mul(limits.max_ratio)
}

/// Files that archivers add on their own and that are not documents.
fn is_clutter(name: &str) -> bool {
    let base = name.rsplit('/').next().unwrap_or(name);
    name.starts_with("__MACOSX/")
        || base.starts_with("._")
        || base == ".DS_Store"
        || base == "Thumbs.db"
        || base == "desktop.ini"
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    fn build_zip(files: &[(&str, &[u8])]) -> Bytes {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, content) in files {
            writer
                .start_file(*name, SimpleFileOptions::default())
                .expect("start file");
            writer.write_all(content).expect("write");
        }
        Bytes::from(writer.finish().expect("finish").into_inner())
    }

    fn collect(zip: &mut SafeZip) -> Vec<Next> {
        std::iter::from_fn(|| zip.next_entry()).collect()
    }

    #[test]
    fn reads_files_and_skips_clutter() {
        let bytes = build_zip(&[
            ("notas/a.xml", b"<a/>"),
            ("__MACOSX/notas/._a.xml", b"junk"),
            ("notas/.DS_Store", b"junk"),
            ("b.xml", b"<b/>"),
        ]);
        let mut zip = SafeZip::open(bytes, ZipLimits::default()).expect("opens");
        let names: Vec<String> = collect(&mut zip)
            .into_iter()
            .map(|n| match n {
                Next::Item(item) => item.name,
                other => panic!("unexpected {other:?}"),
            })
            .collect();
        assert_eq!(names, ["notas/a.xml", "b.xml"]);
    }

    #[test]
    fn rejects_non_zip() {
        let error = SafeZip::open(Bytes::from_static(b"not a zip"), ZipLimits::default())
            .err()
            .expect("rejected");
        assert_eq!(error.code(), "INVALID_ZIP");
    }

    #[test]
    fn rejects_zip_above_size_limit() {
        let limits = ZipLimits {
            max_zip_bytes: 10,
            ..ZipLimits::default()
        };
        let error = SafeZip::open(build_zip(&[("a.xml", b"<a/>")]), limits)
            .err()
            .expect("rejected");
        assert_eq!(error, ZipRejected::TooLarge(error_size(&error)));
    }

    fn error_size(e: &ZipRejected) -> u64 {
        match e {
            ZipRejected::TooLarge(s) => *s,
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn rejects_too_many_entries() {
        let limits = ZipLimits {
            max_entries: 2,
            ..ZipLimits::default()
        };
        let bytes = build_zip(&[("a", b"1"), ("b", b"2"), ("c", b"3")]);
        assert_eq!(
            SafeZip::open(bytes, limits).err(),
            Some(ZipRejected::TooManyEntries(3))
        );
    }

    #[test]
    fn rejects_zip_bomb() {
        // 8 MB of zeros compresses to a few kilobytes.
        let zeros = vec![0u8; 8 * 1024 * 1024];
        let bytes = build_zip(&[("bomb.xml", &zeros)]);
        let error = SafeZip::open(bytes, ZipLimits::default())
            .err()
            .expect("rejected");
        assert_eq!(error.code(), "SUSPICIOUS_COMPRESSION");
    }

    #[test]
    fn single_oversized_file_is_skipped_not_fatal() {
        let limits = ZipLimits {
            max_entry_bytes: 4,
            ..ZipLimits::default()
        };
        let bytes = build_zip(&[("big.xml", b"<too-big/>"), ("ok.xml", b"<a/>")]);
        let mut zip = SafeZip::open(bytes, limits).expect("opens");
        let results = collect(&mut zip);
        assert!(matches!(
            &results[0],
            Next::FileError {
                code: "LIMIT_EXCEEDED",
                ..
            }
        ));
        assert!(matches!(&results[1], Next::Item(item) if item.name == "ok.xml"));
    }

    #[test]
    fn rejects_declared_total_above_limit() {
        let limits = ZipLimits {
            max_total_bytes: 6,
            ..ZipLimits::default()
        };
        let bytes = build_zip(&[("a.xml", b"<aaaa/>"), ("b.xml", b"<b/>")]);
        assert_eq!(
            SafeZip::open(bytes, limits).err(),
            Some(ZipRejected::TotalTooLarge)
        );
    }
}
