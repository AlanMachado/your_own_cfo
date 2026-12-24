//! National NFS-e, layouts 1.00, 1.01 (NT 004) and 1.02 (NT 009), and its events.
//!
//! The NFS-e is what the tax authority generates (`infNFSe`), and it embeds the declaration the
//! company sent (`DPS/infDPS`). The two layouts in use differ in where some fields are; both
//! places are read. Taxes withheld by the customer are part of the price, so `vLiq` is not used.

use engine::Money;

use crate::access_key::validate_nfse;
use crate::xml_index::XmlIndex;
use crate::{
    CancellationEvent, DocumentType, FiscalDocument, OperationType, ParseError, Purpose,
    REGIME_HYBRID, REGIME_PENDING_OPTION, TEST_ENVIRONMENT, TaxId, date, datetime, invalid,
    optional_money, required,
};

/// `cStat`: generated, by court order, "avulsa" and MEI.
const GENERATED: [&str; 4] = ["100", "102", "103", "107"];
/// Events that cancel an NFS-e: by request, by replacement, accepted by the city after analysis,
/// and by the city's own decision.
const CANCELLATIONS: [&str; 4] = ["e101101", "e105102", "e105104", "e305101"];
/// `tribISSQN` of an exported service.
const EXPORTED: &str = "3";

pub fn parse_nfse(idx: &XmlIndex) -> Result<FiscalDocument, ParseError> {
    const INF: &str = "NFSe/infNFSe";
    let nfse = |suffix: &str| format!("{INF}/{suffix}");
    let dps = |suffix: &str| format!("{INF}/DPS/infDPS/{suffix}");
    let nfse_money = |field: &str, name| optional_money(idx, &nfse(field), name);
    let dps_money = |field: &str, name| optional_money(idx, &dps(field), name);

    let status = idx.text(&nfse("cStat"));
    if !status.is_some_and(|s| GENERATED.contains(&s)) {
        return Err(ParseError::NotAuthorized);
    }
    if idx.text(&dps("tpAmb")) == Some(TEST_ENVIRONMENT) {
        return Err(ParseError::TestDocument);
    }
    let access_key = validate_nfse(idx.id(INF).ok_or(ParseError::MissingField("infNFSe/@Id"))?)?;

    let cnpj = |party: &str| idx.text(&dps(&format!("{party}/CNPJ"))).map(str::to_owned);
    let customer = cnpj("toma")
        .map(TaxId::Cnpj)
        .or_else(|| idx.text(&dps("toma/CPF")).map(|v| TaxId::Cpf(v.to_owned())));
    let (issuer_crt, ibs_cbs_regime) = provider_regime(
        required(idx, &dps("prest/regTrib/opSimpNac"), "regTrib/opSimpNac")?,
        idx.text(&dps("prest/regTrib/regApTribSN")),
        idx.text(&dps("prest/regTrib/regApIBSCBSSN")),
    )?;
    // Layout 1.01 has it inside the CBS and IBS group; 1.00 does not have it.
    let purpose = match idx
        .text(&dps("finNFSe"))
        .or_else(|| idx.text(&dps("IBSCBS/finNFSe")))
    {
        None | Some("0") => Purpose::Normal,
        Some("1") => Purpose::CreditNote,
        Some("2") => Purpose::DebitNote,
        Some(other) => return Err(invalid("finNFSe", other)),
    };

    let price = crate::money(
        required(idx, &dps("valores/vServPrest/vServ"), "vServPrest/vServ")?,
        "vServPrest/vServ",
    )?;
    // A discount that depends on something later, such as paying early, is still revenue.
    let revenue = price
        - dps_money(
            "valores/vDescCondIncond/vDescIncond",
            "vDescCondIncond/vDescIncond",
        )?;

    Ok(FiscalDocument {
        doc_type: DocumentType::NfseNational,
        access_key,
        issued_at: datetime(required(idx, &nfse("dhProc"), "dhProc")?, "dhProc")?,
        accrual_date: date(required(idx, &dps("dCompet"), "dCompet")?, "dCompet")?,
        issuer_cnpj: cnpj("prest"),
        operation: OperationType::Exit,
        purpose,
        issuer_crt: Some(issuer_crt),
        ibs_cbs_regime,
        recipient: customer,
        total: revenue,
        revenue,
        icms: Money::ZERO,
        iss: nfse_money("valores/vISSQN", "valores/vISSQN")?,
        pis: dps_money("valores/trib/tribFed/piscofins/vPis", "piscofins/vPis")?,
        cofins: dps_money(
            "valores/trib/tribFed/piscofins/vCofins",
            "piscofins/vCofins",
        )?,
        cbs: nfse_money("IBSCBS/totCIBS/gCBS/vCBS", "totCIBS/gCBS/vCBS")?,
        ibs: nfse_money("IBSCBS/totCIBS/gIBS/vIBSTot", "totCIBS/gIBS/vIBSTot")?,
        simples_cbs: nfse_money("IBSCBS/totCIBS/gTribSN/vCBSSN", "totCIBS/gTribSN/vCBSSN")?,
        simples_ibs: nfse_money("IBSCBS/totCIBS/gTribSN/vIBSSN", "totCIBS/gTribSN/vIBSSN")?,
        cbs_ibs_informed: idx.text(&nfse("IBSCBS/totCIBS/vTotNF")).is_some(),
        revenue_by_cfop: Default::default(),
        exported_service: idx.text(&dps("valores/trib/tribMun/tribISSQN")) == Some(EXPORTED),
        replaces: idx
            .text(&dps("subst/chSubstda"))
            .map(validate_nfse)
            .transpose()?,
        installments: Vec::new(),
    })
}

