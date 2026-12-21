//! Parsing of imported fiscal documents: NF-e (model 55), NFC-e (model 65),
//! cancellation events and, soon, the national NFS-e.
//!
//! The file type is recognized by the XML root element, never by the file name.
//! The path of each field is in the "Formatos de importação" section of the technical analysis.

pub mod access_key;
pub mod error;
mod xml_index;

use chrono::{DateTime, FixedOffset, NaiveDate};
use engine::Money;
use rust_decimal::Decimal;
use std::str::FromStr;

pub use error::ParseError;
use xml_index::{XmlIndex, index_xml};

/// NF-e and NFC-e cancellation event code.
const CANCELLATION_EVENT: &str = "110111";
/// Event statuses "registered" (135) and "registered after the deadline" (155).
const EVENT_REGISTERED: [&str; 2] = ["135", "155"];
/// NF-e status "authorized for use".
const AUTHORIZED: &str = "100";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocumentType {
    Nfe55,
    Nfce65,
    NfseNational,
}

/// Brazilian taxpayer id: CPF for individuals, CNPJ for companies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TaxId {
    Cpf(String),
    Cnpj(String),
}

/// Invoice installment ("duplicata").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installment {
    pub number: String,
    pub due_date: NaiveDate,
    pub amount: Money,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FiscalDocument {
    pub doc_type: DocumentType,
    pub access_key: String,
    pub issued_at: DateTime<FixedOffset>,
    pub issuer_cnpj: String,
    /// NF-e tax regime code (CRT): 1 = Simples Nacional, 3 = standard regime (creditable).
    pub issuer_crt: Option<u8>,
    /// Absent on an NFC-e for an unidentified consumer.
    pub recipient: Option<TaxId>,
    pub total: Money,
    pub icms: Money,
    pub iss: Money,
    pub cbs: Money,
    pub ibs: Money,
    pub installments: Vec<Installment>,
}

