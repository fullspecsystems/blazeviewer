//! The standard security handler (ISO 32000-1 §7.6, ISO 32000-2 §7.6.4): RC4 40–128, AES-128 and
//! AES-256 (revisions 2 to 6), opened with the user or the owner password.

use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit, generic_array::GenericArray};
use aes::{Aes128, Aes256};
use md5::{Digest, Md5};
use sha2::{Sha256, Sha384, Sha512};

use crate::object::{Dictionary, Object, ObjectId};

const PADDING: [u8; 32] = [
    0x28, 0xBF, 0x4E, 0x5E, 0x4E, 0x75, 0x8A, 0x41, 0x64, 0x00, 0x4E, 0x56, 0xFF, 0xFA, 0x01, 0x08, 0x2E, 0x2E, 0x00, 0xB6, 0xD0, 0x68,
    0x3E, 0x80, 0x2F, 0x0C, 0xA9, 0xFE, 0x64, 0x53, 0x69, 0x7A,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Method {
    None,
    Rc4,
    AesV2,
    AesV3,
}

/// Decrypts a document's strings and streams once a password has opened it.
#[derive(Debug, Clone)]
pub struct Decryptor {
    key: Vec<u8>,
    strings: Method,
    streams: Method,
    encrypt_metadata: bool,
    /// The document's `/P`, when it is a true integer and, from revision 5 on, the encrypted
    /// `/Perms` repeats it (Blaze patch).
    permissions: Option<i32>,
    /// Opened with the owner password, which lifts every restriction (Blaze patch).
    owner: bool,
}

struct Params<'a> {
    revision: i64,
    key_length: usize,
    o: &'a [u8],
    u: &'a [u8],
    p: i32,
    id0: &'a [u8],
    encrypt_metadata: bool,
}

