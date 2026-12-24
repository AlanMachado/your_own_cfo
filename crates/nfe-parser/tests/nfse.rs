//! Parsing of the synthetic service invoices in `fixtures/xml/services`.

use std::path::PathBuf;

use engine::Money;
use nfe_parser::{
    Direction, DocumentType, FiscalDocument, ParseError, ParsedFile, Purpose, TaxId, direction,
    parse,
};
use rust_decimal::Decimal;
use rust_decimal_macros::dec;

const PROVIDER: &str = "23456789000100";

fn fixture(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/xml/services")
        .join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("fixture {}: {e}", path.display()))
}

/// A fixture with some text replaced.
fn edited(name: &str, replacements: &[(&str, &str)]) -> Result<ParsedFile, ParseError> {
    let mut xml = fixture(name);
    for (from, to) in replacements {
        assert!(xml.contains(from), "{name} has {from}");
        xml = xml.replace(from, to);
    }
    parse(xml.as_bytes())
}

fn edited_document(name: &str, replacements: &[(&str, &str)]) -> FiscalDocument {
    match edited(name, replacements) {
        Ok(ParsedFile::Document(d)) => *d,
        other => panic!("expected a document, got {other:?}"),
    }
}

fn document(name: &str) -> FiscalDocument {
    edited_document(name, &[])
}

fn brl(v: Decimal) -> Money {
    Money::new(v)
}

#[test]
fn parses_a_sale_in_the_current_layout() {
    let d = document("nfse_v102_sale.xml");
    assert_eq!(d.doc_type, DocumentType::NfseNational);
    assert_eq!(
        d.access_key,
        "23044002223456789000100000000000000127030000100A17"
    );
    assert_eq!(d.issuer_cnpj.as_deref(), Some(PROVIDER));
    assert_eq!(d.recipient, Some(TaxId::Cnpj("98765432000155".into())));
    assert_eq!(d.purpose, Purpose::Normal);
    // R$ 8,000 less the unconditional discount of R$ 500.
    assert_eq!(d.revenue, brl(dec!(7500)));
    assert_eq!(d.total, d.revenue);
    assert_eq!((d.issuer_crt, d.ibs_cbs_regime), (Some(1), None));
    assert_eq!(d.simples_cbs, brl(dec!(69.44)));
    assert_eq!(d.simples_ibs, brl(dec!(0.77)));
    assert_eq!(d.cbs, Money::ZERO);
    assert!(d.cbs_ibs_informed);
    assert!(d.revenue_by_cfop.is_empty() && d.installments.is_empty());
    assert!(!d.exported_service);
    assert_eq!(direction(&d, PROVIDER), Some(Direction::Outbound));
    assert_eq!(direction(&d, "98765432000155"), Some(Direction::Inbound));
    assert_eq!(direction(&d, "11111111000191"), None);
}

#[test]
fn the_service_counts_in_the_month_it_was_provided() {
    let d = document("nfse_v101_consumer.xml");
    assert_eq!(d.issued_at.to_rfc3339(), "2027-04-02T10:00:00-03:00");
    assert_eq!(d.accrual_date.to_string(), "2027-03-31");
    assert_eq!(d.recipient, Some(TaxId::Cpf("12345678909".into())));
    // Layout 1.01 without the CBS and IBS group.
    assert!(!d.cbs_ibs_informed);
    assert_eq!(d.simples_cbs, Money::ZERO);
}

#[test]
fn credit_of_a_purchase_comes_from_the_supplier_regime() {
    let standard = document("nfse_v102_purchase.xml");
    assert_eq!(direction(&standard, PROVIDER), Some(Direction::Inbound));
    assert_eq!(standard.issuer_crt, Some(3));
    assert_eq!(standard.total, brl(dec!(1000)));
    assert_eq!(standard.iss, brl(dec!(20)));
    assert_eq!(standard.cbs, brl(dec!(101.92)));
    assert_eq!(standard.ibs, brl(dec!(0.98)));

    let simples = document("nfse_v102_purchase_simples.xml");
    assert_eq!(simples.issuer_crt, Some(1));
    assert_eq!(simples.cbs, Money::ZERO);
    assert_eq!(simples.simples_cbs, brl(dec!(4.63)));
}

