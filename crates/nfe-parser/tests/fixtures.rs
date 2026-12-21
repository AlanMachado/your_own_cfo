//! Leitura dos XMLs sintéticos de `fixtures/xml`.

use std::path::PathBuf;

use motor::Dinheiro;
use nfe_parser::{
    ArquivoLido, Direcao, Documento, DocumentoFiscal, ErroParser, TipoDocumento, direcao, ler,
};
use rust_decimal_macros::dec;

fn fixture(nome: &str) -> Vec<u8> {
    let caminho = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/xml")
        .join(nome);
    std::fs::read(&caminho).unwrap_or_else(|e| panic!("fixture {}: {e}", caminho.display()))
}

fn documento(nome: &str) -> DocumentoFiscal {
    match ler(&fixture(nome)) {
        Ok(ArquivoLido::Documento(d)) => *d,
        outro => panic!("esperava documento, veio {outro:?}"),
    }
}

#[test]
fn le_nfe_autorizada() {
    let d = documento("nfe55_autorizada.xml");
    assert_eq!(d.tipo, TipoDocumento::NFe55);
    assert_eq!(d.chave, "23270112345678000199550010000000011000000010");
    assert_eq!(d.emissao.to_rfc3339(), "2027-01-15T10:30:00-03:00");
    assert_eq!(d.emitente_cnpj, "12345678000199");
    assert_eq!(d.emitente_crt, Some(1));
    assert!(!d.emitente_regime_normal());
    assert_eq!(
        d.destinatario,
        Some(Documento::Cnpj("98765432000155".into()))
    );
    assert_eq!(d.valor_total, Dinheiro::new(dec!(9938.00)));
    assert_eq!(d.cbs, Dinheiro::new(dec!(1033.55)));
    assert_eq!(d.ibs, Dinheiro::new(dec!(9.94)));
    assert_eq!(d.icms, Dinheiro::ZERO);
    assert_eq!(d.duplicatas.len(), 2);
    assert_eq!(d.duplicatas[1].vencimento.to_string(), "2027-03-16");
    assert_eq!(d.duplicatas[1].valor, Dinheiro::new(dec!(5490.74)));
}

#[test]
fn direcao_depende_da_empresa() {
    let d = documento("nfe55_autorizada.xml");
    assert_eq!(direcao(&d, "12345678000199"), Some(Direcao::Saida));
    assert_eq!(direcao(&d, "98765432000155"), Some(Direcao::Entrada));
    assert_eq!(direcao(&d, "11111111000111"), None);
}

#[test]
fn le_nfce_sem_destinatario() {
    let d = documento("nfce65_autorizada.xml");
    assert_eq!(d.tipo, TipoDocumento::NFCe65);
    assert_eq!(d.destinatario, None);
    assert_eq!(d.valor_total, Dinheiro::new(dec!(150.00)));
    assert_eq!(d.cbs, Dinheiro::ZERO);
    assert!(d.duplicatas.is_empty());
}

#[test]
fn le_evento_de_cancelamento() {
    match ler(&fixture("cancelamento_nfe.xml")) {
        Ok(ArquivoLido::Cancelamento(c)) => {
            assert_eq!(c.chave, "23270112345678000199550010000000011000000010");
            assert_eq!(c.data.to_rfc3339(), "2027-01-20T09:00:00-03:00");
        }
        outro => panic!("esperava cancelamento, veio {outro:?}"),
    }
}

#[test]
fn recusa_nfe_sem_autorizacao() {
    let erro = ler(&fixture("nfe55_sem_autorizacao.xml")).expect_err("deve recusar");
    assert_eq!(erro, ErroParser::SemAutorizacao);
    assert_eq!(erro.codigo(), "SEM_AUTORIZACAO");
}

#[test]
fn nfse_nacional_ainda_nao_implementada() {
    let erro = ler(&fixture("nfse_nacional.xml")).expect_err("ainda não lê");
    assert_eq!(erro.codigo(), "NAO_IMPLEMENTADO");
}

#[test]
fn cte_nao_e_suportado() {
    assert_eq!(
        ler(&fixture("cte.xml")),
        Err(ErroParser::TipoNaoSuportado("cteProc".into()))
    );
}

#[test]
fn xml_quebrado_e_recusado() {
    let erro = ler(b"<nfeProc><NFe></nfeProc>").expect_err("mal formado");
    assert_eq!(erro.codigo(), "XML_INVALIDO");
    assert_eq!(ler(b"").expect_err("vazio").codigo(), "XML_INVALIDO");
}

#[test]
fn chave_com_digito_errado_e_recusada() {
    let xml = String::from_utf8(fixture("nfe55_autorizada.xml"))
        .expect("utf-8")
        .replace(
            "Id=\"NFe23270112345678000199550010000000011000000010\"",
            "Id=\"NFe23270112345678000199550010000000011000000019\"",
        );
    assert_eq!(
        ler(xml.as_bytes()).expect_err("chave inválida").codigo(),
        "CHAVE_INVALIDA"
    );
}
