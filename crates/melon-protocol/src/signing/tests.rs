use super::*;
use rsa::pkcs8::{EncodePrivateKey, EncodePublicKey};

fn key(bits: usize) -> rsa::PrivateKey {
    rsa::PrivateKey::new(&mut rand::rng(), bits).unwrap()
}

fn signature(byte: u8) -> MessageSignature {
    Box::new([byte; 256])
}

/// A pair whose public key the `services` key vouches for.
fn vouched_pair(services: &rsa::PrivateKey, profile: uuid::Uuid) -> ProfileKeyPair {
    use rsa::signature::{SignatureEncoding, Signer};
    let player = key(2048);
    let key_der = player
        .to_public_key()
        .to_public_key_der()
        .unwrap()
        .into_vec();
    let mut public = PublicKeyData {
        expires_at_millis: now_millis() + 60_000,
        key_der,
        key_signature: Vec::new(),
    };
    let mut payload = profile.as_bytes().to_vec();
    payload.extend_from_slice(&public.expires_at_millis.to_be_bytes());
    payload.extend_from_slice(&public.key_der);
    public.key_signature = rsa::pkcs1v15::SigningKey::<sha1::Sha1>::new(services.clone())
        .sign(&payload)
        .to_vec();
    let private_der = player.to_pkcs8_der().unwrap();
    ProfileKeyPair::new(private_der.as_bytes(), public, 0).unwrap()
}

fn services_of(services: &rsa::PrivateKey) -> ServicesKeys {
    let der = services
        .to_public_key()
        .to_public_key_der()
        .unwrap()
        .into_vec();
    ServicesKeys::from_der([der.as_slice()])
}

fn body(content: &str) -> Body {
    Body {
        content: content.to_owned(),
        timestamp_millis: now_millis(),
        salt: 42,
        last_seen: Vec::new(),
    }
}

#[test]
fn checksums_follow_java() {
    let mut bytes = [0u8; 256];
    bytes[255] = 0xFF;
    // `Arrays.hashCode`: 31^256 wraps, and the last byte counts as -1.
    let expected = (0..256).fold(1i32, |h, i| {
        h.wrapping_mul(31)
            .wrapping_add(if i == 255 { -1 } else { 0 })
    });
    assert_eq!(signature_checksum(&bytes), expected);
    assert_eq!(last_seen_checksum(&[]), 1);
}

#[test]
fn a_signed_chain_verifies_in_order_only() {
    let services = key(2048);
    let profile = uuid::Uuid::new_v4();
    let mut local = LocalSession::new(profile, vouched_pair(&services, profile));
    let verifier = local
        .public_key()
        .validate(&services_of(&services), profile)
        .unwrap();
    let mut validator = Validator::keyed(RemoteSession::new(
        local.session_id,
        local.public_key().clone(),
        verifier,
    ));
    let first = body("hello");
    let first_signature = local.sign(&first).unwrap();
    let second = body("again");
    let second_signature = local.sign(&second).unwrap();
    let link = |index| Link {
        index,
        sender: profile,
        session: local.session_id,
    };
    let now = now_millis();
    assert!(
        validator
            .update_and_validate(link(0), Some(&first_signature), &first, now)
            .is_some()
    );
    assert!(
        validator
            .update_and_validate(link(1), Some(&second_signature), &second, now)
            .is_some()
    );
    // A replayed older link breaks the chain for good.
    assert!(
        validator
            .update_and_validate(link(0), Some(&first_signature), &first, now)
            .is_none()
    );
    assert!(
        validator
            .update_and_validate(link(1), Some(&second_signature), &second, now)
            .is_none()
    );
}

