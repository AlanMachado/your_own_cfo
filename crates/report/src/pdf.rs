//! A closed typst environment: one template, one data file and the bundled fonts. No file
//! system, network, packages or clock, so the output depends only on what is passed in.

use std::path::PathBuf;
use std::sync::LazyLock;

use typst::diag::{FileError, FileResult, SourceDiagnostic};
use typst::foundations::{Bytes, Datetime, Duration, Smart};
use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::{Library, LibraryExt, World};
use typst_layout::PagedDocument;
use typst_pdf::PdfOptions;

use crate::ReportError;

struct Environment {
    library: LazyHash<Library>,
    book: LazyHash<FontBook>,
    fonts: Vec<Font>,
}

/// Parsing the fonts takes most of the start-up time, so it happens once.
static ENVIRONMENT: LazyLock<Environment> = LazyLock::new(|| {
    let files: [&'static [u8]; 2] = [
        include_bytes!("../fonts/IBMPlexSans-Regular.ttf"),
        include_bytes!("../fonts/IBMPlexSans-SemiBold.ttf"),
    ];
    let fonts: Vec<Font> = files
        .into_iter()
        .flat_map(|data| Font::iter(Bytes::new(data)))
        .collect();
    Environment {
        library: LazyHash::new(Library::default()),
        book: LazyHash::new(FontBook::from_fonts(&fonts)),
        fonts,
    }
});

struct ReportWorld {
    template: Source,
    data_id: FileId,
    data: Bytes,
}

impl World for ReportWorld {
    fn library(&self) -> &LazyHash<Library> {
        &ENVIRONMENT.library
    }

    fn book(&self) -> &LazyHash<FontBook> {
        &ENVIRONMENT.book
    }

    fn main(&self) -> FileId {
        self.template.id()
    }

    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.template.id() {
            Ok(self.template.clone())
        } else {
            Err(not_found(id))
        }
    }

    fn file(&self, id: FileId) -> FileResult<Bytes> {
        if id == self.data_id {
            Ok(self.data.clone())
        } else {
            Err(not_found(id))
        }
    }

    fn font(&self, index: usize) -> Option<Font> {
        ENVIRONMENT.fonts.get(index).cloned()
    }

    /// Dates come from the data, never from the clock.
    fn today(&self, _offset: Option<Duration>) -> Option<Datetime> {
        None
    }
}

fn not_found(id: FileId) -> FileError {
    FileError::NotFound(PathBuf::from(id.get().vpath().get_without_slash()))
}

fn file_id(name: &str) -> Result<FileId, ReportError> {
    let path = VirtualPath::new(name).map_err(|e| ReportError::Render(format!("{e:?}")))?;
    Ok(FileId::new(RootedPath::new(VirtualRoot::Project, path)))
}

fn failure<'a>(errors: impl IntoIterator<Item = &'a SourceDiagnostic>) -> ReportError {
    let messages: Vec<_> = errors.into_iter().map(|e| e.message.to_string()).collect();
    ReportError::Render(messages.join("; "))
}

/// Compiles `template`, which reads `data` as `data.json`.
pub fn render(template: &str, data: Vec<u8>) -> Result<Vec<u8>, ReportError> {
    let world = ReportWorld {
        template: Source::new(file_id("main.typ")?, template.to_owned()),
        data_id: file_id("data.json")?,
        data: Bytes::new(data),
    };
    let compiled = typst::compile::<PagedDocument>(&world);
    let document = compiled.output.map_err(|errors| failure(&errors))?;
    // A warning means a missing font or glyph: the reader would see a wrong page.
    if !compiled.warnings.is_empty() {
        return Err(failure(&compiled.warnings));
    }
    let options = PdfOptions {
        creator: Smart::Custom(None),
        ..PdfOptions::default()
    };
    let bytes = typst_pdf::pdf(&document, &options).map_err(|errors| failure(&errors))?;
    // The compiler caches layouts for editors; a worker would only accumulate them.
    typst::comemo::evict(0);
    Ok(bytes)
}