impl Decryptor {
    /// Opens the encryption with the empty password, then each candidate as a user and as an owner
    /// password. `None` when nothing opens it or the handler is not the standard one.
    pub fn open(encrypt: &Dictionary, id0: &[u8], passwords: &[&[u8]]) -> Option<Self> {
        if encrypt.name(b"Filter").is_some_and(|f| f != b"Standard") {
            return None;
        }
        let version = encrypt.get(b"V").and_then(Object::as_i64).unwrap_or(0);
        let revision = encrypt.get(b"R").and_then(Object::as_i64).unwrap_or(2);
        let bits = encrypt.get(b"Length").and_then(Object::as_i64).unwrap_or(40);
        let o = encrypt.get(b"O").and_then(Object::as_string).unwrap_or_default();
        let u = encrypt.get(b"U").and_then(Object::as_string).unwrap_or_default();
        let p = encrypt.get(b"P").and_then(Object::as_i64).unwrap_or(0) as i32;
        let p_is_integer = matches!(encrypt.get(b"P"), Some(Object::Integer(i)) if i32::try_from(*i).is_ok() || u32::try_from(*i).is_ok());
        let encrypt_metadata = encrypt.get(b"EncryptMetadata").and_then(Object::as_bool).unwrap_or(true);

        let (strings, streams) = match version {
            1 | 2 => (Method::Rc4, Method::Rc4),
            4 | 5 => {
                let method = |key: &[u8]| -> Method {
                    let Some(name) = encrypt.name(key) else { return if version == 5 { Method::AesV3 } else { Method::Rc4 } };
                    if name == b"Identity" {
                        return Method::None;
                    }
                    let filter = encrypt.get(b"CF").and_then(Object::as_dict).and_then(|cf| cf.get(name)).and_then(Object::as_dict);
                    match filter.and_then(|f| f.name(b"CFM")) {
                        Some(b"V2") => Method::Rc4,
                        Some(b"AESV2") => Method::AesV2,
                        Some(b"AESV3") => Method::AesV3,
                        Some(b"None") => Method::None,
                        _ if version == 5 => Method::AesV3,
                        _ => Method::Rc4,
                    }
                };
                (method(b"StrF"), method(b"StmF"))
            }
            _ => return None,
        };

        let key_length = if revision == 2 {
            5
        } else if version == 4 {
            let cf_len = encrypt
                .get(b"CF")
                .and_then(Object::as_dict)
                .and_then(|cf| cf.get(encrypt.name(b"StmF").unwrap_or(b"StdCF")))
                .and_then(Object::as_dict)
                .and_then(|f| f.get(b"Length"))
                .and_then(Object::as_i64);
            match cf_len {
                Some(l) if l <= 32 => l as usize,
                Some(l) => (l / 8) as usize,
                None => 16,
            }
        } else {
            (bits / 8).clamp(5, 16) as usize
        };

        let params = Params { revision, key_length, o, u, p, id0, encrypt_metadata };
        let mut candidates: Vec<&[u8]> = vec![b""];
        candidates.extend_from_slice(passwords);

        // A password given is tried as the owner's first: a file whose user password is empty
        // would otherwise always open as the user, and its owner never lift its restrictions
        // (Blaze patch). The empty password is never taken as the owner's.
        let given = || passwords.iter().filter(|pw| !pw.is_empty());
        let (key, owner) = if revision >= 5 {
            let oe = encrypt.get(b"OE").and_then(Object::as_string).unwrap_or_default();
            let ue = encrypt.get(b"UE").and_then(Object::as_string).unwrap_or_default();
            given()
                .find_map(|pw| open_aes256_owner(&params, oe, pw).map(|k| (k, true)))
                .or_else(|| candidates.iter().find_map(|pw| open_aes256(&params, oe, ue, pw)))?
        } else {
            given().find_map(|pw| owner_key(&params, pw).map(|k| (k, true))).or_else(|| {
                candidates.iter().find_map(|pw| {
                    user_key(&params, pw).map(|k| (k, false)).or_else(|| owner_key(&params, pw).map(|k| (k, !pw.is_empty())))
                })
            })?
        };
        // Before revision 5, `/P` goes into the key, so a changed one doesn't open. From 5 on it
        // doesn't, and only `/Perms`, encrypted with the key, vouches for it (Blaze patch).
        let vouched = revision < 5 || perms_repeat(&key, encrypt.get(b"Perms").and_then(Object::as_string), p);
        let permissions = (p_is_integer && vouched).then_some(p);

        Some(Self { key, strings, streams, encrypt_metadata, permissions, owner })
    }

    /// Whether the document lets its text be copied: opened by its owner, or a `/P` that can be
    /// trusted grants it (bit 5). An unreadable or unvouched `/P` doesn't (Blaze patch).
    pub fn copy_allowed(&self) -> bool {
        self.owner || self.permissions.is_some_and(|p| p & 0b1_0000 != 0)
    }

    /// Decrypts every string inside an object, and a stream's bytes, in place.
    pub fn decrypt_object(&self, id: ObjectId, object: &mut Object) {
        match object {
            Object::String(s) => *s = self.apply(self.strings, id, s),
            Object::Array(items) => items.iter_mut().for_each(|o| self.decrypt_object(id, o)),
            Object::Dictionary(d) => d.0.iter_mut().for_each(|(_, o)| self.decrypt_object(id, o)),
            Object::Stream(stream) => {
                stream.dict.0.iter_mut().for_each(|(_, o)| self.decrypt_object(id, o));
                let is_xref = stream.dict.name(b"Type") == Some(b"XRef");
                let plain_metadata = !self.encrypt_metadata && stream.dict.name(b"Type") == Some(b"Metadata");
                if !is_xref && !plain_metadata {
                    stream.raw = self.apply(self.streams, id, &stream.raw);
                }
            }
            _ => {}
        }
    }

