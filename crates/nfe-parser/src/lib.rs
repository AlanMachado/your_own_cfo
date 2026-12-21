//! Leitura dos documentos fiscais importados: NF-e (modelo 55), NFC-e (modelo 65),
//! evento de cancelamento e, em breve, NFS-e do padrão nacional.
//!
//! O tipo do arquivo é reconhecido pelo elemento raiz, nunca pelo nome do arquivo.
//! Os caminhos de cada campo estão na seção "Formatos de importação" da análise técnica.

pub mod chave;
mod coleta;
pub mod erro;

use chrono::{DateTime, FixedOffset, NaiveDate};
use motor::Dinheiro;
use rust_decimal::Decimal;
use std::str::FromStr;

use coleta::{Coleta, coletar};
pub use erro::ErroParser;

/// Código do evento de cancelamento de NF-e e NFC-e.
const EVENTO_CANCELAMENTO: &str = "110111";
/// Situações de evento registrado (135) e registrado fora do prazo (155).
const EVENTO_REGISTRADO: [&str; 2] = ["135", "155"];
/// Situação de uso autorizado da NF-e.
const AUTORIZADA: &str = "100";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TipoDocumento {
    NFe55,
    NFCe65,
    NfseNacional,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Documento {
    Cpf(String),
    Cnpj(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Duplicata {
    pub numero: String,
    pub vencimento: NaiveDate,
    pub valor: Dinheiro,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentoFiscal {
    pub tipo: TipoDocumento,
    pub chave: String,
    pub emissao: DateTime<FixedOffset>,
    pub emitente_cnpj: String,
    /// NF-e: 1 = Simples Nacional, 3 = regime normal (gera crédito no híbrido).
    pub emitente_crt: Option<u8>,
    /// Ausente na NFC-e de consumidor não identificado.
    pub destinatario: Option<Documento>,
    pub valor_total: Dinheiro,
    pub icms: Dinheiro,
    pub iss: Dinheiro,
    pub cbs: Dinheiro,
    pub ibs: Dinheiro,
    pub duplicatas: Vec<Duplicata>,
}

impl DocumentoFiscal {
    /// O emitente está no regime normal e a compra gera crédito de CBS e IBS.
    pub fn emitente_regime_normal(&self) -> bool {
        self.emitente_crt == Some(3)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventoCancelamento {
    pub chave: String,
    pub data: DateTime<FixedOffset>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ArquivoLido {
    Documento(Box<DocumentoFiscal>),
    Cancelamento(EventoCancelamento),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direcao {
    Entrada,
    Saida,
}

/// Direção do documento para a empresa. `None` quando ela não é emitente nem destinatária.
pub fn direcao(doc: &DocumentoFiscal, cnpj_empresa: &str) -> Option<Direcao> {
    if doc.emitente_cnpj == cnpj_empresa {
        Some(Direcao::Saida)
    } else if doc.destinatario == Some(Documento::Cnpj(cnpj_empresa.to_owned())) {
        Some(Direcao::Entrada)
    } else {
        None
    }
}

/// Lê um arquivo XML e devolve o documento ou o evento que ele contém.
pub fn ler(xml: &[u8]) -> Result<ArquivoLido, ErroParser> {
    let c = coletar(xml)?;
    match c.raiz.as_deref() {
        Some("nfeProc") => ler_nfe(&c).map(|d| ArquivoLido::Documento(Box::new(d))),
        Some("NFe") => Err(ErroParser::SemAutorizacao),
        Some("procEventoNFe") => ler_evento(&c),
        Some("NFSe") => Err(ErroParser::NaoImplementado(
            "NFS-e nacional: caminhos a conferir no leiaute oficial antes de implementar",
        )),
        Some(outra) => Err(ErroParser::TipoNaoSuportado(outra.to_owned())),
        None => Err(ErroParser::XmlInvalido("documento vazio".into())),
    }
}

fn ler_nfe(c: &Coleta) -> Result<DocumentoFiscal, ErroParser> {
    const INF: &str = "nfeProc/NFe/infNFe";
    let campo = |sufixo: &str| format!("{INF}/{sufixo}");

    if c.texto("nfeProc/protNFe/infProt/cStat") != Some(AUTORIZADA) {
        return Err(ErroParser::SemAutorizacao);
    }

    let chave = chave::validar(c.id(INF).ok_or(ErroParser::CampoAusente("infNFe/@Id"))?)?;
    let tipo = match obrigatorio(c, &campo("ide/mod"), "ide/mod")? {
        "55" => TipoDocumento::NFe55,
        "65" => TipoDocumento::NFCe65,
        outro => return Err(ErroParser::TipoNaoSuportado(format!("modelo {outro}"))),
    };

    let destinatario = c
        .texto(&campo("dest/CNPJ"))
        .map(|v| Documento::Cnpj(v.to_owned()))
        .or_else(|| {
            c.texto(&campo("dest/CPF"))
                .map(|v| Documento::Cpf(v.to_owned()))
        });

    let emitente_crt = c
        .texto(&campo("emit/CRT"))
        .map(|v| {
            v.parse::<u8>().map_err(|_| ErroParser::CampoInvalido {
                campo: "emit/CRT",
                valor: v.to_owned(),
            })
        })
        .transpose()?;

    Ok(DocumentoFiscal {
        tipo,
        chave,
        emissao: data_hora(
            obrigatorio(c, &campo("ide/dhEmi"), "ide/dhEmi")?,
            "ide/dhEmi",
        )?,
        emitente_cnpj: obrigatorio(c, &campo("emit/CNPJ"), "emit/CNPJ")?.to_owned(),
        emitente_crt,
        destinatario,
        valor_total: dinheiro(
            obrigatorio(c, &campo("total/ICMSTot/vNF"), "total/ICMSTot/vNF")?,
            "total/ICMSTot/vNF",
        )?,
        icms: opcional(c, &campo("total/ICMSTot/vICMS"), "total/ICMSTot/vICMS")?,
        iss: opcional(c, &campo("total/ISSQNtot/vISS"), "total/ISSQNtot/vISS")?,
        cbs: opcional(
            c,
            &campo("total/IBSCBSTot/gCBS/vCBS"),
            "IBSCBSTot/gCBS/vCBS",
        )?,
        ibs: opcional(
            c,
            &campo("total/IBSCBSTot/gIBS/vIBS"),
            "IBSCBSTot/gIBS/vIBS",
        )?,
        duplicatas: duplicatas(c, &campo("cobr/dup"))?,
    })
}

fn ler_evento(c: &Coleta) -> Result<ArquivoLido, ErroParser> {
    const INF: &str = "procEventoNFe/evento/infEvento";
    let tipo = obrigatorio(c, &format!("{INF}/tpEvento"), "tpEvento")?;
    if tipo != EVENTO_CANCELAMENTO {
        return Err(ErroParser::TipoNaoSuportado(format!("evento {tipo}")));
    }
    let situacao = c.texto("procEventoNFe/retEvento/infEvento/cStat");
    if !situacao.is_some_and(|s| EVENTO_REGISTRADO.contains(&s)) {
        return Err(ErroParser::SemAutorizacao);
    }
    Ok(ArquivoLido::Cancelamento(EventoCancelamento {
        chave: chave::validar(obrigatorio(c, &format!("{INF}/chNFe"), "chNFe")?)?,
        data: data_hora(
            obrigatorio(c, &format!("{INF}/dhEvento"), "dhEvento")?,
            "dhEvento",
        )?,
    }))
}

fn duplicatas(c: &Coleta, base: &str) -> Result<Vec<Duplicata>, ErroParser> {
    let numeros = c.textos(&format!("{base}/nDup"));
    let vencimentos = c.textos(&format!("{base}/dVenc"));
    let valores = c.textos(&format!("{base}/vDup"));
    if numeros.len() != vencimentos.len() || numeros.len() != valores.len() {
        return Err(ErroParser::CampoInvalido {
            campo: "cobr/dup",
            valor: "duplicata incompleta".into(),
        });
    }
    numeros
        .iter()
        .zip(vencimentos)
        .zip(valores)
        .map(|((numero, venc), valor)| {
            Ok(Duplicata {
                numero: numero.clone(),
                vencimento: NaiveDate::parse_from_str(venc, "%Y-%m-%d").map_err(|_| {
                    ErroParser::CampoInvalido {
                        campo: "cobr/dup/dVenc",
                        valor: venc.clone(),
                    }
                })?,
                valor: dinheiro(valor, "cobr/dup/vDup")?,
            })
        })
        .collect()
}

fn obrigatorio<'a>(
    c: &'a Coleta,
    caminho: &str,
    nome: &'static str,
) -> Result<&'a str, ErroParser> {
    c.texto(caminho).ok_or(ErroParser::CampoAusente(nome))
}

fn opcional(c: &Coleta, caminho: &str, nome: &'static str) -> Result<Dinheiro, ErroParser> {
    c.texto(caminho)
        .map(|v| dinheiro(v, nome))
        .unwrap_or(Ok(Dinheiro::ZERO))
}

fn dinheiro(valor: &str, campo: &'static str) -> Result<Dinheiro, ErroParser> {
    Decimal::from_str(valor)
        .map(Dinheiro::new)
        .map_err(|_| ErroParser::CampoInvalido {
            campo,
            valor: valor.to_owned(),
        })
}

fn data_hora(valor: &str, campo: &'static str) -> Result<DateTime<FixedOffset>, ErroParser> {
    DateTime::parse_from_rfc3339(valor).map_err(|_| ErroParser::CampoInvalido {
        campo,
        valor: valor.to_owned(),
    })
}
