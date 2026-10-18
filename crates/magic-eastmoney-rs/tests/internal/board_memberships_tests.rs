use magic_market_core::{AssetClass, BoardCategory, Exchange, InstrumentId};

use crate::board_memberships::{
    parse_stock_board_memberships, validate_instruments, MAX_EASTMONEY_BOARD_MEMBERSHIP_INSTRUMENTS,
};

fn instrument(code: &str) -> InstrumentId {
    InstrumentId::new(Exchange::Shanghai, code, AssetClass::Equity).unwrap()
}

fn fixture(code: &str, industry: &str, region: &str, concepts: &str) -> Vec<u8> {
    format!(
        r#"{{"rc":0,"data":{{"f57":"{code}","f58":"X","f127":"{industry}","f128":"{region}","f129":"{concepts}"}}}}"#
    )
    .into_bytes()
}

#[test]
fn parses_industry_concepts_and_region_in_source_order() {
    let rows = parse_stock_board_memberships(
        &fixture("600519", "白酒Ⅱ", "贵州板块", "酿酒概念,白酒"),
        &instrument("600519"),
    )
    .unwrap();
    assert_eq!(
        rows,
        vec![
            (BoardCategory::Industry, "白酒Ⅱ".to_owned()),
            (BoardCategory::Concept, "酿酒概念".to_owned()),
            (BoardCategory::Concept, "白酒".to_owned()),
            (BoardCategory::Region, "贵州板块".to_owned()),
        ]
    );
}

#[test]
fn placeholder_names_are_not_memberships() {
    let rows =
        parse_stock_board_memberships(&fixture("600519", "-", "-", "白酒"), &instrument("600519"))
            .unwrap();
    assert_eq!(rows, vec![(BoardCategory::Concept, "白酒".to_owned())]);
}

#[test]
fn a_stock_page_without_any_board_is_an_explicit_failure() {
    let error =
        parse_stock_board_memberships(&fixture("600519", "-", "-", "-"), &instrument("600519"))
            .unwrap_err();
    assert!(error.to_string().contains("no board membership"));
}

#[test]
fn source_code_must_match_the_requested_instrument() {
    let error = parse_stock_board_memberships(
        &fixture("600000", "银行", "上海板块", "金融"),
        &instrument("600519"),
    )
    .unwrap_err();
    assert!(error.to_string().contains("does not match"));
}

#[test]
fn duplicate_and_oversized_requests_are_rejected_before_transport() {
    let one = instrument("600519");
    assert!(validate_instruments(&[]).is_err());
    assert!(validate_instruments(&[one.clone(), one]).is_err());

    let many = (0..=MAX_EASTMONEY_BOARD_MEMBERSHIP_INSTRUMENTS)
        .map(|index| instrument(&format!("{:06}", 600000 + index)))
        .collect::<Vec<_>>();
    assert!(validate_instruments(&many).is_err());
}

#[test]
fn non_equity_instruments_are_rejected() {
    let index = InstrumentId::new(Exchange::Shanghai, "600519", AssetClass::Index).unwrap();
    assert!(validate_instruments(&[index]).is_err());
}