/// The provider's situation in the codes the NF-e uses: CRT and `tpRegimeIBSCBS`.
///
/// Only layout 1.02 says how a Simples provider pays IBS and CBS. Without it, the provider
/// counts as paying them in the DAS, which never overstates the customer's credit.
fn provider_regime(
    simples_option: &str,
    simples_assessment: Option<&str>,
    ibs_cbs_assessment: Option<&str>,
) -> Result<(u8, Option<u8>), ParseError> {
    // 1 = everything in the DAS. The others are of companies above the revenue sublimit.
    let above_sublimit = matches!(simples_assessment, Some("2" | "3"));
    Ok(match (simples_option, ibs_cbs_assessment) {
        ("1", _) => (3, None),
        ("2", _) => (4, None),
        ("3", Some("3")) => (if above_sublimit { 2 } else { 1 }, Some(REGIME_HYBRID)),
        // CBS in the DAS and IBS outside it, which only happens above the sublimit.
        ("3", Some("2")) => (2, None),
        ("3", None | Some("1")) => (if above_sublimit { 2 } else { 1 }, None),
        ("3", Some(other)) => return Err(invalid("regTrib/regApIBSCBSSN", other)),
        ("4", _) => (3, Some(REGIME_PENDING_OPTION)),
        (other, _) => return Err(invalid("regTrib/opSimpNac", other)),
    })
}

pub fn parse_event(idx: &XmlIndex) -> Result<CancellationEvent, ParseError> {
    const REQUEST: &str = "evento/infEvento/pedRegEvento/infPedReg";
    let at = |suffix: &str| format!("{REQUEST}/{suffix}");
    if idx.text(&at("tpAmb")) == Some(TEST_ENVIRONMENT) {
        return Err(ParseError::TestDocument);
    }
    // The kind of event is the name of the element that describes it.
    let cancels = CANCELLATIONS
        .iter()
        .any(|kind| idx.text(&at(&format!("{kind}/xDesc"))).is_some());
    if !cancels {
        return Err(ParseError::UnsupportedType(
            "NFS-e event that is not a cancellation".into(),
        ));
    }
    Ok(CancellationEvent {
        access_key: validate_nfse(required(idx, &at("chNFSe"), "chNFSe")?)?,
        at: datetime(required(idx, &at("dhEvento"), "dhEvento")?, "dhEvento")?,
    })
}
