//! Leitura genérica do XML em streaming: guarda o texto de cada elemento pelo caminho
//! (`nfeProc/NFe/infNFe/ide/mod`) e o atributo `Id`. Ignora prefixos de namespace.
//! O `quick-xml` não resolve entidades externas nem DTD.

use std::collections::HashMap;

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

use crate::erro::ErroParser;

/// Profundidade máxima aceita, para barrar XML malicioso.
const PROFUNDIDADE_MAXIMA: usize = 64;

#[derive(Debug, Default)]
pub struct Coleta {
    pub raiz: Option<String>,
    textos: HashMap<String, Vec<String>>,
    ids: HashMap<String, String>,
}

impl Coleta {
    /// Primeiro texto encontrado no caminho.
    pub fn texto(&self, caminho: &str) -> Option<&str> {
        self.textos
            .get(caminho)
            .and_then(|v| v.first())
            .map(String::as_str)
    }

    /// Todos os textos do caminho, na ordem do documento (ex.: duplicatas).
    pub fn textos(&self, caminho: &str) -> &[String] {
        self.textos.get(caminho).map(Vec::as_slice).unwrap_or(&[])
    }

    /// Atributo `Id` do elemento no caminho.
    pub fn id(&self, caminho: &str) -> Option<&str> {
        self.ids.get(caminho).map(String::as_str)
    }
}

fn nome_local(e: &BytesStart<'_>) -> String {
    e.local_name().as_ref().to_owned()
}

fn erro_xml(e: impl std::fmt::Display) -> ErroParser {
    ErroParser::XmlInvalido(e.to_string())
}

pub fn coletar(xml: &[u8]) -> Result<Coleta, ErroParser> {
    let mut reader = Reader::from_reader(xml);
    reader.config_mut().trim_text(true);

    let mut coleta = Coleta::default();
    // Pilha de (nome do elemento, texto acumulado).
    let mut pilha: Vec<(String, String)> = Vec::new();
    let mut buf = Vec::new();

    let caminho = |pilha: &[(String, String)], nome: &str| {
        let mut partes: Vec<&str> = pilha.iter().map(|(n, _)| n.as_str()).collect();
        partes.push(nome);
        partes.join("/")
    };

    loop {
        match reader.read_event_into(&mut buf).map_err(erro_xml)? {
            Event::Start(e) => {
                let nome = nome_local(&e);
                if pilha.len() >= PROFUNDIDADE_MAXIMA {
                    return Err(ErroParser::XmlInvalido("profundidade excessiva".into()));
                }
                if coleta.raiz.is_none() {
                    coleta.raiz = Some(nome.clone());
                }
                guardar_id(&mut coleta, &e, caminho(&pilha, &nome))?;
                pilha.push((nome, String::new()));
            }
            Event::Empty(e) => {
                let nome = nome_local(&e);
                if coleta.raiz.is_none() {
                    coleta.raiz = Some(nome.clone());
                }
                guardar_id(&mut coleta, &e, caminho(&pilha, &nome))?;
            }
            Event::Text(t) => {
                if let Some((_, texto)) = pilha.last_mut() {
                    texto.push_str(&t.xml10_content());
                }
            }
            Event::CData(c) => {
                if let Some((_, texto)) = pilha.last_mut() {
                    texto.push_str(&c.xml10_content());
                }
            }
            Event::GeneralRef(r) => {
                if let Some((_, texto)) = pilha.last_mut() {
                    let nome = r.xml10_content();
                    let caractere = match nome.as_ref() {
                        "amp" => Some('&'),
                        "lt" => Some('<'),
                        "gt" => Some('>'),
                        "quot" => Some('"'),
                        "apos" => Some('\''),
                        _ => r.resolve_char_ref().map_err(erro_xml)?,
                    };
                    let caractere = caractere
                        .ok_or_else(|| ErroParser::XmlInvalido(format!("entidade &{nome};")))?;
                    texto.push(caractere);
                }
            }
            Event::End(_) => {
                let Some((nome, texto)) = pilha.pop() else {
                    return Err(ErroParser::XmlInvalido("fechamento sem abertura".into()));
                };
                let texto = texto.trim();
                if !texto.is_empty() {
                    coleta
                        .textos
                        .entry(caminho(&pilha, &nome))
                        .or_default()
                        .push(texto.to_owned());
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }

    if coleta.raiz.is_none() {
        return Err(ErroParser::XmlInvalido("documento vazio".into()));
    }
    Ok(coleta)
}

fn guardar_id(coleta: &mut Coleta, e: &BytesStart<'_>, caminho: String) -> Result<(), ErroParser> {
    for atributo in e.attributes() {
        let atributo = atributo.map_err(erro_xml)?;
        if atributo.key.local_name().as_ref() == "Id" {
            let valor = atributo.value.into_owned();
            coleta.ids.insert(caminho, valor);
            break;
        }
    }
    Ok(())
}
