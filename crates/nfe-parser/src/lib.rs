//! Parsing of imported fiscal documents: NF-e (model 55), NFC-e (model 65), the national NFS-e
//! (service invoice) and their cancellation events.
//!
//! The file type is recognized by the XML root element, never by the file name.
//! The path of each field is in the "Formatos de importação" section of the technical analysis.

pub mod access_key;
pub mod error;
mod nfse;
mod xml_index;

use chrono::{DateTime, FixedOffset, NaiveDate};
use engine::Money;
use rust_decimal::Decimal;
use std::collections::{BTreeMap, HashMap};
use std::str::FromStr;

pub use error::ParseError;
use xml_index::{XmlIndex, index_xml};

/// NF-e and NFC-e cancellation event code.
const CANCELLATION_EVENT: &str = "110111";
/// Event statuses "registered" (135) and "registered after the deadline" (155).
const EVENT_REGISTERED: [&str; 2] = ["135", "155"];
/// NF-e status "authorized for use".
const AUTHORIZED: &str = "100";
/// `tpAmb` of documents issued only to test a system. They have no fiscal value.
const TEST_ENVIRONMENT: &str = "2";

/// `ibs_cbs_regime` of a Simples company under the standard regime of IBS and CBS.
const REGIME_HYBRID: u8 = 1;
/// One of the `ibs_cbs_regime` codes (2 to 4) of a company waiting for its Simples option.
const REGIME_PENDING_OPTION: u8 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocumentType {
    Nfe55,
    Nfce65,
    NfseNational,
}

/// Direction the issuer declared (`tpNF`): goods coming in to the issuer, or going out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OperationType {
    Entry,
    Exit,
}

/// Why the invoice was issued (`finNFe`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    Normal,
    Complementary,
    Adjustment,
    Return,
    CreditNote,
    DebitNote,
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
    /// Day the operation counts for taxes ("competência"). On an NFS-e it is `dCompet`, often in
    /// the month before the issue; on the others, the issue date.
    pub accrual_date: NaiveDate,
    /// Who sold: the issuer, or the service provider on an NFS-e, even when the customer issued
    /// it. `None` when the provider is an individual or a company abroad.
    pub issuer_cnpj: Option<String>,
    pub operation: OperationType,
    pub purpose: Purpose,
    /// NF-e tax regime code (CRT): 1 = Simples Nacional, 2 = Simples above the state
    /// sublimit, 3 = standard regime, 4 = MEI.
    pub issuer_crt: Option<u8>,
    /// `tpRegimeIBSCBS`: 1 = Simples company paying IBS and CBS under the standard regime
    /// ("híbrido"); 2 to 4 = CRT 3 with a pending Simples option. Absent otherwise.
    pub ibs_cbs_regime: Option<u8>,
    /// Absent on an NFC-e for an unidentified consumer, and when the customer is abroad.
    pub recipient: Option<TaxId>,
    /// `vNF`. It does not include the CBS and IBS charged on top (NT 2025.002, rule W16-10).
    /// On an NFS-e, the same as `revenue`: taxes withheld by the customer are part of the price.
    pub total: Money,
    /// Gross revenue of the operation: products + services + freight + insurance + other
    /// charges − discounts. Unlike `total`, leaves out ICMS-ST and IPI.
    pub revenue: Money,
    pub icms: Money,
    pub iss: Money,
    pub pis: Money,
    pub cofins: Money,
    /// CBS and IBS shown under the standard regime (`gIBSCBS`).
    pub cbs: Money,
    pub ibs: Money,
    /// The invoice has the CBS and IBS totals, even if they are zero.
    pub cbs_ibs_informed: bool,
    /// CBS and IBS a Simples issuer pays inside the DAS (`gTribSN`).
    pub simples_cbs: Money,
    pub simples_ibs: Money,
    /// `revenue` split by the CFOP of the items. Empty on an NFS-e, which has no CFOP.
    pub revenue_by_cfop: BTreeMap<String, Money>,
    /// Service exported (`tribISSQN` = 3). Goods sold abroad show it in the CFOP instead.
    pub exported_service: bool,
    /// Access key of the NFS-e that this one takes the place of. The old one is cancelled.
    pub replaces: Option<String>,
    pub installments: Vec<Installment>,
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

