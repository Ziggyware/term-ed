//! Integration tests for AV-83 Ultra Luxe Demoscene
//! (docs/avant-garde-demoscene.md) and the eighty-three-feature registry.

use termed::avant::demoscene::{
    CHROME_STOPS, COPPER_STOPS, LUXE_TITLE, PLASMA_STOPS, chrome_color, copper_color, dim_rgb,
    gradient, plasma_value, sparkle_suffix,
};
use termed::avant::{FEATURES, by_id, enabled_features};
use termed::config::Preferences;

#[test]
fn registry_now_spans_eighty_three_features() {
    assert_eq!(FEATURES.len(), 83);
    assert_eq!(by_id("AV-82").unwrap().name, "Paper Post Couriers");
    assert_eq!(by_id("AV-83").unwrap().name, "Ultra Luxe Demoscene");
    assert!(by_id("AV-84").is_none());
    let mut prefs = Preferences::default();
    assert_eq!(enabled_features(&prefs.avant).len(), 83);
    prefs.avant.disabled = vec!["AV-83".into()];
    assert_eq!(enabled_features(&prefs.avant).len(), 82);
    prefs.validate().unwrap();
    prefs.avant.disabled = vec!["AV-84".into()];
    assert!(prefs.validate().is_err());
}

#[test]
fn luxe_ramps_wrap_and_span_the_spectrum() {
    for stops in [&CHROME_STOPS[..], &PLASMA_STOPS[..], &COPPER_STOPS[..]] {
        assert_eq!(gradient(stops, 0.0), stops[0]);
        assert_eq!(
            gradient(stops, 1.0),
            stops[0],
            "cycle wraps to the first stop"
        );
        assert_eq!(gradient(stops, 2.5), gradient(stops, 0.5));
        assert_eq!(gradient(stops, -0.25), gradient(stops, 0.75));
    }
    assert_eq!(dim_rgb((200, 100, 50), 0.5), (100, 50, 25));
    assert_eq!(dim_rgb((200, 100, 50), 2.0), (200, 100, 50), "clamped");
    assert_eq!(dim_rgb((200, 100, 50), -1.0), (0, 0, 0), "clamped");
}

#[test]
fn chrome_copper_and_plasma_all_animate() {
    // Chrome sheen: differs along the row and over time.
    assert_ne!(chrome_color(1.0, 2), chrome_color(1.0, 14));
    assert_ne!(chrome_color(1.0, 6), chrome_color(4.0, 6));
    // Copper list: the band pattern at t and t+2 differ somewhere.
    let column = |t: f64| (0..10).map(|y| copper_color(t, 4, y)).collect::<Vec<_>>();
    assert_ne!(column(0.0), column(2.0));
    // Plasma: bounded field, evolving colour.
    for i in 0..50 {
        let v = plasma_value(i as f64 * 0.9, i as f64 * 0.4, i as f64 * 0.23);
        assert!((0.0..=1.0).contains(&v), "{v}");
    }
    assert!(LUXE_TITLE.contains("ULTRA LUXE"));
}

#[test]
fn starfield_is_a_deterministic_sky() {
    let a = sparkle_suffix(80, 3.0, 4242);
    assert_eq!(a.chars().count(), 80);
    assert_eq!(a, sparkle_suffix(80, 3.0, 4242));
    assert_ne!(a, sparkle_suffix(80, 9.0, 4242), "stars drift with tick");
    let sky: String = (0..20).map(|i| sparkle_suffix(80, i as f64, 777)).collect();
    assert!(sky.contains('✦') || sky.contains('✧'), "somewhere, stars");
}
