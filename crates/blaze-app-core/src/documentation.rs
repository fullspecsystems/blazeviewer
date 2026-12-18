//! Public destinations shared by both hosts. Only ever open a fixed URL on an
//! explicit request. No document, path, search query or other session context.

pub const INDEX: &str = "https://blazeviewer.app/docs/";
pub const PDF: &str = "https://blazeviewer.app/docs/pdf/";
pub const EXPORT_METADATA: &str = "https://blazeviewer.app/docs/export/#choose-what-to-keep";
pub const FILE_PICKER: &str = "https://blazeviewer.app/docs/privacy/#where-will-open-take-me";
pub const TEXT: &str = "https://blazeviewer.app/docs/panels/#text-and-describe";
pub const SUBTITLES: &str = "https://blazeviewer.app/docs/subtitles/#automatic-subtitles";
