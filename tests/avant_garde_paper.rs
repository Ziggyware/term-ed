//! Integration tests for AV-82 Paper Post Couriers
//! (docs/avant-garde-paper-post.md) and the eighty-three-feature registry.

use termed::avant::paper_post::{CourierSnap, HOLES, courier_route, sheet_footer, sheet_header};
use termed::avant::{FEATURES, by_id, enabled_features};
use termed::config::Preferences;

#[test]
fn registry_now_spans_eighty_three_features() {
    assert_eq!(FEATURES.len(), 83);
    assert_eq!(by_id("AV-81").unwrap().name, "Agent Face Theatre");
    assert_eq!(by_id("AV-82").unwrap().name, "Paper Post Couriers");
    assert_eq!(by_id("AV-83").unwrap().name, "Ultra Luxe Demoscene");
    assert!(by_id("AV-84").is_none());
    let mut prefs = Preferences::default();
    assert_eq!(enabled_features(&prefs.avant).len(), 83);
    prefs.avant.disabled = vec!["AV-82".into()];
    assert_eq!(enabled_features(&prefs.avant).len(), 82);
    prefs.validate().unwrap();
    prefs.avant.disabled = vec!["AV-84".into()];
    assert!(prefs.validate().is_err());
}

#[test]
fn diff_sheets_carry_margins_holes_and_stamps() {
    let header = sheet_header("src/main.rs", 40);
    assert_eq!(header.chars().count(), 40);
    assert!(header.starts_with(HOLES));
    assert!(header.contains("sheet · src/main.rs"), "{header}");
    // The stamp counts what the sheet filed.
    assert_eq!(sheet_footer(7, 3), "✎ filed: +7 −3");
    assert_eq!(sheet_footer(0, 1), "✎ filed: +0 −1");
}

#[test]
fn couriers_haul_the_envelope_from_post_to_lead() {
    let couriers = vec![
        CourierSnap {
            name: "helper".into(),
            carrying: true,
        },
        CourierSnap {
            name: "scout".into(),
            carrying: true,
        },
    ];
    let at = |t: f64| courier_route("post", &couriers, "termed", t).unwrap();
    let pos = |s: &str| s.chars().position(|c| c == '✉').unwrap();
    assert!(pos(&at(0.05)) < pos(&at(1.45)), "first leg: {}", at(0.05));
    assert!(pos(&at(1.45)) < pos(&at(2.85)), "second leg: {}", at(1.45));
    assert!(at(0.05).starts_with("⌂ post"));
    assert!(at(0.05).ends_with("termed"));
    assert!(at(0.05).contains("helper") || at(0.05).contains('✉'));
    // Deterministic: same tick, same paper route.
    assert_eq!(at(3.3), at(3.3));

    // All delivered: the envelope rests in the gap just before the
    // lead's (intact) name.
    let done = vec![CourierSnap {
        name: "helper".into(),
        carrying: false,
    }];
    let row = courier_route("post", &done, "termed", 42.0).unwrap();
    assert_eq!(
        pos(&row),
        row[..row.find("termed").unwrap()].chars().count() - 1,
        "{row}"
    );

    // No couriers on the route: no postcard row at all.
    assert!(courier_route("post", &[], "termed", 1.0).is_none());
}
