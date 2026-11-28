//! Criptografía del protocolo:
//! - Intercambio de llaves UKEY2 (ECDH P-256 + HKDF-SHA256).
//! - Derivación de llaves D2D / SecureMessage.
//! - Cifrado de mensajes: AES-256-CBC + HMAC-SHA256 dentro de `SecureMessage`.
//! - PIN de 4 dígitos que muestran ambos equipos.

use aes::cipher::block_padding::Pkcs7;
use aes::cipher::{BlockDecryptMut, BlockEncryptMut, KeyIvInit};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use p256::ecdh::EphemeralSecret;
use p256::elliptic_curve::sec1::{FromEncodedPoint, ToEncodedPoint};
use p256::{EncodedPoint, PublicKey};
use prost::Message;
use rand::rngs::OsRng;
use rand::RngCore;
use sha2::{Digest, Sha256, Sha512};

use crate::error::{Error, Result};
use crate::proto::securegcm as sg;
use crate::proto::securemessage as sm;

type HmacSha256 = Hmac<Sha256>;
type Aes256CbcEnc = cbc::Encryptor<aes::Aes256>;
type Aes256CbcDec = cbc::Decryptor<aes::Aes256>;

/// Protocolo que se negocia en UKEY2 para la fase cifrada.
pub const NEXT_PROTOCOL: &str = "AES_256_CBC-HMAC_SHA256";

pub fn hkdf_sha256(ikm: &[u8], salt: &[u8], info: &[u8], len: usize) -> Vec<u8> {
    let hk = Hkdf::<Sha256>::new(Some(salt), ikm);
    let mut out = vec![0u8; len];
    hk.expand(info, &mut out).expect("longitud HKDF válida");
    out
}

pub fn sha512(data: &[u8]) -> Vec<u8> {
    Sha512::digest(data).to_vec()
}

pub fn random_bytes(n: usize) -> Vec<u8> {
    let mut v = vec![0u8; n];
    OsRng.fill_bytes(&mut v);
    v
}

/// Par de llaves efímero P-256 para el ECDH de UKEY2.
pub struct Keypair {
    secret: EphemeralSecret,
    public: PublicKey,
}

impl Keypair {
    pub fn generate() -> Self {
        let secret = EphemeralSecret::random(&mut OsRng);
        let public = secret.public_key();
        Self { secret, public }
    }

    /// Llave pública serializada como `securemessage.GenericPublicKey`.
    /// X e Y van como enteros big-endian con signo (complemento a dos, igual
    /// que `BigInteger` de Java): si el bit alto está prendido se antepone 0x00.
    pub fn public_key_proto(&self) -> Vec<u8> {
        let p = self.public.to_encoded_point(false);
        let x = signed_be(p.x().expect("punto no identidad"));
        let y = signed_be(p.y().expect("punto no identidad"));
        sm::GenericPublicKey {
            r#type: sm::PublicKeyType::EcP256 as i32,
            ec_p256_public_key: Some(sm::EcP256PublicKey { x, y }),
            ..Default::default()
        }
        .encode_to_vec()
    }

    /// ECDH y luego SHA-256 del secreto compartido (así lo define UKEY2).
    pub fn diffie_hellman(&self, peer: &PublicKey) -> [u8; 32] {
        let shared = self.secret.diffie_hellman(peer);
        Sha256::digest(shared.raw_secret_bytes()).into()
    }
}

fn signed_be(v: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len() + 1);
    if v.first().is_some_and(|b| b & 0x80 != 0) {
        out.push(0);
    }
    out.extend_from_slice(v);
    out
}

/// Normaliza un entero big-endian (posiblemente con 0x00 de signo o más
/// corto) a exactamente 32 bytes.
fn fixed32(v: &[u8]) -> Result<[u8; 32]> {
    let mut v = v;
    while v.len() > 32 && v[0] == 0 {
        v = &v[1..];
    }
    if v.len() > 32 {
        return Err(Error::Protocol("coordenada EC de más de 32 bytes".into()));
    }
    let mut out = [0u8; 32];
    out[32 - v.len()..].copy_from_slice(v);
    Ok(out)
}

pub fn parse_public_key(generic_public_key: &[u8]) -> Result<PublicKey> {
    let gpk = sm::GenericPublicKey::decode(generic_public_key)?;
    let ec = gpk
        .ec_p256_public_key
        .ok_or_else(|| Error::Protocol("la llave pública no es P-256".into()))?;
    let x = fixed32(&ec.x)?;
    let y = fixed32(&ec.y)?;
    let point = EncodedPoint::from_affine_coordinates(&x.into(), &y.into(), false);
    Option::from(PublicKey::from_encoded_point(&point)).ok_or_else(|| Error::Protocol("punto P-256 inválido".into()))
}

