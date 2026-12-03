//! Receipt codes signed by the app (PHP, libsodium) must check here, and any change to them must not.
//!
//! tests/fixtures/php-signed.json is written by belbur-aqua's `tools/receipt-verify/export-fixtures.php` with a
//! published test key; re-run it there if the payload format changes.

use receipt_verify::{Keys, Status, verify};
use serde_json::Value;

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/php-signed.json")).expect("the fixture is JSON")
}

fn keys(fixture: &Value) -> Keys {
    Keys::parse(&[fixture["public_key"].as_str().unwrap()]).expect("the test key is a key")
}

fn links(fixture: &Value) -> Vec<String> {
    fixture["receipts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["link"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn every_receipt_php_signed_is_genuine_with_its_facts() {
    let fixture = fixture();
    let keys = keys(&fixture);
    for receipt in fixture["receipts"].as_array().unwrap() {
        let outcome = verify(receipt["link"].as_str().unwrap(), &keys);
        assert_eq!(outcome.status, Status::Genuine, "{}", outcome.message);
        assert!(outcome.genuine);
        let facts = outcome.facts.unwrap();
        let expected = &receipt["facts"];
        assert_eq!(
            [&facts.receipt, &facts.amount, &facts.paid_on, &facts.customer, &facts.method],
            ["receipt", "amount", "paid_on", "customer", "method"].map(|f| expected[f].as_str().unwrap()),
        );
    }
}

#[test]
fn the_page_says_what_was_paid_in_one_sentence() {
    let fixture = fixture();
    let outcome = verify(&links(&fixture)[0], &keys(&fixture));
    assert_eq!(
        outcome.message,
        "Genuine receipt: KES 3,728.75 paid 10 Oct 2026 (M-Pesa), receipt R-01838 for customer 13672."
    );
    let large = verify(&links(&fixture)[3], &keys(&fixture));
    assert_eq!(large.facts.unwrap().amount_display, "KES 999,999,999,999.99");
}

#[test]
fn the_part_after_the_hash_alone_or_percent_encoded_also_checks() {
    let fixture = fixture();
    let keys = keys(&fixture);
    for link in links(&fixture) {
        let fragment = link.split_once('#').unwrap().1;
        assert!(verify(fragment, &keys).genuine);
        assert!(verify(&format!("  {}\n", fragment.replace('~', "%7E").replace('/', "%2F")), &keys).genuine);
    }
}

/// The reason for all this: a receipt edited to show more money, another day, or someone else's number.
#[test]
fn a_changed_amount_date_or_number_is_not_genuine() {
    let fixture = fixture();
    let keys = keys(&fixture);
    let link = &links(&fixture)[0];
    for (from, to) in [
        ("~3728.75~", "~3828.75~"),
        ("~3728.75~", "~37280.75~"),
        ("~2026-10-10~", "~2026-10-11~"),
        ("~R-01838~", "~R-01839~"),
        ("~13672~", "~13673~"),
        ("~MPESA~", "~CASH~"),
    ] {
        let changed = link.replacen(from, to, 1);
        assert_ne!(&changed, link);
        let outcome = verify(&changed, &keys);
        assert_eq!(outcome.status, Status::Altered, "{from} → {to}");
        assert!(!outcome.genuine);
        assert!(outcome.message.starts_with("NOT genuine: this code says "), "{}", outcome.message);
    }
    // One signature on another receipt's details.
    let other = &links(&fixture)[1];
    let swapped = format!("{}~{}", other.rsplit_once('~').unwrap().0, link.rsplit_once('~').unwrap().1);
    assert_eq!(verify(&swapped, &keys).status, Status::Altered);
}

#[test]
fn a_changed_signature_is_not_genuine() {
    let fixture = fixture();
    let link = &links(&fixture)[1];
    let (payload, signature) = link.rsplit_once('~').unwrap();
    let mut flipped: Vec<char> = signature.chars().collect();
    flipped[10] = if flipped[10] == 'A' { 'B' } else { 'A' };
    let changed = format!("{payload}~{}", flipped.into_iter().collect::<String>());
    assert_eq!(verify(&changed, &keys(&fixture)).status, Status::Altered);
}

#[test]
fn a_code_signed_with_a_key_not_listed_cannot_be_confirmed() {
    let fixture = fixture();
    // Another valid key (the Ed25519 base point) is all the checker knows.
    let stranger = Keys::parse(&["WGZmZmZmZmZmZmZmZmZmZmZmZmZmZmZmZmZmZmZmZmY"]).unwrap();
    let outcome = verify(&links(&fixture)[0], &stranger);
    assert_eq!(outcome.status, Status::UnknownKey);
    assert!(outcome.message.contains("signed with key iplRyzIx"), "{}", outcome.message);
    // A key id changed in the code is the same: no key to check it with.
    let changed = links(&fixture)[0].replacen("~iplRyzIx~", "~iplRyzIy~", 1);
    assert_eq!(verify(&changed, &keys(&fixture)).status, Status::UnknownKey);
    // A retired key listed beside the current one still checks the receipts it signed.
    let both = Keys::parse(&[
        "WGZmZmZmZmZmZmZmZmZmZmZmZmZmZmZmZmZmZmZmZmY",
        fixture["public_key"].as_str().unwrap(),
    ])
    .unwrap();
    assert!(verify(&links(&fixture)[0], &both).genuine);
}

#[test]
fn what_is_not_a_receipt_code_is_unreadable_not_genuine() {
    let fixture = fixture();
    let keys = keys(&fixture);
    let link = &links(&fixture)[0];
    let (payload, signature) = link.split_once('#').unwrap().1.rsplit_once('~').unwrap();
    for (code, why) in [
        (String::new(), "nothing after the #"),
        ("https://belbur-aqua.example/verify#".to_string(), "nothing after the #"),
        ("hello".to_string(), "no signature"),
        (link.replacen("#1~", "#2~", 1), "version \"2\""),
        (format!("{payload}~extra~{signature}"), "9 parts"),
        (link.replacen("~3728.75~", "~3728.7~", 1), "amount"),
        (link.replacen("~3728.75~", "~3,728.75~", 1), "amount"),
        (link.replacen("~2026-10-10~", "~2026-02-30~", 1), "date"),
        (link.replacen("~13672~", "~136 72~", 1), "customer number"),
        (link.replacen("~MPESA~", "~mpesa~", 1), "payment method"),
        (format!("{payload}~{}", &signature[1..]), "signature"),
        (link.replacen("~13672~", "~13%6~", 1), "%-escape"),
    ] {
        let outcome = verify(&code, &keys);
        assert_eq!(outcome.status, Status::Unreadable, "{code}");
        assert_eq!(outcome.facts, None);
        assert!(outcome.message.contains(why), "{code}: {}", outcome.message);
    }
}

#[test]
fn a_public_key_that_is_not_one_is_refused() {
    for bad in [
        "",
        "not a key",
        "iplRyzIxRF9LKkaxpIfl1382G4w0M8PcDTmANXzrhZ",
        "iplRyzIxRF9LKkaxpIfl1382G4w0M8PcDTmANXzrhZkA",
    ] {
        assert!(Keys::parse(&[bad]).is_err(), "{bad}");
    }
    assert!(Keys::parse::<&str>(&[]).is_err());
    assert!(Keys::parse(&["iplRyzIxRF9LKkaxpIfl1382G4w0M8PcDTmANXzrhZk="]).is_ok());
}