    fn apply(&self, method: Method, id: ObjectId, data: &[u8]) -> Vec<u8> {
        // The plain text is a second copy (Blaze patch).
        if !crate::guard::charge(data.len() as u64, 1) {
            return Vec::new();
        }
        match method {
            Method::None => data.to_vec(),
            Method::Rc4 => rc4(&self.object_key(id, false), data),
            Method::AesV2 => aes_cbc_decrypt(&self.object_key(id, true), data),
            Method::AesV3 => aes_cbc_decrypt(&self.key, data),
        }
    }

    fn object_key(&self, id: ObjectId, aes: bool) -> Vec<u8> {
        let mut hasher = Md5::new();
        hasher.update(&self.key);
        hasher.update(&id.number.to_le_bytes()[..3]);
        hasher.update(id.generation.to_le_bytes());
        if aes {
            hasher.update(b"sAlT");
        }
        let digest = hasher.finalize();
        digest[..(self.key.len() + 5).min(16)].to_vec()
    }
}

fn padded(password: &[u8]) -> [u8; 32] {
    let mut out = PADDING;
    let n = password.len().min(32);
    out[..n].copy_from_slice(&password[..n]);
    out[n..].copy_from_slice(&PADDING[..32 - n]);
    out
}

/// Algorithm 2: the file key from a user password.
fn file_key(params: &Params, password: &[u8]) -> Vec<u8> {
    let mut hasher = Md5::new();
    hasher.update(padded(password));
    hasher.update(&params.o[..params.o.len().min(32)]);
    hasher.update(params.p.to_le_bytes());
    hasher.update(params.id0);
    if params.revision >= 4 && !params.encrypt_metadata {
        hasher.update([0xFF; 4]);
    }
    let mut digest = hasher.finalize().to_vec();
    let n = params.key_length.min(16);
    if params.revision >= 3 {
        for _ in 0..50 {
            digest = Md5::digest(&digest[..n]).to_vec();
        }
    }
    digest.truncate(n);
    digest
}

/// Algorithms 4 and 5: the key, if this is the user password.
fn user_key(params: &Params, password: &[u8]) -> Option<Vec<u8>> {
    let key = file_key(params, password);
    if params.revision == 2 {
        let check = rc4(&key, &PADDING);
        return (params.u.len() >= 32 && check == params.u[..32]).then_some(key);
    }
    let mut hasher = Md5::new();
    hasher.update(PADDING);
    hasher.update(params.id0);
    let mut x = rc4(&key, &hasher.finalize());
    for i in 1..=19u8 {
        let k: Vec<u8> = key.iter().map(|b| b ^ i).collect();
        x = rc4(&k, &x);
    }
    (params.u.len() >= 16 && x[..16] == params.u[..16]).then_some(key)
}

/// Algorithm 7: recover the user password from the owner password, then open with it.
fn owner_key(params: &Params, password: &[u8]) -> Option<Vec<u8>> {
    let n = params.key_length.min(16);
    let mut digest = Md5::digest(padded(password)).to_vec();
    if params.revision >= 3 {
        for _ in 0..50 {
            digest = Md5::digest(&digest).to_vec();
        }
    }
    let rc4_key = &digest[..n];
    let o = &params.o[..params.o.len().min(32)];
    let user = if params.revision == 2 {
        rc4(rc4_key, o)
    } else {
        let mut x = o.to_vec();
        for i in (0..=19u8).rev() {
            let k: Vec<u8> = rc4_key.iter().map(|b| b ^ i).collect();
            x = rc4(&k, &x);
        }
        x
    };
    user_key(params, &user)
}

