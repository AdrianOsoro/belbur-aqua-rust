//! Moving from ed25519-dalek 2 to 3 must change nothing a receipt depends on: every receipt already printed must
//! still check, and nothing that was refused may start to pass.
//!
//! tests/fixtures/dalek2-vectors.json was written with ed25519-dalek 2.2.0 / curve25519-dalek 4.1.3 (what
//! receipt-verify 0.1.0 shipped), before the upgrade, from published TEST seeds: two made from fixed phrases and
//! the app's own test seed (the one in php-signed.json). It holds each key's public key, six payloads with their
//! signatures, and what `verify_strict` decided on hostile inputs. Ed25519 signing is deterministic, so the same
//! seed and message must give the very same 64 bytes under any correct implementation.

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use receipt_verify::{DOMAIN, KEY_ID_LENGTH, Keys, Status, signed_message, verify};
use serde_json::Value;

fn vectors() -> Value {
    serde_json::from_str(include_str!("fixtures/dalek2-vectors.json")).expect("the vectors are JSON")
}

fn seed(key: &Value) -> [u8; 32] {
    STANDARD
        .decode(key["seed_base64"].as_str().unwrap())
        .unwrap()
        .try_into()
        .expect("a 32-byte seed")
}

fn bytes<const N: usize>(base64url: &str) -> [u8; N] {
    URL_SAFE_NO_PAD.decode(base64url).unwrap().try_into().expect("the right length")
}

fn link(payload: &str, signature: &str) -> String {
    format!("https://belbur-aqua.example/verify#{payload}~{signature}")
}

#[test]
fn the_vectors_are_the_ones_described() {
    let vectors = vectors();
    assert_eq!(vectors["domain"].as_str().unwrap(), DOMAIN);
    assert_eq!(vectors["keys"].as_array().unwrap().len(), 3);
    for key in vectors["keys"].as_array().unwrap() {
        assert_eq!(key["receipts"].as_array().unwrap().len(), 6);
    }
    // The third key is the app's own test key: the same seed PHP (libsodium) signed php-signed.json with.
    let php: Value = serde_json::from_str(include_str!("fixtures/php-signed.json")).unwrap();
    assert_eq!(vectors["keys"][2]["seed_base64"], php["test_seed_base64"]);
}

/// The same seed gives the same public key, so the key id printed on every receipt still names it.
#[test]
fn each_seed_gives_the_same_public_key_as_under_dalek_2() {
    for key in vectors()["keys"].as_array().unwrap() {
        let public = URL_SAFE_NO_PAD.encode(SigningKey::from_bytes(&seed(key)).verifying_key().as_bytes());
        assert_eq!(public, key["public_key"].as_str().unwrap());
    }
}

/// Byte for byte: dalek 3 signs each payload exactly as dalek 2 did.
#[test]
fn signing_the_same_payload_gives_the_same_signature_as_under_dalek_2() {
    for key in vectors()["keys"].as_array().unwrap() {
        let signer = SigningKey::from_bytes(&seed(key));
        for receipt in key["receipts"].as_array().unwrap() {
            let payload = receipt["payload"].as_str().unwrap();
            let signature = signer.sign(&signed_message(payload));
            assert_eq!(
                URL_SAFE_NO_PAD.encode(signature.to_bytes()),
                receipt["signature"].as_str().unwrap(),
                "{payload}"
            );
        }
    }
}

/// What matters for receipts already printed: each code signed under dalek 2 is genuine with dalek 3.
#[test]
fn every_code_signed_under_dalek_2_is_genuine() {
    for key in vectors()["keys"].as_array().unwrap() {
        let keys = Keys::parse(&[key["public_key"].as_str().unwrap()]).unwrap();
        for receipt in key["receipts"].as_array().unwrap() {
            let code = link(receipt["payload"].as_str().unwrap(), receipt["signature"].as_str().unwrap());
            let outcome = verify(&code, &keys);
            assert_eq!(outcome.status, Status::Genuine, "{code}: {}", outcome.message);
        }
    }
}

