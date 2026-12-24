//! A company with the invoices of the reference case, under rules valid only in 2089 and 2090.

use std::collections::BTreeMap;

use chrono::{DateTime, FixedOffset, NaiveDate};
use db::PgPool;
use db::documents::NewDocument;
use db::rules::{BracketRow, RuleSet};
use engine::Money;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use uuid::Uuid;
use worker::tasks::comparison::{self, RecalculationPayload};

use super::{Env, new_company};

pub const COMPANY_CNPJ: &str = "12345678000199";
pub const CUSTOMER_CNPJ: &str = "98765432000155";
pub const SUPPLIER_CNPJ: &str = "55555555000191";
pub const TEST_RULES: &str = "test-2090";

pub fn date(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).expect("valid date")
}

pub fn at(day: NaiveDate) -> DateTime<FixedOffset> {
    format!("{day}T10:00:00-03:00").parse().expect("valid day")
}

pub fn brl(v: Decimal) -> Money {
    Money::new(v)
}

/// Same numbers as the reference case's rules, valid only in 2090.
pub fn test_rules() -> RuleSet {
    let bracket = |number, limit, rate, deduction| BracketRow {
        annex: "I".into(),
        number,
        rbt12_limit: limit,
        nominal_rate: rate,
        deduction,
        cbs_share: dec!(0.1533),
        ibs_share: dec!(0.0017),
        icms_iss_share: Some(dec!(0.34)),
        iss_cap: None,
    };
    RuleSet {
        version: TEST_RULES.into(),
        effective_from: date(2090, 1, 1),
        effective_to: Some(date(2090, 12, 31)),
        cbs_rate: dec!(0.104),
        ibs_rate: dec!(0.001),
        legal_source: "integration tests only".into(),
        validated: false,
        validated_by: None,
        validated_on: None,
        revenue_sublimit: Some(dec!(360000)),
        rate_reductions: BTreeMap::from([
            ("regulated_professions".to_owned(), dec!(0.3)),
            ("essential_items".to_owned(), dec!(0.6)),
            ("zero_rated".to_owned(), dec!(1)),
        ]),
        test_rates: false,
        brackets: vec![
            bracket(1, dec!(180000), dec!(0.04), dec!(0)),
            bracket(2, dec!(360000), dec!(0.073), dec!(5940)),
        ],
    }
}

/// The year before the rules start, with CBS and IBS only shown on invoices.
pub fn test_rates_2089() -> RuleSet {
    RuleSet {
        version: "test-2089-rates".into(),
        effective_from: date(2089, 1, 1),
        effective_to: Some(date(2089, 12, 31)),
        cbs_rate: dec!(0.009),
        ibs_rate: dec!(0.001),
        test_rates: true,
        revenue_sublimit: None,
        rate_reductions: BTreeMap::new(),
        brackets: Vec::new(),
        ..test_rules()
    }
}

pub async fn load_test_rules(pool: &PgPool) {
    for set in [test_rules(), test_rates_2089()] {
        let json = serde_json::to_string(&set).expect("serializes");
        comparison::load_rules(pool, &json, None)
            .await
            .expect("loads");
    }
}

pub struct Doc {
    pub direction: &'static str,
    pub purpose: &'static str,
    pub day: NaiveDate,
    pub total: Decimal,
    pub cbs: Decimal,
    pub simples_cbs: Decimal,
    pub issuer: &'static str,
    pub issuer_crt: Option<i16>,
    pub cfop: &'static str,
    pub recipient: Option<(&'static str, &'static str)>,
}

pub async fn insert(pool: &PgPool, company_id: Uuid, doc: &Doc) -> String {
    let access_key = format!("TEST{}", Uuid::new_v4().simple());
    let mut conn = pool.acquire().await.expect("connection");
    let new = NewDocument {
        company_id,
        access_key: access_key.clone(),
        direction: doc.direction,
        doc_type: "nfe55",
        purpose: doc.purpose,
        issued_at: at(doc.day),
        accrual_date: doc.day,
        issuer_cnpj: Some(doc.issuer.into()),
        issuer_crt: doc.issuer_crt,
        issuer_ibs_cbs_regime: None,
        recipient_tax_id: doc.recipient.map(|(_, id)| id.to_owned()),
        recipient_kind: doc.recipient.map(|(kind, _)| kind),
        total: doc.total,
        revenue: doc.total,
        icms: dec!(0),
        iss: dec!(0),
        cbs: doc.cbs,
        ibs: dec!(0),
        simples_cbs: doc.simples_cbs,
        simples_ibs: dec!(0),
        pis: dec!(0),
        cofins: dec!(0),
        cbs_ibs_informed: !doc.cbs.is_zero(),
        revenue_by_cfop: vec![(doc.cfop.into(), doc.total)],
        exported_service: false,
        xml_key: format!("xml/test/{access_key}.xml.gz"),
        xml_sha256: "0".repeat(64),
        keep_until: date(2096, 12, 31),
        import_batch_id: None,
    };
    db::documents::insert_document(&mut conn, &new, &[])
        .await
        .expect("inserts");
    access_key
}

pub fn sale(
    day: NaiveDate,
    total: Decimal,
    recipient: Option<(&'static str, &'static str)>,
) -> Doc {
    Doc {
        direction: "outbound",
        purpose: "normal",
        day,
        total,
        cbs: dec!(0),
        simples_cbs: dec!(0),
        issuer: COMPANY_CNPJ,
        issuer_crt: Some(1),
        cfop: "5102",
        recipient,
    }
}

/// The reference case's month: R$ 5,000 to a standard-regime company, R$ 5,000 to
/// consumers, R$ 6,000 of purchases plus R$ 630 of CBS and IBS on top from a CRT 3 supplier.
pub async fn reference_month(pool: &PgPool, company_id: Uuid) {
    let day = date(2090, 1, 15);
    insert(
        pool,
        company_id,
        &sale(day, dec!(5000), Some(("cnpj", CUSTOMER_CNPJ))),
    )
    .await;
    insert(pool, company_id, &sale(day, dec!(3000), None)).await;
    insert(
        pool,
        company_id,
        &sale(day, dec!(2000), Some(("cpf", "12345678909"))),
    )
    .await;
    insert(
        pool,
        company_id,
        &Doc {
            direction: "inbound",
            purpose: "normal",
            day,
            total: dec!(6000),
            cbs: dec!(630),
            simples_cbs: dec!(0),
            issuer: SUPPLIER_CNPJ,
            issuer_crt: Some(3),
            cfop: "5102",
            recipient: Some(("cnpj", COMPANY_CNPJ)),
        },
    )
    .await;
}

pub fn january(company_id: Uuid) -> RecalculationPayload {
    RecalculationPayload {
        company_id,
        period_from: date(2090, 1, 1),
        period_to: date(2090, 1, 31),
        rules_on: None,
    }
}

/// A company with the reference month, whose customer is confirmed as standard regime.
pub async fn reference_company(env: &Env) -> db::companies::Company {
    load_test_rules(&env.pool).await;
    let company = new_company(env, COMPANY_CNPJ).await;
    db::companies::set_rbt12(&env.pool, company.id, Some(dec!(120000)))
        .await
        .expect("rbt12");
    reference_month(&env.pool, company.id).await;
    db::comparison::classify_customer(&env.pool, company.id, CUSTOMER_CNPJ, "standard")
        .await
        .expect("classifies");
    company
}
