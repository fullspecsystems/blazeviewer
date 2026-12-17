"""Blaze's patch to pdftext 0.3.0 (see VENDORED.md). Run from the vendored crate's directory."""
import pathlib, re
def sub(path, old, new, count=1):
    p = pathlib.Path(path); s = p.read_text(encoding="utf-8")
    assert s.count(old) == count, (path, old[:70], s.count(old)); p.write_text(s.replace(old, new), encoding="utf-8")

# 3. Lexer bounds.
sub("src/lexer.rs", """    pub fn peek_byte(&self) -> Option<u8> {""", """    /// The input from the cursor on, empty past the end. Some tokens move the cursor two or three
    /// bytes at once, so it can step past the last byte (a fuzzed file reached `len + 1`); every
    /// read of the remainder goes through here. (Blaze patch.)
    pub fn rest(&self) -> &'a [u8] {
        self.data.get(self.pos..).unwrap_or(&[])
    }

    pub fn peek_byte(&self) -> Option<u8> {""")
sub("src/lexer.rs", "    let is_stream = lexer.data[lexer.pos..].starts_with(b\"stream\");", "    let is_stream = lexer.rest().starts_with(b\"stream\");")
sub("src/cmap.rs", "            Some(b'e') if l.data[l.pos..].starts_with(end) => {", "            Some(b'e') if l.rest().starts_with(end) => {")
sub("src/document.rs", "    if data[l.pos..].starts_with(b\"xref\") {", "    if l.rest().starts_with(b\"xref\") {")
sub("src/document.rs", "        if l.data[l.pos..].starts_with(b\"trailer\") {", "        if l.rest().starts_with(b\"trailer\") {")
s = pathlib.Path("src/lexer.rs").read_text(encoding="utf-8")
m = re.search(r"    pub fn next_token\(&mut self\) -> Option<Token<'a>> \{\n", s); assert m
s = s[:m.end()] + "        self.pos = self.pos.min(self.data.len()); // see `rest` (Blaze patch)\n" + s[m.end():]
pathlib.Path("src/lexer.rs").write_text(s, encoding="utf-8")

# 2. An open that shares the caller's buffer.
D = "src/document.rs"
sub(D, """/// An open PDF. Cheap to share across threads: pages can be read in parallel.
pub struct Document {
    data: Arc<[u8]>,""", """/// The file's bytes: a slice the document owns, or a buffer shared with the caller and never
/// copied (Blaze patch: its PDFs are already in RAM as `Arc<Vec<u8>>`, and copying a 181 MB file
/// into an `Arc<[u8]>` doubled it).
#[derive(Clone)]
enum Bytes {
    Owned(Arc<[u8]>),
    Shared(Arc<Vec<u8>>),
}

impl std::ops::Deref for Bytes {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        match self {
            Bytes::Owned(b) => b,
            Bytes::Shared(b) => b,
        }
    }
}

/// An open PDF. Cheap to share across threads: pages can be read in parallel.
pub struct Document {
    data: Bytes,""")
sub(D, """    pub fn open_with_passwords(data: impl Into<Arc<[u8]>>, passwords: &[&str]) -> Result<Self> {
        let data: Arc<[u8]> = data.into();
""", """    pub fn open_with_passwords(data: impl Into<Arc<[u8]>>, passwords: &[&str]) -> Result<Self> {
        Self::open_bytes(Bytes::Owned(data.into()), passwords)
    }

    /// [`open_with_passwords`](Self::open_with_passwords) over a buffer the caller keeps, read in
    /// place rather than copied (Blaze patch).
    pub fn open_shared(data: Arc<Vec<u8>>, passwords: &[&str]) -> Result<Self> {
        Self::open_bytes(Bytes::Shared(data), passwords)
    }

    fn open_bytes(data: Bytes, passwords: &[&str]) -> Result<Self> {
""")