impl FiscalDocument {
    /// The issuer is in the standard regime, so the purchase generates CBS and IBS credit.
    pub fn issuer_in_standard_regime(&self) -> bool {
        self.issuer_crt == Some(3)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CancellationEvent {
    pub access_key: String,
    pub at: DateTime<FixedOffset>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParsedFile {
    Document(Box<FiscalDocument>),
    Cancellation(CancellationEvent),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Inbound,
    Outbound,
}

/// Direction of the document for the company. `None` when it is neither issuer nor recipient.
pub fn direction(doc: &FiscalDocument, company_cnpj: &str) -> Option<Direction> {
    if doc.issuer_cnpj == company_cnpj {
        Some(Direction::Outbound)
    } else if doc.recipient == Some(TaxId::Cnpj(company_cnpj.to_owned())) {
        Some(Direction::Inbound)
    } else {
        None
    }
}

/// Parses an XML file and returns the document or event it contains.
pub fn parse(xml: &[u8]) -> Result<ParsedFile, ParseError> {
    let idx = index_xml(xml)?;
    match idx.root.as_deref() {
        Some("nfeProc") => parse_nfe(&idx).map(|d| ParsedFile::Document(Box::new(d))),
        Some("NFe") => Err(ParseError::NotAuthorized),
        Some("procEventoNFe") => parse_event(&idx),
        Some("NFSe") => Err(ParseError::NotImplemented(
            "national NFS-e: field paths must be checked against the official layout first",
        )),
        Some(other) => Err(ParseError::UnsupportedType(other.to_owned())),
        None => Err(ParseError::InvalidXml("empty document".into())),
    }
}

fn parse_nfe(idx: &XmlIndex) -> Result<FiscalDocument, ParseError> {
    const INF: &str = "nfeProc/NFe/infNFe";
    let at = |suffix: &str| format!("{INF}/{suffix}");

    if idx.text("nfeProc/protNFe/infProt/cStat") != Some(AUTHORIZED) {
        return Err(ParseError::NotAuthorized);
    }

    let access_key =
        access_key::validate(idx.id(INF).ok_or(ParseError::MissingField("infNFe/@Id"))?)?;
    let doc_type = match required(idx, &at("ide/mod"), "ide/mod")? {
        "55" => DocumentType::Nfe55,
        "65" => DocumentType::Nfce65,
        other => return Err(ParseError::UnsupportedType(format!("model {other}"))),
    };

    let recipient = idx
        .text(&at("dest/CNPJ"))
        .map(|v| TaxId::Cnpj(v.to_owned()))
        .or_else(|| idx.text(&at("dest/CPF")).map(|v| TaxId::Cpf(v.to_owned())));

    let issuer_crt = idx
        .text(&at("emit/CRT"))
        .map(|v| {
            v.parse::<u8>().map_err(|_| ParseError::InvalidField {
                field: "emit/CRT",
                value: v.to_owned(),
            })
        })
        .transpose()?;

    Ok(FiscalDocument {
        doc_type,
        access_key,
        issued_at: datetime(required(idx, &at("ide/dhEmi"), "ide/dhEmi")?, "ide/dhEmi")?,
        issuer_cnpj: required(idx, &at("emit/CNPJ"), "emit/CNPJ")?.to_owned(),
        issuer_crt,
        recipient,
        total: money(
            required(idx, &at("total/ICMSTot/vNF"), "total/ICMSTot/vNF")?,
            "total/ICMSTot/vNF",
        )?,
        icms: optional_money(idx, &at("total/ICMSTot/vICMS"), "total/ICMSTot/vICMS")?,
        iss: optional_money(idx, &at("total/ISSQNtot/vISS"), "total/ISSQNtot/vISS")?,
        cbs: optional_money(idx, &at("total/IBSCBSTot/gCBS/vCBS"), "IBSCBSTot/gCBS/vCBS")?,
        ibs: optional_money(idx, &at("total/IBSCBSTot/gIBS/vIBS"), "IBSCBSTot/gIBS/vIBS")?,
        installments: installments(idx, &at("cobr/dup"))?,
    })
}

fn parse_event(idx: &XmlIndex) -> Result<ParsedFile, ParseError> {
    const INF: &str = "procEventoNFe/evento/infEvento";
    let kind = required(idx, &format!("{INF}/tpEvento"), "tpEvento")?;
    if kind != CANCELLATION_EVENT {
        return Err(ParseError::UnsupportedType(format!("event {kind}")));
    }
    let status = idx.text("procEventoNFe/retEvento/infEvento/cStat");
    if !status.is_some_and(|s| EVENT_REGISTERED.contains(&s)) {
        return Err(ParseError::NotAuthorized);
    }
    Ok(ParsedFile::Cancellation(CancellationEvent {
        access_key: access_key::validate(required(idx, &format!("{INF}/chNFe"), "chNFe")?)?,
        at: datetime(
            required(idx, &format!("{INF}/dhEvento"), "dhEvento")?,
            "dhEvento",
        )?,
    }))
}

fn installments(idx: &XmlIndex, base: &str) -> Result<Vec<Installment>, ParseError> {
    let numbers = idx.texts(&format!("{base}/nDup"));
    let due_dates = idx.texts(&format!("{base}/dVenc"));
    let amounts = idx.texts(&format!("{base}/vDup"));
    if numbers.len() != due_dates.len() || numbers.len() != amounts.len() {
        return Err(ParseError::InvalidField {
            field: "cobr/dup",
            value: "incomplete installment".into(),
        });
    }
    numbers
        .iter()
        .zip(due_dates)
        .zip(amounts)
        .map(|((number, due), amount)| {
            Ok(Installment {
                number: number.clone(),
                due_date: NaiveDate::parse_from_str(due, "%Y-%m-%d").map_err(|_| {
                    ParseError::InvalidField {
                        field: "cobr/dup/dVenc",
                        value: due.clone(),
                    }
                })?,
                amount: money(amount, "cobr/dup/vDup")?,
            })
        })
        .collect()
}

fn required<'a>(idx: &'a XmlIndex, path: &str, name: &'static str) -> Result<&'a str, ParseError> {
    idx.text(path).ok_or(ParseError::MissingField(name))
}

fn optional_money(idx: &XmlIndex, path: &str, name: &'static str) -> Result<Money, ParseError> {
    idx.text(path)
        .map(|v| money(v, name))
        .unwrap_or(Ok(Money::ZERO))
}

fn money(value: &str, field: &'static str) -> Result<Money, ParseError> {
    Decimal::from_str(value)
        .map(Money::new)
        .map_err(|_| ParseError::InvalidField {
            field,
            value: value.to_owned(),
        })
}

fn datetime(value: &str, field: &'static str) -> Result<DateTime<FixedOffset>, ParseError> {
    DateTime::parse_from_rfc3339(value).map_err(|_| ParseError::InvalidField {
        field,
        value: value.to_owned(),
    })
}
