//! Parsing of the synthetic XMLs in `fixtures/xml`.

use std::path::PathBuf;

use engine::Money;
use nfe_parser::{
    Direction, DocumentType, FiscalDocument, OperationType, ParseError, ParsedFile, Purpose, TaxId,
    direction, parse,
};
use rust_decimal::Decimal;
use rust_decimal_macros::dec;

fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/xml")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("fixture {}: {e}", path.display()))
}

fn document(name: &str) -> FiscalDocument {
    match parse(&fixture(name)) {
        Ok(ParsedFile::Document(d)) => *d,
        other => panic!("expected a document, got {other:?}"),
    }
}

#[test]
fn parses_authorized_nfe() {
    let d = document("nfe55_authorized.xml");
    assert_eq!(d.doc_type, DocumentType::Nfe55);
    assert_eq!(d.access_key, "23270112345678000199550010000000011000000010");
    assert_eq!(d.issued_at.to_rfc3339(), "2027-01-15T10:30:00-03:00");
    assert_eq!(d.issuer_cnpj.as_deref(), Some("12345678000199"));
    assert_eq!(d.issuer_crt, Some(1));
    assert_eq!(d.ibs_cbs_regime, Some(1));
    assert_eq!(d.operation, OperationType::Exit);
    assert_eq!(d.purpose, Purpose::Normal);
    assert_eq!(by_cfop(&d), [("5102", dec!(9938.00))]);
    assert!(d.cbs_ibs_informed);
    assert_eq!(d.revenue, Money::new(dec!(9938.00)));
    assert_eq!(d.recipient, Some(TaxId::Cnpj("98765432000155".into())));
    assert_eq!(d.total, Money::new(dec!(9938.00)));
    assert_eq!(d.cbs, Money::new(dec!(1033.55)));
    assert_eq!(d.ibs, Money::new(dec!(9.94)));
    assert_eq!(d.icms, Money::ZERO);
    assert_eq!(d.installments.len(), 2);
    assert_eq!(d.installments[1].due_date.to_string(), "2027-03-16");
    assert_eq!(d.installments[1].amount, Money::new(dec!(5490.74)));
}

#[test]
fn direction_depends_on_the_company() {
    let d = document("nfe55_authorized.xml");
    assert_eq!(direction(&d, "12345678000199"), Some(Direction::Outbound));
    assert_eq!(direction(&d, "98765432000155"), Some(Direction::Inbound));
    assert_eq!(direction(&d, "11111111000111"), None);
}

#[test]
fn parses_nfce_without_recipient() {
    let d = document("nfce65_authorized.xml");
    assert_eq!(d.doc_type, DocumentType::Nfce65);
    assert_eq!(d.recipient, None);
    assert_eq!(d.total, Money::new(dec!(150.00)));
    assert_eq!(d.cbs, Money::ZERO);
    assert!(d.installments.is_empty());
    // Pure Simples issuer: CBS and IBS inside the DAS, none under the standard regime.
    assert_eq!(d.ibs_cbs_regime, None);
    assert_eq!(d.simples_cbs, Money::new(dec!(0.92)));
    assert_eq!(d.simples_ibs, Money::new(dec!(0.01)));
}

/// The authorized NF-e with some text replaced.
fn edited(replacements: &[(&str, &str)]) -> Result<FiscalDocument, ParseError> {
    let mut xml = String::from_utf8(fixture("nfe55_authorized.xml")).expect("utf-8");
    for (from, to) in replacements {
        assert!(xml.contains(from), "fixture has {from}");
        xml = xml.replace(from, to);
    }
    parse(xml.as_bytes()).map(|file| match file {
        ParsedFile::Document(d) => *d,
        other => panic!("expected a document, got {other:?}"),
    })
}

#[test]
fn revenue_leaves_out_icms_st_and_ipi() {
    let d = edited(&[
        (
            "<vICMS>0.00</vICMS>",
            "<vICMS>0.00</vICMS><vST>200.00</vST><vFrete>50.00</vFrete><vSeg>10.00</vSeg>\
             <vDesc>38.00</vDesc><vIPI>100.00</vIPI><vOutro>5.00</vOutro>",
        ),
        ("<vNF>9938.00</vNF>", "<vNF>10265.00</vNF>"),
    ])
    .expect("parses");
    assert_eq!(d.revenue, Money::new(dec!(9965.00)));
    assert_eq!(d.total, Money::new(dec!(10265.00)));
}

#[test]
fn entry_issued_by_the_company_is_inbound() {
    let d = edited(&[
        ("<tpNF>1</tpNF>", "<tpNF>0</tpNF>"),
        ("<finNFe>1</finNFe>", "<finNFe>4</finNFe>"),
    ])
    .expect("parses");
    assert_eq!(d.purpose, Purpose::Return);
    assert_eq!(direction(&d, "12345678000199"), Some(Direction::Inbound));
    assert_eq!(direction(&d, "98765432000155"), Some(Direction::Outbound));
}