/// Revisions 5 and 6: AES-256 with the key wrapped in /UE or /OE. The key, and whether the owner
/// password opened it.
fn open_aes256(params: &Params, oe: &[u8], ue: &[u8], password: &[u8]) -> Option<(Vec<u8>, bool)> {
    let password = &password[..password.len().min(127)];
    if params.u.len() < 48 {
        return None;
    }
    let u = &params.u[..48];
    // Each path needs its wrapped key whole (32 bytes); a damaged one fails only that path
    // (Blaze patch).
    if ue.len() == 32 && hash_v5(params.revision, password, &u[32..40], &[]) == u[..32] {
        let wrap = hash_v5(params.revision, password, &u[40..48], &[]);
        return Some((aes256_unwrap(&wrap, ue), false));
    }
    if params.o.len() >= 48 && oe.len() == 32 {
        let o = &params.o[..48];
        if hash_v5(params.revision, password, &o[32..40], u) == o[..32] {
            let wrap = hash_v5(params.revision, password, &o[40..48], u);
            // The empty password is never taken as the owner's (Blaze patch).
            return Some((aes256_unwrap(&wrap, oe), !password.is_empty()));
        }
    }
    None
}

/// Revisions 5 and 6, the owner's password only: checked even when it is the user's too (Blaze
/// patch).
fn open_aes256_owner(params: &Params, oe: &[u8], password: &[u8]) -> Option<Vec<u8>> {
    let password = &password[..password.len().min(127)];
    if oe.len() != 32 {
        return None;
    }
    let (u, o) = (params.u.get(..48)?, params.o.get(..48)?);
    if hash_v5(params.revision, password, &o[32..40], u) != o[..32] {
        return None;
    }
    let wrap = hash_v5(params.revision, password, &o[40..48], u);
    Some(aes256_unwrap(&wrap, oe))
}

/// Whether `/Perms`, decrypted with the file key, repeats `p` and carries its `adb` mark (ISO
/// 32000-2 §7.6.4.4.12, Algorithm 13) (Blaze patch).
fn perms_repeat(key: &[u8], perms: Option<&[u8]>, p: i32) -> bool {
    let (Some(perms), Ok(cipher)) = (perms, Aes256::new_from_slice(key)) else { return false };
    let Some(block) = perms.get(..16) else { return false };
    let mut block = GenericArray::clone_from_slice(block);
    cipher.decrypt_block(&mut block);
    &block[9..12] == b"adb" && block[..4] == p.to_le_bytes()
}

/// Revision 5: one SHA-256. Revision 6: Algorithm 2.B's rounds of SHA-2 and AES.
fn hash_v5(revision: i64, password: &[u8], salt: &[u8], udata: &[u8]) -> Vec<u8> {
    let mut k = Sha256::new().chain_update(password).chain_update(salt).chain_update(udata).finalize().to_vec();
    if revision < 6 {
        return k;
    }
    // Each round's input repeats the password 64 times, and each round's key leads to the file's:
    // both are wiped as they go (Blaze patch).
    use zeroize::{Zeroize, Zeroizing};
    let mut round = 0u32;
    loop {
        let mut k1 = Zeroizing::new(Vec::with_capacity(64 * (password.len() + k.len() + udata.len())));
        for _ in 0..64 {
            k1.extend_from_slice(password);
            k1.extend_from_slice(&k);
            k1.extend_from_slice(udata);
        }
        let e = Zeroizing::new(aes128_cbc_encrypt(&k[..16], &k[16..32], &k1));
        let modulo = e[..16].iter().map(|b| u32::from(*b)).sum::<u32>() % 3;
        k.zeroize();
        k = match modulo {
            0 => Sha256::digest(&*e).to_vec(),
            1 => Sha384::digest(&*e).to_vec(),
            _ => Sha512::digest(&*e).to_vec(),
        };
        round += 1;
        if round >= 64 && u32::from(*e.last().unwrap_or(&0)) <= round - 32 {
            break;
        }
    }
    k.truncate(32);
    k
}

fn aes128_cbc_encrypt(key: &[u8], iv: &[u8], data: &[u8]) -> Vec<u8> {
    let cipher = Aes128::new(GenericArray::from_slice(key));
    let mut previous: [u8; 16] = iv.try_into().unwrap_or([0; 16]);
    let mut out = Vec::with_capacity(data.len());
    for block in data.as_chunks::<16>().0 {
        let mut b = [0u8; 16];
        for i in 0..16 {
            b[i] = block[i] ^ previous[i];
        }
        let mut ga = GenericArray::from(b);
        cipher.encrypt_block(&mut ga);
        previous = ga.into();
        out.extend_from_slice(&previous);
    }
    out
}

