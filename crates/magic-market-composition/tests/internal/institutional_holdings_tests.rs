use super::*;

#[test]
fn institutional_cursor_round_trips() {
    let token = institutional_cursor_token("2026-09-30", "social+basic_pension", "batch-1", 500);
    let (batch, offset) =
        parse_institutional_cursor(&token, "2026-09-30", "social+basic_pension").expect("cursor");
    assert_eq!(batch, "batch-1");
    assert_eq!(offset, 500);
}

#[test]
fn institutional_cursor_rejects_foreign_report_date_or_holder_set() {
    let token = institutional_cursor_token("2026-09-30", "social", "batch-1", 500);
    assert!(parse_institutional_cursor(&token, "2026-06-30", "social").is_err());
    assert!(parse_institutional_cursor(&token, "2026-09-30", "social+basic_pension").is_err());
    assert!(parse_institutional_cursor("v1|bad", "2026-09-30", "social").is_err());
    assert!(parse_institutional_cursor(
        "v1|2026-09-30|social|batch-1|not-a-number",
        "2026-09-30",
        "social"
    )
    .is_err());
}

#[test]
fn institutional_holder_key_is_stable_and_order_sensitive() {
    assert_eq!(
        institutional_holder_key(&[
            InstitutionalHolderType::Social,
            InstitutionalHolderType::BasicPension,
        ]),
        "social+basic_pension"
    );
    assert_eq!(
        institutional_holder_key(&[
            InstitutionalHolderType::BasicPension,
            InstitutionalHolderType::Social,
        ]),
        "basic_pension+social"
    );
}

#[test]
fn institutional_page_bounds_mark_only_the_last_page_complete() {
    assert_eq!(institutional_page_bounds(1_200, 0, 500), (500, false));
    assert_eq!(institutional_page_bounds(1_200, 500, 500), (1_000, false));
    assert_eq!(institutional_page_bounds(1_200, 1_000, 500), (1_200, true));
    assert_eq!(institutional_page_bounds(1_200, 1_200, 500), (1_200, true));
    assert_eq!(institutional_page_bounds(0, 0, 500), (0, true));
}
