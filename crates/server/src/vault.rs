//! Encrypts what nobody may read in a copy of the database. The key is made from `SECRET`.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use hkdf::Hkdf;
use sha2::Sha256;

const NONCE: usize = 24;

#[derive(Clone)]
pub struct Vault(XChaCha20Poly1305);

impl Vault {
    pub fn new(secret: &[u8]) -> Self {
        let mut key = Key::default();
        // `SECRET` also signs links, so this takes a key of its own from it.
        Hkdf::<Sha256>::new(None, secret)
            .expand(b"reoxide-server vault", &mut key)
            .expect("a key is short enough");
        Self(XChaCha20Poly1305::new(&key))
    }

    /// Only opens again with the same context, so that nothing can be moved to another user.
    pub fn seal(&self, context: &str, content: &[u8]) -> Vec<u8> {
        let nonce: [u8; NONCE] = rand::random();
        let payload = Payload { msg: content, aad: context.as_bytes() };
        let sealed = self.0.encrypt(&XNonce::from(nonce), payload).expect("the content is short");
        [nonce.as_slice(), &sealed].concat()
    }

    /// Nothing if it was sealed with another `SECRET` or changed since.
    pub fn open(&self, context: &str, sealed: &[u8]) -> Option<Vec<u8>> {
        let (nonce, content) = sealed.split_first_chunk::<NONCE>()?;
        let payload = Payload { msg: content, aad: context.as_bytes() };
        self.0.decrypt(&XNonce::from(*nonce), payload).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_opens_what_it_sealed_for_the_same_purpose() {
        let vault = Vault::new(b"a secret");
        let sealed = vault.seal("user 1", b"content");
        assert_eq!(vault.open("user 1", &sealed).unwrap(), b"content");
        assert_eq!(vault.open("user 2", &sealed), None);
        assert_eq!(Vault::new(b"another").open("user 1", &sealed), None);
        for position in 0..sealed.len() {
            let mut changed = sealed.clone();
            changed[position] ^= 1;
            assert_eq!(vault.open("user 1", &changed), None, "byte {position}");
        }
        assert_eq!(vault.open("user 1", &sealed[..10]), None);
        assert_ne!(vault.seal("user 1", b"content"), sealed, "never the same twice");
        assert!(!sealed.windows(7).any(|part| part == b"content"));
    }
}
