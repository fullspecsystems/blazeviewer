//! What can go wrong opening a PDF. Reading a page never fails: a page whose content cannot be
//! interpreted yields what was read before the problem.

/// A document that could not be opened.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The bytes are not a PDF at all.
    #[error("this is not a PDF file")]
    NotPdf,
    /// The file is encrypted and none of the passwords opened it.
    #[error("the PDF is encrypted and none of the passwords opened it")]
    Password,
    /// The file is a PDF too damaged to read.
    #[error("the PDF is damaged: {0}")]
    Damaged(&'static str),
}

/// A result with this crate's [`Error`].
pub type Result<T> = std::result::Result<T, Error>;
