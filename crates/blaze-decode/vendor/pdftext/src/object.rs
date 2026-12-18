//! The PDF object model (ISO 32000-1 §7.3).

use std::fmt;

/// An indirect object's number and generation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ObjectId {
    /// The object number.
    pub number: u32,
    /// The generation number.
    pub generation: u16,
}

impl ObjectId {
    /// An object id.
    pub const fn new(number: u32, generation: u16) -> Self {
        Self { number, generation }
    }
}

impl fmt::Display for ObjectId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {} R", self.number, self.generation)
    }
}

/// A PDF name, without its leading slash, with `#xx` escapes resolved.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Name(pub Box<[u8]>);

impl Name {
    /// The name's bytes.
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// The name as text, lossily.
    pub fn as_str(&self) -> std::borrow::Cow<'_, str> {
        String::from_utf8_lossy(&self.0)
    }
}

impl fmt::Debug for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "/{}", self.as_str())
    }
}

/// A dictionary. Kept as a short list: PDF dictionaries are small, and a linear scan over a handful
/// of keys beats hashing them.
#[derive(Clone, Default, PartialEq)]
pub struct Dictionary(pub Vec<(Name, Object)>);

impl Dictionary {
    /// The value under a key, unresolved.
    pub fn get(&self, key: &[u8]) -> Option<&Object> {
        self.0.iter().find(|(k, _)| k.as_bytes() == key).map(|(_, v)| v)
    }

    /// Whether the key is present.
    pub fn contains(&self, key: &[u8]) -> bool {
        self.get(key).is_some()
    }

    /// The name under a key, if it is a name.
    pub fn name(&self, key: &[u8]) -> Option<&[u8]> {
        self.get(key).and_then(Object::as_name)
    }

    /// Inserts or replaces a value.
    pub fn set(&mut self, key: &[u8], value: Object) {
        match self.0.iter_mut().find(|(k, _)| k.as_bytes() == key) {
            Some(slot) => slot.1 = value,
            None => self.0.push((Name(key.into()), value)),
        }
    }

    /// Every key and value.
    pub fn iter(&self) -> impl Iterator<Item = (&Name, &Object)> {
        self.0.iter().map(|(k, v)| (k, v))
    }

    /// What copying it allocates (see [`Object::weight`]).
    pub(crate) fn weight(&self) -> u64 {
        self.0.iter().map(|(k, v)| crate::lexer::ELEMENT + k.0.len() as u64 + v.weight()).sum()
    }
}

impl fmt::Debug for Dictionary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map().entries(self.0.iter().map(|(k, v)| (k, v))).finish()
    }
}

/// A stream: its dictionary and its bytes exactly as stored (still filtered, still encrypted).
#[derive(Clone, PartialEq)]
pub struct Stream {
    /// The stream dictionary.
    pub dict: Dictionary,
    /// The raw bytes between `stream` and `endstream`.
    pub raw: Vec<u8>,
}

impl fmt::Debug for Stream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Stream({:?}, {} bytes)", self.dict, self.raw.len())
    }
}

/// Any PDF object.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Object {
    /// `null`, and anything that resolves to nothing.
    #[default]
    Null,
    /// `true` or `false`.
    Boolean(bool),
    /// An integer.
    Integer(i64),
    /// A real number.
    Real(f64),
    /// A string's bytes, literal or hexadecimal, escapes resolved.
    String(Vec<u8>),
    /// A name.
    Name(Name),
    /// An array.
    Array(Vec<Object>),
    /// A dictionary.
    Dictionary(Dictionary),
    /// A stream.
    Stream(Stream),
    /// A reference to an indirect object.
    Reference(ObjectId),
}

impl Object {
    /// Roughly what copying the object allocates: a slot per value and its bytes (Blaze patch: a
    /// copy is charged this before it is made).
    pub(crate) fn weight(&self) -> u64 {
        const SLOT: u64 = crate::lexer::ELEMENT;
        match self {
            Self::String(s) => SLOT + s.len() as u64,
            Self::Name(n) => SLOT + n.0.len() as u64,
            Self::Array(a) => SLOT + a.iter().map(Object::weight).sum::<u64>(),
            Self::Dictionary(d) => SLOT + d.weight(),
            Self::Stream(s) => SLOT + s.dict.weight() + s.raw.len() as u64,
            _ => SLOT,
        }
    }

    /// A copy, charged first to this thread's meter (Blaze patch): a step per slot it copies. A
    /// copy is freed again, so it costs time, not memory held; what a reader keeps is charged where
    /// it keeps it. `Null` once the meter refuses.
    #[track_caller]
    pub(crate) fn charged_clone(&self) -> Object {
        match self {
            // Small values: not worth weighing.
            Self::Null | Self::Boolean(_) | Self::Integer(_) | Self::Real(_) | Self::Reference(_) => self.clone(),
            // Not weighed once the read has stopped.
            _ if crate::guard::stopped() => Self::Null,
            _ if crate::guard::charge(0, self.weight() / crate::lexer::ELEMENT + 1) => self.clone(),
            _ => Self::Null,
        }
    }

    /// The number as a float, for integers and reals.
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Integer(i) => Some(*i as f64),
            Self::Real(r) => Some(*r),
            _ => None,
        }
    }

    /// The integer, or a real truncated to one.
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Integer(i) => Some(*i),
            Self::Real(r) => Some(*r as i64),
            _ => None,
        }
    }

    /// The name's bytes.
    pub fn as_name(&self) -> Option<&[u8]> {
        match self {
            Self::Name(n) => Some(n.as_bytes()),
            _ => None,
        }
    }

    /// The string's bytes.
    pub fn as_string(&self) -> Option<&[u8]> {
        match self {
            Self::String(s) => Some(s),
            _ => None,
        }
    }

    /// The array.
    pub fn as_array(&self) -> Option<&[Object]> {
        match self {
            Self::Array(a) => Some(a),
            _ => None,
        }
    }

    /// The dictionary, or a stream's dictionary.
    pub fn as_dict(&self) -> Option<&Dictionary> {
        match self {
            Self::Dictionary(d) => Some(d),
            Self::Stream(s) => Some(&s.dict),
            _ => None,
        }
    }

    /// The stream.
    pub fn as_stream(&self) -> Option<&Stream> {
        match self {
            Self::Stream(s) => Some(s),
            _ => None,
        }
    }

    /// The reference.
    pub fn as_reference(&self) -> Option<ObjectId> {
        match self {
            Self::Reference(r) => Some(*r),
            _ => None,
        }
    }

    /// The boolean.
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Boolean(b) => Some(*b),
            _ => None,
        }
    }
}