fn by_cfop(d: &FiscalDocument) -> Vec<(&str, Decimal)> {
    d.revenue_by_cfop
        .iter()
        .map(|(cfop, revenue)| (cfop.as_str(), revenue.value()))
        .collect()
}

#[test]
fn splits_revenue_by_cfop_item_by_item() {
    // Optional fields are present in some items only: each must stay with its own item.
    let d = edited(&[
        (
            "</det>",
            "</det>\
             <det nItem=\"2\"><prod><CFOP>5910</CFOP><vProd>40.00</vProd><vDesc>1.50</vDesc>\
             <indTot>1</indTot></prod></det>\
             <det nItem=\"3\"><prod><CFOP>5102</CFOP><vProd>20.00</vProd><vFrete>5.00</vFrete>\
             <indTot>1</indTot></prod></det>\
             <det nItem=\"4\"><prod><CFOP>5949</CFOP><vProd>99.00</vProd><indTot>0</indTot>\
             </prod></det>",
        ),
        (
            "          <vProd>9938.00</vProd>\n          <vNF>",
            "          <vProd>9998.00</vProd><vFrete>5.00</vFrete><vDesc>1.50</vDesc><vNF>",
        ),
    ])
    .expect("parses");
    assert_eq!(
        by_cfop(&d),
        [("5102", dec!(9963.00)), ("5910", dec!(38.50))]
    );
    let sum: Money = d.revenue_by_cfop.values().copied().sum();
    assert_eq!(sum, d.revenue);
}

#[test]
fn tells_missing_tax_group_from_zero_tax() {
    let zero = edited(&[
        ("<vCBS>1033.55</vCBS>", "<vCBS>0.00</vCBS>"),
        ("<vIBS>9.94</vIBS>", "<vIBS>0.00</vIBS>"),
    ])
    .expect("parses");
    assert!(zero.cbs_ibs_informed);
    assert_eq!(zero.cbs, Money::ZERO);

    let old = edited(&[
        ("IBSCBSTot", "ignored"),
        (
            "<vICMS>0.00</vICMS>",
            "<vICMS>0.00</vICMS><vPIS>16.50</vPIS><vCOFINS>76.00</vCOFINS>",
        ),
    ])
    .expect("parses");
    assert!(!old.cbs_ibs_informed);
    assert_eq!(old.pis, Money::new(dec!(16.50)));
    assert_eq!(old.cofins, Money::new(dec!(76.00)));
}

#[test]
fn unknown_purpose_is_rejected() {
    let error = edited(&[("<finNFe>1</finNFe>", "<finNFe>9</finNFe>")]).expect_err("rejected");
    assert_eq!(error.code(), "INVALID_FIELD");
}

#[test]
fn parses_cancellation_event() {
    match parse(&fixture("nfe_cancellation.xml")) {
        Ok(ParsedFile::Cancellation(c)) => {
            assert_eq!(c.access_key, "23270112345678000199550010000000011000000010");
            assert_eq!(c.at.to_rfc3339(), "2027-01-20T09:00:00-03:00");
        }
        other => panic!("expected a cancellation, got {other:?}"),
    }
}

#[test]
fn rejects_unauthorized_nfe() {
    let error = parse(&fixture("nfe55_unauthorized.xml")).expect_err("must reject");
    assert_eq!(error, ParseError::NotAuthorized);
    assert_eq!(error.code(), "NOT_AUTHORIZED");
}

#[test]
fn rejects_an_nfe_of_the_test_environment() {
    let test = [("<mod>55</mod>", "<mod>55</mod><tpAmb>2</tpAmb>")];
    assert_eq!(edited(&test), Err(ParseError::TestDocument));
}

/// The date the issuer sees, even when it is already the next year in UTC.
#[test]
fn an_nfe_counts_on_the_day_it_was_issued() {
    let d = edited(&[("2027-01-15T10:30:00-03:00", "2026-12-31T23:30:00-03:00")]).expect("parses");
    assert_eq!(d.accrual_date.to_string(), "2026-12-31");
    assert_eq!(d.replaces, None);
}

#[test]
fn cte_is_not_supported() {
    assert_eq!(
        parse(&fixture("cte.xml")),
        Err(ParseError::UnsupportedType("cteProc".into()))
    );
}

#[test]
fn rejects_broken_xml() {
    let error = parse(b"<nfeProc><NFe></nfeProc>").expect_err("malformed");
    assert_eq!(error.code(), "INVALID_XML");
    assert_eq!(parse(b"").expect_err("empty").code(), "INVALID_XML");
}

#[test]
fn rejects_key_with_wrong_check_digit() {
    let xml = String::from_utf8(fixture("nfe55_authorized.xml"))
        .expect("utf-8")
        .replace(
            "Id=\"NFe23270112345678000199550010000000011000000010\"",
            "Id=\"NFe23270112345678000199550010000000011000000019\"",
        );
    assert_eq!(
        parse(xml.as_bytes()).expect_err("invalid key").code(),
        "INVALID_ACCESS_KEY"
    );
}
