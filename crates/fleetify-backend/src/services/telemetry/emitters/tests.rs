use super::*;

#[test]
fn trunc_caps_strings_at_n_chars() {
    assert_eq!(trunc(Some("hello"), 3), Some("hel".to_string()));
    assert_eq!(trunc(Some("hi"), 3), Some("hi".to_string()));
    assert_eq!(trunc(None, 10), None);
}

#[test]
fn iso_utc_emits_offset_per_cloud_schema() {
    let dt = DateTime::<Utc>::from_timestamp(1_700_000_000, 0).unwrap();
    let s = iso_utc(dt);
    // Must contain offset (`Z` or `+00:00`) for the cloud's zod schema.
    assert!(s.ends_with("+00:00") || s.ends_with('Z'), "got {s}");
}