#[test]
fn a_changed_field_or_signature_is_still_not_genuine() {
    for key in vectors()["keys"].as_array().unwrap() {
        let keys = Keys::parse(&[key["public_key"].as_str().unwrap()]).unwrap();
        for receipt in key["receipts"].as_array().unwrap() {
            let payload = receipt["payload"].as_str().unwrap();
            let signature = receipt["signature"].as_str().unwrap();
            // The amount one cent more, another real date, another method: still readable, so only the signature
            // can catch it.
            let fields: Vec<&str> = payload.split('~').collect();
            let (whole, cents) = fields[3].split_once('.').unwrap();
            let cents: u32 = cents.parse().unwrap();
            let amount = if cents < 99 {
                format!("{whole}.{:02}", cents + 1)
            } else {
                format!("{whole}.98")
            };
            let date = if fields[4] == "2026-06-15" { "2026-06-16" } else { "2026-06-15" };
            for changed in [
                payload.replacen(&format!("~{}~", fields[3]), &format!("~{amount}~"), 1),
                payload.replacen(&format!("~{}~", fields[4]), &format!("~{date}~"), 1),
                payload.replacen(&format!("~{}", fields[6]), "~CASHX", 1),
            ] {
                assert_ne!(changed, payload);
                assert_eq!(verify(&link(&changed, signature), &keys).status, Status::Altered, "{changed}");
            }
            // One bit of the signature flipped, in R and in s.
            for byte in [0, 40] {
                let mut flipped: [u8; 64] = bytes(signature);
                flipped[byte] ^= 1;
                let code = link(payload, &URL_SAFE_NO_PAD.encode(flipped));
                assert_eq!(verify(&code, &keys).status, Status::Altered, "{code}");
            }
        }
    }
}

#[test]
fn a_code_signed_with_the_wrong_key_is_not_genuine() {
    let vectors = vectors();
    let [a, b, _] = [0, 1, 2].map(|i| &vectors["keys"][i]);
    let a_keys = Keys::parse(&[a["public_key"].as_str().unwrap()]).unwrap();
    let b_signer = SigningKey::from_bytes(&seed(b));
    for receipt in a["receipts"].as_array().unwrap() {
        let payload = receipt["payload"].as_str().unwrap();
        // Key B signs a payload that names key A: the checker uses A's key, and A did not sign it.
        let forged = URL_SAFE_NO_PAD.encode(b_signer.sign(&signed_message(payload)).to_bytes());
        assert_eq!(verify(&link(payload, &forged), &a_keys).status, Status::Altered, "{payload}");
        // A's genuine signature, checked with B's key only: B's id is not the one in the code.
        let b_keys = Keys::parse(&[b["public_key"].as_str().unwrap()]).unwrap();
        let code = link(payload, receipt["signature"].as_str().unwrap());
        assert_eq!(verify(&code, &b_keys).status, Status::UnknownKey);
        // And at the signature level, B's key refuses A's signature outright.
        let a_signature = Signature::from_bytes(&bytes(receipt["signature"].as_str().unwrap()));
        assert!(
            b_signer
                .verifying_key()
                .verify_strict(&signed_message(payload), &a_signature)
                .is_err()
        );
    }
    assert_ne!(
        a["public_key"].as_str().unwrap()[..KEY_ID_LENGTH],
        b["public_key"].as_str().unwrap()[..KEY_ID_LENGTH]
    );
}

/// verify_strict decides exactly as it did under dalek 2: a non-canonical signature, a weak (small-order) key with
/// a signature that passes the plain equation for any message, an R or key that is not a point, a changed message.
#[test]
fn verify_strict_decides_hostile_inputs_as_under_dalek_2() {
    let vectors = vectors();
    let cases = vectors["verify_strict_cases"].as_array().unwrap();
    assert_eq!(cases.len(), 6);
    for case in cases {
        let name = case["case"].as_str().unwrap();
        let key = VerifyingKey::from_bytes(&bytes(case["public_key"].as_str().unwrap())).ok();
        assert_eq!(key.is_some(), case["key_parses"].as_bool().unwrap(), "{name}: key parses");
        let message = STANDARD.decode(case["message_base64"].as_str().unwrap()).unwrap();
        let signature = Signature::from_bytes(&bytes(case["signature"].as_str().unwrap()));
        let strict = key.map(|k| k.verify_strict(&message, &signature).is_ok());
        assert_eq!(
            serde_json::to_value(strict).unwrap(),
            case["verify_strict"],
            "{name}: verify_strict"
        );
    }
    // Only the genuine case passes.
    let passing: Vec<&str> = cases
        .iter()
        .filter(|c| c["verify_strict"] == Value::Bool(true))
        .map(|c| c["case"].as_str().unwrap())
        .collect();
    assert_eq!(passing, ["genuine"]);
}
