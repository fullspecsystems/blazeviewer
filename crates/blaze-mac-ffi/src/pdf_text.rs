//! A detached, single-worker input for PDFKit. No AppCoreHandle or native
//! document crosses threads. A page deck retains just one encoded buffer.
use super::{ffi, AppCoreHandle};
use blaze_source::ItemSource;
use std::sync::Arc;

pub(super) struct PdfTextInput {
    source: Arc<dyn ItemSource>,
    item: usize,
    bytes: Option<Arc<Vec<u8>>>,
}

impl AppCoreHandle {
    pub(super) fn pdf_presented(&self) -> bool {
        self.core.pdf_presented()
    }

    pub(super) fn pdf_page_key(&self) -> ffi::PdfPageKey {
        let c = &self.core;
        let valid = c.current.as_ref().is_some_and(|m| m.pages.is_some())
            && c.displayed_item.is_some()
            && !self.export_preview_covering();
        let item = c.displayed_item.unwrap_or(0);
        ffi::PdfPageKey {
            valid,
            generation: c.text_gen,
            item,
            page: if valid {
                c.source.page(item).unwrap_or(0)
            } else {
                0
            },
        }
    }

    pub(super) fn pdf_text_input(&self) -> Option<PdfTextInput> {
        let key = self.pdf_page_key();
        key.valid.then(|| PdfTextInput {
            source: self.core.source.clone(),
            item: key.item,
            bytes: None,
        })
    }
}

impl PdfTextInput {
    pub(super) fn pdf_bytes(&mut self) -> &[u8] {
        if self.bytes.is_none() {
            self.bytes = blaze_app_core::pdf_bytes(self.source.as_ref(), self.item).ok();
        }
        self.bytes.as_ref().map_or(&[], |bytes| bytes.as_slice())
    }

    /// Only called when PDFKit needs unlocking. Pass only this document's
    /// verified password to the decoder, never the session history.
    pub(super) fn pdf_password(&self) -> String {
        let mut password = String::new();
        if let (Some(bytes), Some(cache)) = (
            &self.bytes,
            self.source.document_passwords().and_then(|c| c.get()),
        ) {
            // An unprotected file can open successfully with *any* string.
            // Core Graphics and PDFKit need to agree that a password is required.
            use blaze_decode::pdf::{Document, PdfError};
            if !matches!(Document::open(bytes.clone(), None), Err(PdfError::Locked)) {
                return password;
            }
            cache.try_each(&mut |pw| {
                if Document::open(bytes.clone(), Some(pw)).is_ok() {
                    password.push_str(pw);
                    return true;
                }
                false
            });
        }
        password
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_password_required_by_this_pdf_reaches_pdfkit() {
        struct Cache;
        impl blaze_source::DocumentPasswords for Cache {
            fn try_each(&self, check: &mut dyn FnMut(&str) -> bool) {
                if !check("unrelated") {
                    check("blaze");
                }
            }
        }
        let source = Arc::new(blaze_source::FsSource::new(vec![]));
        assert!(source
            .document_passwords()
            .unwrap()
            .set(Arc::new(Cache))
            .is_ok());
        let mut input = PdfTextInput {
            source,
            item: 0,
            bytes: None,
        };
        for (bytes, expected) in [
            (
                &include_bytes!("../../blaze-decode/tests/fixtures/pages.pdf")[..],
                "",
            ),
            (
                &include_bytes!("../../blaze-decode/tests/fixtures/locked-pages.pdf")[..],
                "blaze",
            ),
        ] {
            input.bytes = Some(Arc::new(bytes.to_vec()));
            assert!(input.pdf_password() == expected);
        }
    }
}