fn aes256_unwrap(key: &[u8], data: &[u8]) -> Vec<u8> {
    let cipher = Aes256::new(GenericArray::from_slice(key));
    cbc_decrypt_blocks(|b| cipher.decrypt_block(b), &[0u8; 16], data)
}

/// AES-CBC with the IV in the first sixteen bytes and PKCS#7 padding, removed when it is valid.
fn aes_cbc_decrypt(key: &[u8], data: &[u8]) -> Vec<u8> {
    if data.len() < 32 {
        return Vec::new();
    }
    let (iv, body) = data.split_at(16);
    let body = &body[..body.len() / 16 * 16];
    let mut out = if key.len() == 32 {
        let cipher = Aes256::new(GenericArray::from_slice(key));
        cbc_decrypt_blocks(|b| cipher.decrypt_block(b), iv, body)
    } else {
        let mut k = [0u8; 16];
        k[..key.len().min(16)].copy_from_slice(&key[..key.len().min(16)]);
        let cipher = Aes128::new(GenericArray::from_slice(&k));
        cbc_decrypt_blocks(|b| cipher.decrypt_block(b), iv, body)
    };
    if let Some(&pad) = out.last()
        && (1..=16).contains(&pad)
        && out.len() >= usize::from(pad)
        && out[out.len() - usize::from(pad)..].iter().all(|b| *b == pad)
    {
        out.truncate(out.len() - usize::from(pad));
    }
    out
}

fn cbc_decrypt_blocks(decrypt: impl Fn(&mut GenericArray<u8, aes::cipher::consts::U16>), iv: &[u8], data: &[u8]) -> Vec<u8> {
    let mut previous: [u8; 16] = iv.try_into().unwrap_or([0; 16]);
    let mut out = Vec::with_capacity(data.len());
    for block in data.as_chunks::<16>().0 {
        let mut ga = GenericArray::clone_from_slice(block);
        decrypt(&mut ga);
        for i in 0..16 {
            out.push(ga[i] ^ previous[i]);
        }
        previous.copy_from_slice(block);
    }
    out
}

pub(crate) fn rc4(key: &[u8], data: &[u8]) -> Vec<u8> {
    if key.is_empty() {
        return data.to_vec();
    }
    let mut s: [u8; 256] = std::array::from_fn(|i| i as u8);
    let mut j = 0u8;
    for i in 0..256 {
        j = j.wrapping_add(s[i]).wrapping_add(key[i % key.len()]);
        s.swap(i, usize::from(j));
    }
    let (mut x, mut y) = (0u8, 0u8);
    data.iter()
        .map(|b| {
            x = x.wrapping_add(1);
            y = y.wrapping_add(s[usize::from(x)]);
            s.swap(usize::from(x), usize::from(y));
            b ^ s[usize::from(s[usize::from(x)].wrapping_add(s[usize::from(y)]))]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rc4_known_vector() {
        assert_eq!(rc4(b"Key", b"Plaintext"), [0xBB, 0xF3, 0x16, 0xE8, 0xD9, 0x40, 0xAF, 0x0A, 0xD3]);
    }

    #[test]
    fn aes_round_trip() {
        let key = [7u8; 16];
        let iv = [3u8; 16];
        let mut plain = b"commission statement".to_vec();
        let pad = 16 - plain.len() % 16;
        plain.extend(std::iter::repeat_n(pad as u8, pad));
        let mut data = iv.to_vec();
        data.extend(aes128_cbc_encrypt(&key, &iv, &plain));
        assert_eq!(aes_cbc_decrypt(&key, &data), b"commission statement");
    }
}
