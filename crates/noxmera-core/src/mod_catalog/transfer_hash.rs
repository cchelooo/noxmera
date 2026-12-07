//! Validate both mrpack digests while bytes are already passing through memory.
use sha1::{Digest, Sha1};
use sha2::Sha512;

pub(super) struct TransferHash<'a> {
    sha1: Sha1,
    sha512: Option<(Sha512, &'a str)>,
}
impl<'a> TransferHash<'a> {
    pub fn new(sha512: Option<&'a str>) -> Self {
        Self {
            sha1: Sha1::new(),
            sha512: sha512.map(|expected| (Sha512::new(), expected)),
        }
    }
    pub fn update(&mut self, bytes: &[u8]) {
        self.sha1.update(bytes);
        if let Some((hash, _)) = &mut self.sha512 {
            hash.update(bytes);
        }
    }
    pub fn verify(self, sha1: &str) -> Result<bool, String> {
        if !hex::encode(self.sha1.finalize()).eq_ignore_ascii_case(sha1) {
            return Ok(false);
        }
        if let Some((hash, expected)) = self.sha512
            && !hex::encode(hash.finalize()).eq_ignore_ascii_case(expected)
        {
            return Err("El SHA-512 del archivo del modpack no coincide".into());
        }
        Ok(true)
    }
}
