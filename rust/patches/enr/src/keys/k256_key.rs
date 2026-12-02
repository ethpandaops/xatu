//! An implementation for `EnrKey` for `k256::ecdsa::SigningKey`

use super::{EnrKey, EnrKeyUnambiguous, EnrPublicKey, SigningError};
use crate::Key;
use alloy_rlp::{Decodable, Error as DecoderError};
use bytes::Bytes;
use k256::{
    AffinePoint, CompressedPoint,
    ecdsa::{Signature, SigningKey, VerifyingKey, signature::RandomizedDigestSigner},
    elliptic_curve::{
        point::DecompressPoint,
        sec1::{Coordinates, ToSec1Point},
        subtle::Choice,
    },
};
use rand::rngs::SysRng;
use sha3::{Digest, Keccak256};
use std::collections::BTreeMap;

/// The ENR key that stores the public key in the ENR record.
pub const ENR_KEY: &str = "secp256k1";

impl EnrKey for SigningKey {
    type PublicKey = VerifyingKey;

    fn sign_v4(&self, msg: &[u8]) -> Result<Vec<u8>, SigningError> {
        // take a keccak256 hash then sign.
        let signature: Signature = self
            .try_sign_digest_with_rng(&mut SysRng, |digest: &mut Keccak256| {
                digest.update(msg);
                Ok(())
            })
            .map_err(|_| SigningError::new("failed to sign"))?;

        Ok(signature.to_vec())
    }

    fn public(&self) -> Self::PublicKey {
        *self.verifying_key()
    }

    fn enr_to_public(content: &BTreeMap<Key, Bytes>) -> Result<Self::PublicKey, DecoderError> {
        let pubkey_bytes = content
            .get(ENR_KEY.as_bytes())
            .ok_or(DecoderError::Custom("Unknown signature"))?;

        // Decode the RLP
        let pubkey_bytes = Bytes::decode(&mut pubkey_bytes.as_ref())?;

        Self::decode_public(&pubkey_bytes)
    }
}

impl EnrKeyUnambiguous for SigningKey {
    fn decode_public(bytes: &[u8]) -> Result<Self::PublicKey, DecoderError> {
        // should be encoded in compressed form, i.e 33 byte raw secp256k1 public key
        VerifyingKey::from_sec1_bytes(bytes)
            .map_err(|_| DecoderError::Custom("Invalid Secp256k1 Signature"))
    }
}

impl EnrPublicKey for VerifyingKey {
    type Raw = CompressedPoint;
    type RawUncompressed = [u8; 64];

    fn verify_v4(&self, msg: &[u8], sig: &[u8]) -> bool {
        #[cfg(feature = "rust-secp256k1")]
        {
            let point = self.to_sec1_point(false);
            let (Ok(sig), Ok(key)) = (
                secp256k1::ecdsa::Signature::from_compact(sig),
                secp256k1::PublicKey::from_slice(point.as_bytes()),
            ) else {
                return false;
            };
            let digest: [u8; 32] = Keccak256::digest(msg).into();
            sig.verify(secp256k1::Message::from_digest(digest), &key)
                .is_ok()
        }
        #[cfg(not(feature = "rust-secp256k1"))]
        {
            use k256::ecdsa::signature::DigestVerifier;
            if let Ok(sig) = k256::ecdsa::Signature::try_from(sig) {
                return self
                    .verify_digest(
                        |digest: &mut Keccak256| {
                            digest.update(msg);
                            Ok(())
                        },
                        &sig,
                    )
                    .is_ok();
            }
            false
        }
    }

    fn encode(&self) -> Self::Raw {
        // serialize in compressed form: 33 bytes
        self.into()
    }

    fn encode_uncompressed(&self) -> Self::RawUncompressed {
        let p = self.to_sec1_point(false);
        let (x, y) = match p.coordinates() {
            Coordinates::Compact { .. } | Coordinates::Identity => unreachable!(),
            Coordinates::Compressed { x, y_is_odd } => (
                x,
                *AffinePoint::decompress(x, Choice::from(u8::from(y_is_odd)))
                    .unwrap()
                    .to_sec1_point(false)
                    .y()
                    .unwrap(),
            ),
            Coordinates::Uncompressed { x, y } => (x, *y),
        };

        let mut coords = [0; 64];
        coords[..32].copy_from_slice(x);
        coords[32..].copy_from_slice(&y);

        coords
    }

    fn enr_key(&self) -> Key {
        ENR_KEY.into()
    }
}
