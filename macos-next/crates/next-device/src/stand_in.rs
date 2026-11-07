//! A software P-256 key in the enclave's place, for tests (here and in the crates that sign with one): never in the
//! app, as the SwiftUI app's stand-in is a simulator's debug build's alone. And the check the node makes.

use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_FIXED, ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair, UnparsedPublicKey};

use crate::{Problem, Signer};

pub struct StandIn {
    pair: EcdsaKeyPair,
    rng: SystemRandom,
}

impl StandIn {
    /// A fresh key.
    pub fn new() -> StandIn {
        let rng = SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).expect("a P-256 key");
        let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref(), &rng).expect("its own PKCS#8");
        StandIn { pair, rng }
    }

    /// A known key (a test vector's): its scalar and its X9.63 public half.
    pub fn from_scalar(scalar: &[u8], public: &[u8]) -> StandIn {
        let rng = SystemRandom::new();
        let pair = EcdsaKeyPair::from_private_key_and_public_key(&ECDSA_P256_SHA256_FIXED_SIGNING, scalar, public, &rng)
            .expect("a scalar and its public key");
        StandIn { pair, rng }
    }
}

impl Default for StandIn {
    fn default() -> Self {
        StandIn::new()
    }
}

impl Signer for StandIn {
    fn public_key(&self) -> Result<[u8; 65], Problem> {
        self.pair.public_key().as_ref().try_into().map_err(|_| Problem::Enclave)
    }

    fn sign(&self, data: &[u8]) -> Result<[u8; 64], Problem> {
        let sig = self.pair.sign(&self.rng, data).map_err(|_| Problem::Enclave)?;
        sig.as_ref().try_into().map_err(|_| Problem::Enclave)
    }
}

/// Whether `signature` (raw r ‖ s) is `public`'s (X9.63) over `data`, as the node checks it.
pub fn verify(public: &[u8], data: &[u8], signature: &[u8]) -> bool {
    UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, public).verify(data, signature).is_ok()
}