# 1. A budget and a cancel flag per page.
P = "src/page.rs"
sub(P, """/// A ruling line: a stroked or thin filled segment long enough to separate columns or rows.""",
"""/// Bounds on reading one page with [`Page::content_limited`] (Blaze patch). Each counts down as the
/// page is read, so the caller sees what is left. A hostile page, such as forms that each draw the
/// next many times, can't take more work or memory than this, and `cancel` stops it from another
/// thread.
#[derive(Debug, Clone, Default)]
pub struct Limits {
    /// Content-stream operators run, across the page and every form it draws.
    pub operators: u64,
    /// Letters produced.
    pub letters: u64,
    /// Bytes decoded from the page's content and its forms, each time a form is drawn.
    pub decoded_bytes: u64,
    /// Read as the page is interpreted. Set it to stop.
    pub cancel: Option<Arc<std::sync::atomic::AtomicBool>>,
}

/// Why [`Page::content_limited`] stopped before the end of the page (Blaze patch).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// A [`Limits`] count ran out.
    Budget,
    /// `Limits::cancel` was set.
    Cancelled,
}

/// A ruling line: a stroked or thin filled segment long enough to separate columns or rows.""")
sub(P, """    /// Set when painting is being recorded ([`Page::marks`]); text extraction leaves it off.
    marks: Option<Vec<Mark>>,
}""", """    /// Set when painting is being recorded ([`Page::marks`]); text extraction leaves it off.
    marks: Option<Vec<Mark>>,
    /// What [`Page::content_limited`] may still spend, and why it stopped (Blaze patch).
    budget: Option<Limits>,
    stopped: Option<Stop>,
}""")
s = pathlib.Path(P).read_text(encoding="utf-8")
n = s.count("sequence: 0, marks: None }") + s.count("sequence: 0, marks: Some(Vec::new()) }")
assert n == 2, n
s = s.replace("sequence: 0, marks: None }", "sequence: 0, marks: None, budget: None, stopped: None }")
s = s.replace("sequence: 0, marks: Some(Vec::new()) }", "sequence: 0, marks: Some(Vec::new()), budget: None, stopped: None }")
pathlib.Path(P).write_text(s, encoding="utf-8")
sub(P, """        interpreter.run(&bytes, &resources, Matrix::IDENTITY, 0);
        interpreter.out
    }""", """        interpreter.run(&bytes, &resources, Matrix::IDENTITY, 0);
        interpreter.out
    }

    /// [`content`](Self::content) within `limits`, which count down to what is left (Blaze
    /// patch). Stops at the first count to run out, or when `limits.cancel` is set.
    pub fn content_limited(&self, limits: &mut Limits) -> std::result::Result<PageContent, Stop> {
        let resources =
            self.inherited.resources.as_ref().map(|r| self.doc.resolve(r)).and_then(|r| r.as_dict().cloned()).unwrap_or_default();
        let mut interpreter = Interpreter {
            doc: self.doc,
            out: PageContent::default(),
            fonts: HashMap::new(),
            sequence: 0,
            marks: None,
            budget: Some(limits.clone()),
            stopped: None,
        };
        let bytes = self.content_bytes();
        if interpreter.spend(0, 0, bytes.len() as u64) {
            interpreter.run(&bytes, &resources, Matrix::IDENTITY, 0);
        }
        if let Some(left) = interpreter.budget.take() {
            *limits = left;
        }
        match interpreter.stopped {
            Some(stop) => Err(stop),
            None => Ok(interpreter.out),
        }
    }""", count=1)
sub(P, """impl Interpreter<'_> {
    fn font(""", """impl Interpreter<'_> {
    /// Charge the budget, if any; `false` once it has run out or been cancelled (Blaze patch).
    fn spend(&mut self, operators: u64, letters: u64, bytes: u64) -> bool {
        if self.stopped.is_some() {
            return false;
        }
        let Some(b) = self.budget.as_mut() else { return true };
        if b.cancel.as_ref().is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed)) {
            self.stopped = Some(Stop::Cancelled);
            return false;
        }
        if b.operators < operators || b.letters < letters || b.decoded_bytes < bytes {
            self.stopped = Some(Stop::Budget);
            return false;
        }
        b.operators -= operators;
        b.letters -= letters;
        b.decoded_bytes -= bytes;
        true
    }

    fn font(""")
sub(P, """            let num = |i: usize| operands.get(i).and_then(Object::as_f64).unwrap_or(0.0);
            let n = operands.len();""", """            if !self.spend(1, 0, 0) {
                return;
            }
            let num = |i: usize| operands.get(i).and_then(Object::as_f64).unwrap_or(0.0);
            let n = operands.len();""")
sub(P, """            let orientation = orientation(start, end, &trm);

            self.out.letters.push(Letter {""", """            let orientation = orientation(start, end, &trm);

            if !self.spend(0, 1, 0) {
                return;
            }
            self.out.letters.push(Letter {""")
sub(P, """                let content = self.doc.decode_stream(&stream);
                self.run(&content, &form_resources, matrix.multiply(&state.ctm), depth + 1);""",
"""                let content = self.doc.decode_stream(&stream);
                if self.spend(0, 0, content.len() as u64) {
                    self.run(&content, &form_resources, matrix.multiply(&state.ctm), depth + 1);
                }""")
sub("src/lib.rs", "pub use page::{Letter, Orientation, Page, PageContent, Rule};", "pub use page::{Letter, Limits, Orientation, Page, PageContent, Rule, Stop};")
print("patched")