#[test]
fn a_changed_message_fails_its_signature() {
    let services = key(2048);
    let profile = uuid::Uuid::new_v4();
    let mut local = LocalSession::new(profile, vouched_pair(&services, profile));
    let verifier = local
        .public_key()
        .validate(&services_of(&services), profile)
        .unwrap();
    let mut validator = Validator::keyed(RemoteSession::new(
        local.session_id,
        local.public_key().clone(),
        verifier,
    ));
    let signed = body("hello");
    let signature = local.sign(&signed).unwrap();
    let link = Link::root(profile, local.session_id);
    assert!(
        validator
            .update_and_validate(link, Some(&signature), &body("hullo"), now_millis())
            .is_none()
    );
}

#[test]
fn a_key_from_someone_else_is_refused() {
    let services = key(2048);
    let profile = uuid::Uuid::new_v4();
    let pair = vouched_pair(&services, profile);
    assert_eq!(
        pair.public
            .validate(&services_of(&services), uuid::Uuid::new_v4())
            .err(),
        Some(KeyError::InvalidSignature)
    );
    assert_eq!(
        pair.public
            .validate(&services_of(&key(2048)), profile)
            .err(),
        Some(KeyError::InvalidSignature)
    );
}

#[test]
fn unsigned_and_rejected_fallbacks() {
    let link = Link::root(uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
    let accepted = Validator::fallback(false)
        .update_and_validate(link, Some(&signature(1)), &body("x"), 0)
        .unwrap();
    assert_eq!(accepted.signature, None);
    assert_eq!(accepted.link, Link::unsigned(link.sender));
    assert!(
        Validator::fallback(true)
            .update_and_validate(link, None, &body("x"), 0)
            .is_none()
    );
}

#[test]
fn the_tracker_acknowledges_shown_messages() {
    let mut tracker = LastSeenTracker::default();
    assert!(tracker.add_pending(&signature(1), true));
    assert!(!tracker.add_pending(&signature(1), true));
    assert!(tracker.add_pending(&signature(2), false));
    assert!(tracker.add_pending(&signature(3), true));
    tracker.ignore_pending(&signature(3));
    let update = tracker.update();
    assert_eq!(update.offset, 3);
    assert_eq!(update.last_seen, vec![signature(1)]);
    // Slot 0 is 17 places after the tail (3 entries into 20 slots).
    assert_eq!(update.acknowledged, 1 << 17);
    assert_eq!(update.checksum, last_seen_checksum(&[signature(1)]));
    let mut wire = Vec::new();
    update.write(&mut wire).unwrap();
    assert_eq!(wire, [3, 0, 0, 2, update.checksum]);
}

#[test]
fn the_cache_puts_new_signatures_first() {
    let mut cache = SignatureCache::default();
    cache.push(&[signature(1), signature(2)], Some(&signature(3)));
    assert_eq!(cache.get(0), Some(&signature(3)));
    assert_eq!(cache.get(1), Some(&signature(2)));
    assert_eq!(cache.get(2), Some(&signature(1)));
    cache.push(&[signature(1)], Some(&signature(4)));
    assert_eq!(cache.get(0), Some(&signature(4)));
    assert_eq!(cache.get(1), Some(&signature(1)));
    assert_eq!(cache.get(2), Some(&signature(3)));
    assert_eq!(cache.get(3), Some(&signature(2)));
    let packed = PackedSignature::pack(&signature(1), &cache);
    assert_eq!(packed, PackedSignature::Id(1));
    let mut wire = Vec::new();
    packed.write(&mut wire).unwrap();
    assert_eq!(wire, [2]);
    let mut reader = crate::reader::Reader::new(&wire);
    let read = PackedSignature::read(&mut reader).unwrap();
    assert_eq!(read.unpack(&cache), Some(signature(1)));
    assert_eq!(PackedSignature::Id(200).unpack(&cache), None);
}

#[test]
fn public_key_data_round_trips() {
    let data = PublicKeyData {
        expires_at_millis: 1_700_000_000_000,
        key_der: vec![1, 2, 3],
        key_signature: vec![4; 300],
    };
    let mut wire = Vec::new();
    data.write(&mut wire).unwrap();
    let mut reader = crate::reader::Reader::new(&wire);
    assert_eq!(PublicKeyData::read(&mut reader).unwrap(), data);
}