#[test]
fn provider_regimes_use_the_codes_of_the_nfe() {
    let regime = |option: &str, simples: &str, ibs_cbs: &str| {
        let d = edited_document(
            "nfse_v102_purchase_simples.xml",
            &[
                (
                    "<opSimpNac>3</opSimpNac>",
                    &format!("<opSimpNac>{option}</opSimpNac>"),
                ),
                (
                    "<regApTribSN>1</regApTribSN>",
                    &format!("<regApTribSN>{simples}</regApTribSN>"),
                ),
                (
                    "<regApIBSCBSSN>1</regApIBSCBSSN>",
                    &format!("<regApIBSCBSSN>{ibs_cbs}</regApIBSCBSSN>"),
                ),
            ],
        );
        (d.issuer_crt, d.ibs_cbs_regime)
    };
    assert_eq!(regime("1", "1", "1"), (Some(3), None));
    assert_eq!(regime("2", "1", "1"), (Some(4), None), "MEI");
    assert_eq!(regime("3", "1", "1"), (Some(1), None), "pure");
    assert_eq!(regime("3", "1", "3"), (Some(1), Some(1)), "hybrid");
    assert_eq!(regime("3", "2", "1"), (Some(2), None), "above the sublimit");
    assert_eq!(
        regime("3", "1", "2"),
        (Some(2), None),
        "IBS outside the DAS"
    );
    let (crt, pending) = regime("4", "1", "1");
    assert_eq!(crt, Some(3));
    assert!(
        pending.is_some_and(|code| code > 1),
        "option not decided yet"
    );

    let unknown = [("<opSimpNac>3</opSimpNac>", "<opSimpNac>9</opSimpNac>")];
    let error = edited("nfse_v102_sale.xml", &unknown).expect_err("unknown option");
    assert_eq!(error.code(), "INVALID_FIELD");
}

#[test]
fn an_exported_service_has_no_identified_customer() {
    let d = document("nfse_v102_export.xml");
    assert!(d.exported_service);
    assert_eq!(d.recipient, None);
    assert_eq!(d.revenue, brl(dec!(4000)));
}

#[test]
fn a_provider_without_cnpj_is_accepted_on_a_purchase() {
    let d = edited_document(
        "nfse_v102_purchase.xml",
        &[(
            "<prest>\n          <CNPJ>55555555000190</CNPJ>",
            "<prest>\n          <CPF>12345678909</CPF>",
        )],
    );
    assert_eq!(d.issuer_cnpj, None);
    assert_eq!(direction(&d, PROVIDER), Some(Direction::Inbound));
}

#[test]
fn adjustment_notes_are_found_in_both_layouts() {
    let purpose =
        |replacement: (&str, &str)| edited_document("nfse_v102_sale.xml", &[replacement]).purpose;
    let field = "<finNFSe>0</finNFSe>";
    assert_eq!(
        purpose((field, "<finNFSe>1</finNFSe>")),
        Purpose::CreditNote
    );
    assert_eq!(purpose((field, "<finNFSe>2</finNFSe>")), Purpose::DebitNote);
    // Layout 1.01: inside the CBS and IBS group of the declaration.
    let old = edited_document(
        "nfse_v101_consumer.xml",
        &[(
            "</infDPS>",
            "<IBSCBS><finNFSe>0</finNFSe></IBSCBS></infDPS>",
        )],
    );
    assert_eq!(old.purpose, Purpose::Normal);
}

#[test]
fn a_replacement_names_the_invoice_it_replaces() {
    let old = document("nfse_v101_replaced.xml");
    let new = document("nfse_v102_replacement.xml");
    assert_eq!(new.replaces.as_ref(), Some(&old.access_key));
    assert_eq!(old.replaces, None);
}

#[test]
fn only_events_that_cancel_are_read() {
    match parse(fixture("nfse_cancellation.xml").as_bytes()) {
        Ok(ParsedFile::Cancellation(c)) => {
            assert_eq!(c.access_key, document("nfse_v101_cancelled.xml").access_key);
            assert_eq!(c.at.to_rfc3339(), "2027-03-13T09:00:00-03:00");
        }
        other => panic!("expected a cancellation, got {other:?}"),
    }
    for kind in ["e105102", "e105104", "e305101"] {
        let event = edited("nfse_cancellation.xml", &[("e101101", kind)]);
        assert!(matches!(event, Ok(ParsedFile::Cancellation(_))), "{kind}");
    }
    // Asking the city to cancel is not a cancellation yet; nor is a customer's confirmation.
    for kind in ["e101103", "e203202"] {
        let error = edited("nfse_cancellation.xml", &[("e101101", kind)]).expect_err(kind);
        assert_eq!(error.code(), "UNSUPPORTED_TYPE");
    }
}

#[test]
fn test_documents_and_other_statuses_are_refused() {
    let test = [("<tpAmb>1</tpAmb>", "<tpAmb>2</tpAmb>")];
    for name in ["nfse_v102_sale.xml", "nfse_cancellation.xml"] {
        let error = edited(name, &test).expect_err("no fiscal value");
        assert_eq!(error.code(), "TEST_DOCUMENT");
    }
    let status = [("<cStat>100</cStat>", "<cStat>204</cStat>")];
    let error = edited("nfse_v102_sale.xml", &status).expect_err("not generated");
    assert_eq!(error, ParseError::NotAuthorized);
}

#[test]
fn missing_fields_are_named() {
    let without_date = [("dCompet>", "other>")];
    let error = edited("nfse_v102_sale.xml", &without_date).expect_err("required");
    assert_eq!(error, ParseError::MissingField("dCompet"));
}
