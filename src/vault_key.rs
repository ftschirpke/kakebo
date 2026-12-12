use std::str::FromStr;

use age::{
    pq, scrypt,
    secrecy::{ExposeSecret, SecretString},
};

use crate::errors::KakeboError;

pub struct VaultKey {
    identity: pq::Identity,
}

impl VaultKey {
    pub fn generate() -> Self {
        Self {
            identity: pq::Identity::generate(),
        }
    }

    pub fn locked_with(&self, password: &str) -> Result<Vec<u8>, KakeboError> {
        let password_lock = scrypt::Recipient::new(SecretString::from(password.to_owned()));
        let identity_file = format!("{}\n", self.identity.to_string().expose_secret());
        Ok(age::encrypt(&password_lock, identity_file.as_bytes())?)
    }

    pub fn unlocked_with(password: &str, locked_key: &[u8]) -> Result<Self, KakeboError> {
        let password_lock = scrypt::Identity::new(SecretString::from(password.to_owned()));
        let identity_file = String::from_utf8(age::decrypt(&password_lock, locked_key)?)
            .map_err(|_| KakeboError::InvalidKeyFile("not text".to_string()))?;
        let identity = pq::Identity::from_str(identity_file.trim())
            .map_err(|reason| KakeboError::InvalidKeyFile(reason.to_string()))?;
        Ok(Self { identity })
    }

    pub fn encrypt(&self, content: &[u8]) -> Result<Vec<u8>, KakeboError> {
        Ok(age::encrypt(&self.identity.to_public(), content)?)
    }

    pub fn decrypt(&self, encrypted_content: &[u8]) -> Result<Vec<u8>, KakeboError> {
        Ok(age::decrypt(&self.identity, encrypted_content)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONTENT: &[u8] = b"\"groceries\"\n\"restaurant\"\n";
    const AGE_HEADER: &[u8] = b"age-encryption.org/v1";

    #[test]
    fn content_survives_encryption_and_is_unreadable_in_between() {
        let key = VaultKey::generate();

        let encrypted_content = key.encrypt(CONTENT).unwrap();

        assert!(encrypted_content.starts_with(AGE_HEADER));
        assert!(!encrypted_content
            .windows(b"groceries".len())
            .any(|window| window == b"groceries"));
        assert_eq!(key.decrypt(&encrypted_content).unwrap(), CONTENT);
    }

    #[test]
    fn other_key_cannot_decrypt() {
        let encrypted_content = VaultKey::generate().encrypt(CONTENT).unwrap();

        let decrypted = VaultKey::generate().decrypt(&encrypted_content);

        assert!(matches!(decrypted, Err(KakeboError::Decryption(_))));
    }

    #[test]
    fn unencrypted_content_rejected() {
        let decrypted = VaultKey::generate().decrypt(CONTENT);

        assert!(matches!(decrypted, Err(KakeboError::Decryption(_))));
    }

    #[test]
    fn key_recovered_with_password_only() {
        let key = VaultKey::generate();
        let encrypted_content = key.encrypt(CONTENT).unwrap();

        let locked_key = key.locked_with("correct horse").unwrap();
        let recovered = VaultKey::unlocked_with("correct horse", &locked_key).unwrap();
        let with_wrong_password = VaultKey::unlocked_with("battery staple", &locked_key);

        assert!(locked_key.starts_with(AGE_HEADER));
        assert_eq!(recovered.decrypt(&encrypted_content).unwrap(), CONTENT);
        assert!(matches!(
            with_wrong_password,
            Err(KakeboError::Decryption(_))
        ));
    }

    #[test]
    fn locked_key_does_not_contain_secret_key_text() {
        let key = VaultKey::generate();
        let secret_key_text = key.identity.to_string().expose_secret().to_owned();

        let locked_key = key.locked_with("correct horse").unwrap();

        assert!(!locked_key
            .windows(secret_key_text.len())
            .any(|window| window == secret_key_text.as_bytes()));
    }
}
