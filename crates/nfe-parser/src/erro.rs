use thiserror::Error;

/// Erros por arquivo. O lote continua mesmo quando um arquivo falha.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ErroParser {
    #[error("XML mal formado: {0}")]
    XmlInvalido(String),

    #[error("tipo de documento não suportado (raiz <{0}>)")]
    TipoNaoSuportado(String),

    #[error("documento sem protocolo de autorização ou com situação diferente de autorizado")]
    SemAutorizacao,

    #[error("chave de acesso inválida: {0}")]
    ChaveInvalida(String),

    #[error("campo obrigatório ausente: {0}")]
    CampoAusente(&'static str),

    #[error("valor inválido no campo {campo}: {valor}")]
    CampoInvalido { campo: &'static str, valor: String },

    #[error("leitura ainda não implementada: {0}")]
    NaoImplementado(&'static str),
}

impl ErroParser {
    /// Código estável mostrado no resumo da importação.
    pub fn codigo(&self) -> &'static str {
        match self {
            ErroParser::XmlInvalido(_) => "XML_INVALIDO",
            ErroParser::TipoNaoSuportado(_) => "TIPO_NAO_SUPORTADO",
            ErroParser::SemAutorizacao => "SEM_AUTORIZACAO",
            ErroParser::ChaveInvalida(_) => "CHAVE_INVALIDA",
            ErroParser::CampoAusente(_) => "CAMPO_AUSENTE",
            ErroParser::CampoInvalido { .. } => "CAMPO_INVALIDO",
            ErroParser::NaoImplementado(_) => "NAO_IMPLEMENTADO",
        }
    }
}