/// Resultado de UKEY2.
pub struct Ukey2Output {
    /// Se usa para calcular el PIN de verificación.
    pub auth_string: Vec<u8>,
    /// Semilla de las llaves de la fase cifrada.
    pub next_secret: Vec<u8>,
}

/// `m1` y `m2` son los `Ukey2Message` serializados (ClientInit y ServerInit),
/// tal cual viajaron por el cable, sin el prefijo de longitud.
pub fn derive_ukey2(dhs: &[u8; 32], m1: &[u8], m2: &[u8]) -> Ukey2Output {
    let info = [m1, m2].concat();
    Ukey2Output {
        auth_string: hkdf_sha256(dhs, b"UKEY2 v1 auth", &info, 32),
        next_secret: hkdf_sha256(dhs, b"UKEY2 v1 next", &info, 32),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// Quien recibe archivos (escucha en TCP y se anuncia por mDNS).
    Server,
    /// Quien envía archivos (se conecta).
    Client,
}

/// Llaves de la fase cifrada, ya acomodadas para un rol.
#[derive(Clone)]
pub struct CipherKeys {
    pub encrypt: Vec<u8>,
    pub send_hmac: Vec<u8>,
    pub decrypt: Vec<u8>,
    pub recv_hmac: Vec<u8>,
}

pub fn derive_cipher_keys(next_secret: &[u8], role: Role) -> CipherKeys {
    let d2d_salt = Sha256::digest(b"D2D");
    let d2d_client = hkdf_sha256(next_secret, &d2d_salt, b"client", 32);
    let d2d_server = hkdf_sha256(next_secret, &d2d_salt, b"server", 32);

    let sm_salt = Sha256::digest(b"SecureMessage");
    let client_enc = hkdf_sha256(&d2d_client, &sm_salt, b"ENC:2", 32);
    let client_sig = hkdf_sha256(&d2d_client, &sm_salt, b"SIG:1", 32);
    let server_enc = hkdf_sha256(&d2d_server, &sm_salt, b"ENC:2", 32);
    let server_sig = hkdf_sha256(&d2d_server, &sm_salt, b"SIG:1", 32);

    match role {
        Role::Server => CipherKeys {
            encrypt: server_enc,
            send_hmac: server_sig,
            decrypt: client_enc,
            recv_hmac: client_sig,
        },
        Role::Client => CipherKeys {
            encrypt: client_enc,
            send_hmac: client_sig,
            decrypt: server_enc,
            recv_hmac: server_sig,
        },
    }
}

/// PIN de 4 dígitos, mismo algoritmo que Chromium/Android
/// (hash polinomial base 31 módulo 9973 sobre bytes con signo).
pub fn pin_code(auth_string: &[u8]) -> String {
    const MODULO: i32 = 9973;
    const BASE: i32 = 31;
    let mut hash: i32 = 0;
    let mut mult: i32 = 1;
    for &b in auth_string {
        let b = b as i8 as i32;
        hash = (hash + b * mult) % MODULO;
        mult = (mult * BASE) % MODULO;
    }
    format!("{:04}", hash.abs())
}

/// Cifra mensajes salientes. Cada mensaje lleva un número de secuencia
/// propio que empieza en 1.
pub struct Encryptor {
    key: Vec<u8>,
    hmac_key: Vec<u8>,
    seq: i32,
}

impl Encryptor {
    pub fn new(keys: &CipherKeys) -> Self {
        Self {
            key: keys.encrypt.clone(),
            hmac_key: keys.send_hmac.clone(),
            seq: 0,
        }
    }

    pub fn seal(&mut self, payload: &[u8]) -> Vec<u8> {
        self.seq += 1;
        let d2d = sg::DeviceToDeviceMessage {
            message: Some(payload.to_vec()),
            sequence_number: Some(self.seq),
        }
        .encode_to_vec();

        let iv = random_bytes(16);
        let body = Aes256CbcEnc::new_from_slices(&self.key, &iv)
            .expect("llave/IV de 32/16 bytes")
            .encrypt_padded_vec_mut::<Pkcs7>(&d2d);

        let metadata = sg::GcmMetadata {
            r#type: sg::Type::DeviceToDeviceMessage as i32,
            version: Some(1),
        }
        .encode_to_vec();

        let header_and_body = sm::HeaderAndBody {
            header: sm::Header {
                signature_scheme: sm::SigScheme::HmacSha256 as i32,
                encryption_scheme: sm::EncScheme::Aes256Cbc as i32,
                iv: Some(iv),
                public_metadata: Some(metadata),
                ..Default::default()
            },
            body,
        }
        .encode_to_vec();

        let mut mac = HmacSha256::new_from_slice(&self.hmac_key).expect("HMAC acepta cualquier llave");
        mac.update(&header_and_body);
        let signature = mac.finalize().into_bytes().to_vec();

        sm::SecureMessage {
            header_and_body,
            signature,
        }
        .encode_to_vec()
    }
}

/// Descifra y verifica mensajes entrantes, comprobando el orden de secuencia.
pub struct Decryptor {
    key: Vec<u8>,
    hmac_key: Vec<u8>,
    seq: i32,
}

impl Decryptor {
    pub fn new(keys: &CipherKeys) -> Self {
        Self {
            key: keys.decrypt.clone(),
            hmac_key: keys.recv_hmac.clone(),
            seq: 0,
        }
    }

    pub fn open(&mut self, data: &[u8]) -> Result<Vec<u8>> {
        let msg = sm::SecureMessage::decode(data)?;

        let mut mac = HmacSha256::new_from_slice(&self.hmac_key).expect("HMAC acepta cualquier llave");
        mac.update(&msg.header_and_body);
        mac.verify_slice(&msg.signature)
            .map_err(|_| Error::Protocol("firma HMAC inválida".into()))?;

        let hb = sm::HeaderAndBody::decode(msg.header_and_body.as_slice())?;
        let iv = hb
            .header
            .iv
            .ok_or_else(|| Error::Protocol("SecureMessage sin IV".into()))?;
        let plain = Aes256CbcDec::new_from_slices(&self.key, &iv)
            .map_err(|_| Error::Protocol("IV de tamaño inválido".into()))?
            .decrypt_padded_vec_mut::<Pkcs7>(&hb.body)
            .map_err(|_| Error::Protocol("relleno AES inválido".into()))?;

        let d2d = sg::DeviceToDeviceMessage::decode(plain.as_slice())?;
        self.seq += 1;
        if d2d.sequence_number != Some(self.seq) {
            return Err(Error::Protocol(format!(
                "secuencia fuera de orden: esperaba {}, llegó {:?}",
                self.seq, d2d.sequence_number
            )));
        }
        Ok(d2d.message.unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ecdh_both_sides_agree() {
        let a = Keypair::generate();
        let b = Keypair::generate();
        let pa = parse_public_key(&a.public_key_proto()).unwrap();
        let pb = parse_public_key(&b.public_key_proto()).unwrap();
        assert_eq!(a.diffie_hellman(&pb), b.diffie_hellman(&pa));
    }

    #[test]
    fn fixed32_handles_sign_byte_and_short_values() {
        let mut v = vec![0u8];
        v.extend([0xFF; 32]);
        assert_eq!(fixed32(&v).unwrap(), [0xFF; 32]);
        assert_eq!(fixed32(&[1, 2]).unwrap()[30..], [1, 2]);
    }

    #[test]
    fn secure_message_roundtrip_between_roles() {
        let secret = random_bytes(32);
        let server = derive_cipher_keys(&secret, Role::Server);
        let client = derive_cipher_keys(&secret, Role::Client);

        let mut s_enc = Encryptor::new(&server);
        let mut c_dec = Decryptor::new(&client);
        for msg in [&b"hola"[..], b"", &[7u8; 1000][..]] {
            assert_eq!(c_dec.open(&s_enc.seal(msg)).unwrap(), msg);
        }

        let mut c_enc = Encryptor::new(&client);
        let mut s_dec = Decryptor::new(&server);
        assert_eq!(s_dec.open(&c_enc.seal(b"adios")).unwrap(), b"adios");
    }

    #[test]
    fn tampered_message_is_rejected() {
        let keys = derive_cipher_keys(&random_bytes(32), Role::Server);
        let peer = derive_cipher_keys(&random_bytes(32), Role::Client);
        let sealed = Encryptor::new(&keys).seal(b"x");
        assert!(Decryptor::new(&peer).open(&sealed).is_err());
    }

    #[test]
    fn pin_is_four_digits_and_deterministic() {
        let auth = random_bytes(32);
        let pin = pin_code(&auth);
        assert_eq!(pin.len(), 4);
        assert_eq!(pin, pin_code(&auth));
        assert_eq!(pin_code(&[]), "0000");
    }
}
