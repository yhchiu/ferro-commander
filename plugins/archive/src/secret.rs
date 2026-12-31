//! Files in zip archives that are encrypted with AES, as WinZip has it: in counter mode, so
//! that decrypting can begin anywhere, and with a seal over everything at the end.

use aes::{Aes128, Aes192, Aes256};
use ctr::{
    Ctr128LE,
    cipher::{KeyIvInit, StreamCipher, StreamCipherSeek},
};
use hmac::{Hmac, KeyInit, Mac};
use sha1::Sha1;

/// How often the password goes through the mill to become a key.
const ROUNDS: u32 = 1000;
/// Bytes that tell most wrong passwords apart.
const PROOF: usize = 2;

type Decrypt = dyn Fn(u64, &mut [u8]) + Send + Sync;

pub struct Secret {
    /// Does it with bytes from a position on.
    decrypt: Box<Decrypt>,
    seal: Seal,
}

/// Knows everything that was read so far.
#[derive(Clone)]
pub struct Seal(Hmac<Sha1>);

impl Secret {
    /// The length of a seal in the file.
    pub const SEAL: u64 = 10;

    /// The bytes in front of the data, of which the first ones are a kind of random number.
    /// `strength` is 1, 2 or 3.
    pub fn header(strength: u8) -> Option<usize> {
        (1..=3)
            .contains(&strength)
            .then(|| usize::from(strength) * 4 + 4 + PROOF)
    }

    /// `None` if this is not the password.
    pub fn new(strength: u8, header: &[u8], password: &str) -> Option<Self> {
        let (salt, proof) = header.split_last_chunk::<PROOF>()?;
        let length = usize::from(strength) * 8 + 8;
        let mut keys = vec![0; 2 * length + PROOF];
        pbkdf2::pbkdf2_hmac::<Sha1>(password.as_bytes(), salt, ROUNDS, &mut keys);
        let (keys, expected) = keys.split_at(2 * length);
        let (key, seal) = keys.split_at(length);
        if expected != proof {
            return None;
        }
        Some(Self {
            decrypt: match strength {
                1 => decrypt::<Ctr128LE<Aes128>>(key)?,
                2 => decrypt::<Ctr128LE<Aes192>>(key)?,
                3 => decrypt::<Ctr128LE<Aes256>>(key)?,
                _ => return None,
            },
            seal: Seal(Hmac::new_from_slice(seal).ok()?),
        })
    }

    /// Decrypts `data`, which begin at this position.
    pub fn open(&self, position: u64, data: &mut [u8]) {
        (self.decrypt)(position, data);
    }

    /// A seal for nothing so far.
    pub fn seal(&self) -> Seal {
        self.seal.clone()
    }
}

fn decrypt<C>(key: &[u8]) -> Option<Box<Decrypt>>
where
    C: KeyIvInit + StreamCipher + StreamCipherSeek,
{
    // It counts from one.
    let make = |key: &[u8]| C::new_from_slices(key, &1_u128.to_le_bytes()).ok();
    make(key)?;
    let key = key.to_vec();
    Some(Box::new(move |position, data| {
        if let Some(mut stream) = make(&key) {
            stream.seek(position);
            stream.apply_keystream(data);
        }
    }))
}

impl Seal {
    pub fn add(&mut self, data: &[u8]) {
        self.0.update(data);
    }

    pub fn is(self, expected: &[u8]) -> bool {
        // The rest is not in the file.
        expected.len() as u64 == Secret::SEAL && self.0.verify_truncated_left(expected).is_ok()
    }
}