/// Direction of the goods for the company. `None` when it is neither issuer nor recipient.
///
/// The issuer may document goods coming in (`tpNF` = 0), such as a consumer's return, so
/// being the issuer does not make the invoice an outbound one.
pub fn direction(doc: &FiscalDocument, company_cnpj: &str) -> Option<Direction> {
    let is_issuer = doc.issuer_cnpj.as_deref() == Some(company_cnpj);
    let is_recipient =
        matches!(&doc.recipient, Some(TaxId::Cnpj(cnpj)) if cnpj.as_str() == company_cnpj);
    match (is_issuer, is_recipient, doc.operation) {
        (true, _, OperationType::Exit) | (false, true, OperationType::Entry) => {
            Some(Direction::Outbound)
        }
        (true, _, OperationType::Entry) | (false, true, OperationType::Exit) => {
            Some(Direction::Inbound)
        }
        (false, false, _) => None,
    }
}

/// Parses an XML file and returns the document or event it contains.
pub fn parse(xml: &[u8]) -> Result<ParsedFile, ParseError> {
    let idx = index_xml(xml)?;
    match idx.root.as_deref() {
        Some("nfeProc") => parse_nfe(&idx).map(|d| ParsedFile::Document(Box::new(d))),
        Some("NFe") => Err(ParseError::NotAuthorized),
        Some("procEventoNFe") => parse_event(&idx),
        Some("NFSe") => nfse::parse_nfse(&idx).map(|d| ParsedFile::Document(Box::new(d))),
        Some("evento") => nfse::parse_event(&idx).map(ParsedFile::Cancellation),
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
    if idx.text(&at("ide/tpAmb")) == Some(TEST_ENVIRONMENT) {
        return Err(ParseError::TestDocument);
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

    let operation = match required(idx, &at("ide/tpNF"), "ide/tpNF")? {
        "0" => OperationType::Entry,
        "1" => OperationType::Exit,
        other => return Err(invalid("ide/tpNF", other)),
    };
    let purpose = match required(idx, &at("ide/finNFe"), "ide/finNFe")? {
        "1" => Purpose::Normal,
        "2" => Purpose::Complementary,
        "3" => Purpose::Adjustment,
        "4" => Purpose::Return,
        "5" => Purpose::CreditNote,
        "6" => Purpose::DebitNote,
        other => return Err(invalid("ide/finNFe", other)),
    };

    let totals = |field: &str, name| optional_money(idx, &at(&format!("total/{field}")), name);
    let products = required(idx, &at("total/ICMSTot/vProd"), "total/ICMSTot/vProd")?;
    let revenue = money(products, "total/ICMSTot/vProd")?
        + totals("ISSQNtot/vServ", "total/ISSQNtot/vServ")?
        + totals("ICMSTot/vFrete", "total/ICMSTot/vFrete")?
        + totals("ICMSTot/vSeg", "total/ICMSTot/vSeg")?
        + totals("ICMSTot/vOutro", "total/ICMSTot/vOutro")?
        - totals("ICMSTot/vDesc", "total/ICMSTot/vDesc")?;

    let issued_at = datetime(required(idx, &at("ide/dhEmi"), "ide/dhEmi")?, "ide/dhEmi")?;
    Ok(FiscalDocument {
        doc_type,
        access_key,
        issued_at,
        accrual_date: issued_at.date_naive(),
        issuer_cnpj: Some(required(idx, &at("emit/CNPJ"), "emit/CNPJ")?.to_owned()),
        operation,
        purpose,
        issuer_crt: optional_code(idx, &at("emit/CRT"), "emit/CRT")?,
        ibs_cbs_regime: optional_code(idx, &at("emit/tpRegimeIBSCBS"), "emit/tpRegimeIBSCBS")?,
        recipient,
        total: money(
            required(idx, &at("total/ICMSTot/vNF"), "total/ICMSTot/vNF")?,
            "total/ICMSTot/vNF",
        )?,
        revenue,
        icms: optional_money(idx, &at("total/ICMSTot/vICMS"), "total/ICMSTot/vICMS")?,
        iss: optional_money(idx, &at("total/ISSQNtot/vISS"), "total/ISSQNtot/vISS")?,
        pis: totals("ICMSTot/vPIS", "total/ICMSTot/vPIS")?,
        cofins: totals("ICMSTot/vCOFINS", "total/ICMSTot/vCOFINS")?,
        cbs: optional_money(idx, &at("total/IBSCBSTot/gCBS/vCBS"), "IBSCBSTot/gCBS/vCBS")?,
        ibs: optional_money(idx, &at("total/IBSCBSTot/gIBS/vIBS"), "IBSCBSTot/gIBS/vIBS")?,
        simples_cbs: totals("IBSCBSTot/gTribSN/vCBSSN", "IBSCBSTot/gTribSN/vCBSSN")?,
        simples_ibs: totals("IBSCBSTot/gTribSN/vIBSSN", "IBSCBSTot/gTribSN/vIBSSN")?,
        cbs_ibs_informed: idx.text(&at("total/IBSCBSTot/vBCIBSCBS")).is_some()
            || idx.text(&at("total/IBSCBSTot/gCBS/vCBS")).is_some(),
        revenue_by_cfop: revenue_by_cfop(idx.items())?,
        exported_service: false,
        replaces: None,
        installments: installments(idx, &at("cobr/dup"))?,
    })
}

/// Same formula as the document's revenue, item by item. Items that do not add to the
/// invoice total (`indTot` = 0) are left out, as they are from the document's totals.
fn revenue_by_cfop(
    items: &[HashMap<String, String>],
) -> Result<BTreeMap<String, Money>, ParseError> {
    let mut by_cfop: BTreeMap<String, Money> = BTreeMap::new();
    for item in items {
        if item.get("prod/indTot").is_some_and(|v| v == "0") {
            continue;
        }
        let cfop = item
            .get("prod/CFOP")
            .ok_or(ParseError::MissingField("det/prod/CFOP"))?;
        let amount = |path: &str, name| {
            item.get(path)
                .map_or(Ok(Money::ZERO), |value| money(value, name))
        };
        let revenue = amount("prod/vProd", "det/prod/vProd")?
            + amount("prod/vFrete", "det/prod/vFrete")?
            + amount("prod/vSeg", "det/prod/vSeg")?
            + amount("prod/vOutro", "det/prod/vOutro")?
            - amount("prod/vDesc", "det/prod/vDesc")?;
        let total = by_cfop.entry(cfop.clone()).or_default();
        *total = *total + revenue;
    }
    Ok(by_cfop)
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
                due_date: date(due, "cobr/dup/dVenc")?,
                amount: money(amount, "cobr/dup/vDup")?,
            })
        })
        .collect()
}

fn required<'a>(idx: &'a XmlIndex, path: &str, name: &'static str) -> Result<&'a str, ParseError> {
    idx.text(path).ok_or(ParseError::MissingField(name))
}

fn invalid(field: &'static str, value: &str) -> ParseError {
    ParseError::InvalidField {
        field,
        value: value.to_owned(),
    }
}

fn optional_code(
    idx: &XmlIndex,
    path: &str,
    field: &'static str,
) -> Result<Option<u8>, ParseError> {
    idx.text(path)
        .map(|v| v.parse::<u8>().map_err(|_| invalid(field, v)))
        .transpose()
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

fn date(value: &str, field: &'static str) -> Result<NaiveDate, ParseError> {
    NaiveDate::parse_from_str(value, "%Y-%m-%d").map_err(|_| invalid(field, value))
}

fn datetime(value: &str, field: &'static str) -> Result<DateTime<FixedOffset>, ParseError> {
    DateTime::parse_from_rfc3339(value).map_err(|_| ParseError::InvalidField {
        field,
        value: value.to_owned(),
    })
}
