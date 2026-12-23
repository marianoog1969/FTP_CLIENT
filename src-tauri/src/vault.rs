//! Cifrado con una clave maestra, para llevar contraseñas en un archivo.

use argon2::{Algorithm, Argon2, Params, Version};
use base64::{engine::general_purpose::STANDARD, Engine};
use ring::{
    aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM, NONCE_LEN},
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize};

use crate::error::{AppError, Result};

/// Letras que tiene que tener la clave como mínimo.
pub const MIN_LENGTH: usize = 10;

#[derive(Serialize, Deserialize)]
pub struct Sealed {
    salt: String,
    nonce: String,
    data: String,
}

/// Argon2id con 64 MB y tres pasadas: probar claves a lo bruto sale caro.
fn derive(password: &str, salt: &[u8]) -> Result<LessSafeKey> {
    let failed = |_| AppError::other("No se ha podido preparar la clave.");
    let params = Params::new(64 << 10, 3, 1, Some(32)).map_err(failed)?;
    let mut key = [0u8; 32];
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(password.as_bytes(), salt, &mut key)
        .map_err(failed)?;
    let key = UnboundKey::new(&AES_256_GCM, &key).expect("mide lo que pide AES-256");
    Ok(LessSafeKey::new(key))
}

pub fn seal(password: &str, plain: &[u8]) -> Result<Sealed> {
    if password.chars().count() < MIN_LENGTH {
        return Err(AppError::other(format!("La clave tiene que tener al menos {MIN_LENGTH} caracteres.")));
    }
    let (mut salt, mut nonce) = ([0u8; 16], [0u8; NONCE_LEN]);
    let random = SystemRandom::new();
    random
        .fill(&mut salt)
        .and_then(|()| random.fill(&mut nonce))
        .map_err(|_| AppError::other("Windows no ha podido generar números al azar."))?;
    let mut data = plain.to_vec();
    derive(password, &salt)?
        .seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::empty(), &mut data)
        .map_err(|_| AppError::other("No se ha podido cifrar."))?;
    Ok(Sealed { salt: STANDARD.encode(salt), nonce: STANDARD.encode(nonce), data: STANDARD.encode(data) })
}

pub fn open(password: &str, sealed: &Sealed) -> Result<Vec<u8>> {
    let damaged = || AppError::other("El archivo está dañado.");
    let decode = |text: &str| STANDARD.decode(text).map_err(|_| damaged());
    let nonce: [u8; NONCE_LEN] = decode(&sealed.nonce)?.try_into().map_err(|_| damaged())?;
    let mut data = decode(&sealed.data)?;
    let plain = derive(password, &decode(&sealed.salt)?)?
        .open_in_place(Nonce::assume_unique_for_key(nonce), Aad::empty(), &mut data)
        .map_err(|_| AppError::other("Esa no es la clave con la que se exportó."))?;
    Ok(plain.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_only_with_the_same_key() {
        let sealed = seal("una clave larga", "contraseña ñ".as_bytes()).unwrap();
        assert_eq!(open("una clave larga", &sealed).unwrap(), "contraseña ñ".as_bytes());
        assert!(open("otra clave larga", &sealed).is_err());
        assert!(seal("corta", b"x").is_err());
    }
}
