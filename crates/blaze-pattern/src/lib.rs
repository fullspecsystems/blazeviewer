//! Patterns for file names, such as `%artist%/[%disc%-]$num(%track%,2) %title%` (task #369, `.taskmaster/docs/rename-many-plan.md`).
//!
//! Text in, text out. It knows no files and no metadata: whoever uses it says what a field has ([`Fields`]). After foobar2000's title formatting,
//! with one difference on purpose: `[ ]` is left out when *anything* in it is missing.
//!
//! | Written | Means |
//! |---|---|
//! | `%title%` | What the file has for this field |
//! | `[ … ]` | Left out when something in it is missing |
//! | `/` or `\` | A folder. Only one that's typed, never one in a value |
//! | `$num(%track%,2)` | A function, see [`Function`] |
//! | `$1`, `${12}` | What a ( ) of a regular expression found |
//! | `'%'` | That sign itself. The same for `[`, `]`, `$`, `(`, `)` and `,`. A `/` or `\\` becomes a hyphen, since no name can have one |

mod eval;
mod names;
mod order;
mod parse;
mod pieces;

pub use eval::{Fields, Filled, Value};
pub use names::{composed, fit, tidy, Limit, Rules};
pub use order::{order, Step};
pub use parse::{parse, Function, Trouble, What};
pub use pieces::{join, pieces, Missing, Piece};

/// A pattern that makes sense.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Pattern {
    pub(crate) nodes: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Node {
    Text(String),
    /// Somebody typed a slash.
    Folder,
    /// In small letters.
    Field(String),
    /// What the so-many-th ( ) found. 0 is all of it.
    Found(usize),
    Optional(Vec<Node>),
    Call(Function, Vec<Vec<Node>>),
}

impl Pattern {
    /// The fields in it, in small letters, each once. So nobody reads metadata that isn't asked for.
    pub fn fields(&self) -> Vec<&str> {
        fn walk<'a>(nodes: &'a [Node], found: &mut Vec<&'a str>) {
            for node in nodes {
                match node {
                    Node::Field(id) if !found.contains(&id.as_str()) => found.push(id),
                    Node::Optional(inside) => walk(inside, found),
                    Node::Call(_, args) => args.iter().for_each(|a| walk(a, found)),
                    _ => {}
                }
            }
        }
        let mut found = Vec::new();
        walk(&self.nodes, &mut found);
        found
    }
}
