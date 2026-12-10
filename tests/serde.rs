#![cfg(feature = "with-serde")]

use atom_syndication::{to_rfc3339, Entry, Feed};

/// Dates serialize as the RFC 3339 strings earlier (chrono-based) releases
/// wrote, with UTC as `Z`, and deserialize back to the same offset.
#[test]
fn serde_dates_are_rfc3339_strings() {
    let entry: Entry = r#"<entry xmlns="http://www.w3.org/2005/Atom"><updated>2017-06-03T15:15:44Z</updated><published>2017-06-01T15:15:44.500-05:00</published></entry>"#
        .parse()
        .unwrap();

    let encoded = serde_json::to_value(&entry).unwrap();
    assert_eq!(encoded["updated"], "2017-06-03T15:15:44Z");
    assert_eq!(encoded["published"], "2017-06-01T15:15:44.500-05:00");

    let decoded: Entry = serde_json::from_value(encoded).unwrap();
    assert_eq!(decoded, entry);
    assert_eq!(
        decoded.published().map(to_rfc3339).as_deref(),
        Some("2017-06-01T15:15:44.500-05:00")
    );
}

#[test]
fn serde_absent_published_is_null() {
    let entry = Entry::default();
    let encoded = serde_json::to_value(&entry).unwrap();
    assert!(encoded["published"].is_null());
    assert_eq!(serde_json::from_value::<Entry>(encoded).unwrap(), entry);
}

#[test]
fn serde_rejects_non_rfc3339_dates() {
    let mut encoded = serde_json::to_value(Feed::default()).unwrap();
    encoded["updated"] = "Sat, 03 Jun 2017 15:15:44 -0500".into();
    assert!(serde_json::from_value::<Feed>(encoded).is_err());
}
