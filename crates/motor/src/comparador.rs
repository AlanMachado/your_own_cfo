//! Comparador Simples puro × Simples híbrido (RN-06 a RN-10).
//!
//! Para cada regime e cenário, o comparador mantém fixo o que o cliente enxerga
//! e mede quanto sobra para a empresa (RN-08):
//! - consumidor final: o preço total pago é o mesmo nos dois regimes;
//! - B2B (cliente no regime regular): o custo líquido do cliente (preço − crédito) é o mesmo.
//!
//! O resultado da mistura real de vendas é linear na fatia B2B `s`, porque as compras
//! entram inteiras nos dois cenários:
//! `resultado(s) = s × resultado_B2B + (1 − s) × resultado_consumidor`.

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::erro::ErroCalculo;
use crate::memoria::{Memoria, PassoCalculo};
use crate::regras::{Anexo, Regras};
use crate::simples::aliquota_efetiva;
use crate::valores::{Dinheiro, Fracao};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Regime {
    SimplesPuro,
    SimplesHibrido,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Cenario {
    /// Comprador que não toma crédito: pessoa física ou empresa que recolhe IBS e CBS no DAS.
    ConsumidorFinal,
    /// Comprador no regime regular, que toma o crédito destacado na nota.
    B2bRegimeRegular,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Confianca {
    Alta,
    Media,
    Baixa,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntradaComparador {
    pub anexo: Anexo,
    pub rbt12: Dinheiro,
    /// Vendas a pessoa física (CPF ou NFC-e sem destinatário).
    pub vendas_cpf: Dinheiro,
    /// Vendas a empresas do regime regular, que tomam crédito.
    pub vendas_cnpj_regular: Dinheiro,
    /// Vendas a empresas que recolhem IBS e CBS no DAS: não tomam crédito, contam como consumidor final.
    pub vendas_cnpj_simples: Dinheiro,
    /// Compras de fornecedores do regime regular, sem os tributos destacados.
    pub compras_com_credito: Dinheiro,
    /// CBS e IBS destacados nessas compras (crédito no híbrido).
    pub creditos_cbs_ibs: Dinheiro,
    /// Compras que não geram crédito, pelo valor total pago.
    pub compras_sem_credito: Dinheiro,
    /// Parte das notas classificada por dados da própria nota, sem suposição (RN-10).
    pub fracao_classificada: Fracao,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResultadoRegime {
    pub regime: Regime,
    pub cenario: Cenario,
    /// Valor da operação sem IBS e CBS por fora.
    pub base: Dinheiro,
    /// Tudo o que a empresa recebe do cliente, tributos destacados incluídos.
    pub recebido: Dinheiro,
    pub das: Dinheiro,
    /// Negativo quando os créditos passam dos débitos (saldo credor).
    pub cbs_ibs_a_pagar: Dinheiro,
    /// Crédito que o cliente pode tomar com a nota.
    pub credito_entregue: Dinheiro,
    /// Recebido − DAS − CBS/IBS a pagar − compras pagas.
    pub resultado: Dinheiro,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Comparacao {
    /// 2 regimes × 2 cenários, calculados com o total de vendas do período.
    pub resultados: Vec<ResultadoRegime>,
    /// `s`: vendas a empresas do regime regular ÷ vendas totais.
    pub fatia_b2b: Fracao,
    /// `s*`: acima dele o híbrido é melhor. `None` quando o híbrido nunca compensa.
    pub ponto_equilibrio: Option<Fracao>,
    /// Resultado de cada regime com a mistura real de vendas.
    pub resultado_puro: Dinheiro,
    pub resultado_hibrido: Dinheiro,
    pub recomendacao: Regime,
    pub confianca: Confianca,
    pub memoria: Vec<PassoCalculo>,
}

impl Comparacao {
    pub fn resultado(&self, regime: Regime, cenario: Cenario) -> Option<Dinheiro> {
        self.resultados
            .iter()
            .find(|r| r.regime == regime && r.cenario == cenario)
            .map(|r| r.resultado)
    }

    /// Diferença `híbrido − puro` com a mistura real de vendas.
    pub fn ganho_do_hibrido(&self) -> Dinheiro {
        self.resultado_hibrido - self.resultado_puro
    }
}

pub fn comparar(e: &EntradaComparador, regras: &Regras) -> Result<Comparacao, ErroCalculo> {
    for (valor, campo) in [
        (e.rbt12, "rbt12"),
        (e.vendas_cpf, "vendas_cpf"),
        (e.vendas_cnpj_regular, "vendas_cnpj_regular"),
        (e.vendas_cnpj_simples, "vendas_cnpj_simples"),
        (e.compras_com_credito, "compras_com_credito"),
        (e.creditos_cbs_ibs, "creditos_cbs_ibs"),
        (e.compras_sem_credito, "compras_sem_credito"),
    ] {
        valor.exigir_nao_negativo(campo)?;
    }

    let vendas = e.vendas_cpf + e.vendas_cnpj_regular + e.vendas_cnpj_simples;
    if vendas.e_zero() {
        return Err(ErroCalculo::VendasZeradas);
    }

    let mut m = Memoria::default();
    let ae = aliquota_efetiva(regras, e.anexo, e.rbt12)?;
    let aliq = ae.aliquota;
    let p = ae.partilha.cbs_ibs()?;
    let t_total = regras.t_total()?;
    let compras_pagas = e.compras_com_credito + e.creditos_cbs_ibs + e.compras_sem_credito;

    // RN-06: Simples puro. Igual nos dois cenários.
    let das_puro = m.registrar(
        "RN-06",
        "DAS no Simples puro",
        format!("{vendas} × {aliq}"),
        (vendas * aliq).arredondar(),
    );
    let credito_cbs = (vendas * aliq * ae.partilha.cbs).arredondar();
    let credito_ibs = (vendas * aliq * ae.partilha.ibs).arredondar();
    let credito_puro = m.registrar(
        "RN-06",
        "Crédito entregue ao cliente no Simples puro (CBS + IBS dentro do DAS)",
        format!(
            "{vendas} × {aliq} × {} + {vendas} × {aliq} × {}",
            ae.partilha.cbs, ae.partilha.ibs
        ),
        credito_cbs + credito_ibs,
    );
    let resultado_puro_total = m.registrar(
        "RN-08",
        "Resultado no Simples puro",
        format!("{vendas} − {das_puro} − {compras_pagas}"),
        vendas - das_puro - compras_pagas,
    );
    let puro = |cenario| ResultadoRegime {
        regime: Regime::SimplesPuro,
        cenario,
        base: vendas,
        recebido: vendas,
        das: das_puro,
        cbs_ibs_a_pagar: Dinheiro::ZERO,
        credito_entregue: credito_puro,
        resultado: resultado_puro_total,
    };

    // RN-07 + RN-08: híbrido vendendo a consumidor final, mesmo preço total.
    let base_cf = m.registrar(
        "RN-08",
        "Híbrido, consumidor final: base mantendo o preço total",
        format!("{vendas} ÷ (1 + {t_total})"),
        vendas.sem_tributo_por_fora(t_total).arredondar(),
    );
    let tributo_cf = vendas - base_cf;
    let das_cf = m.registrar(
        "RN-07",
        "Híbrido, consumidor final: DAS sem a fatia de CBS e IBS",
        format!("{base_cf} × {aliq} × (1 − {p})"),
        (base_cf * aliq * p.complemento()).arredondar(),
    );
    let cbs_ibs_cf = m.registrar(
        "RN-07",
        "Híbrido, consumidor final: CBS e IBS a pagar",
        format!("{tributo_cf} − {}", e.creditos_cbs_ibs),
        tributo_cf - e.creditos_cbs_ibs,
    );
    let hibrido_cf = ResultadoRegime {
        regime: Regime::SimplesHibrido,
        cenario: Cenario::ConsumidorFinal,
        base: base_cf,
        recebido: vendas,
        das: das_cf,
        cbs_ibs_a_pagar: cbs_ibs_cf,
        credito_entregue: Dinheiro::ZERO,
        resultado: m.registrar(
            "RN-08",
            "Híbrido, consumidor final: resultado",
            format!("{vendas} − {das_cf} − {cbs_ibs_cf} − {compras_pagas}"),
            vendas - das_cf - cbs_ibs_cf - compras_pagas,
        ),
    };

    // RN-07 + RN-08: híbrido vendendo a empresa do regime regular, mesmo custo líquido.
    let base_b2b = m.registrar(
        "RN-08",
        "Híbrido, B2B: base mantendo o custo líquido do cliente",
        format!("{vendas} − {credito_puro}"),
        vendas - credito_puro,
    );
    let tributo_b2b = m.registrar(
        "RN-07",
        "Híbrido, B2B: CBS e IBS destacados (crédito do cliente)",
        format!("{base_b2b} × {t_total}"),
        (base_b2b * t_total).arredondar(),
    );
    let recebido_b2b = base_b2b + tributo_b2b;
    let das_b2b = m.registrar(
        "RN-07",
        "Híbrido, B2B: DAS sem a fatia de CBS e IBS",
        format!("{base_b2b} × {aliq} × (1 − {p})"),
        (base_b2b * aliq * p.complemento()).arredondar(),
    );
    let cbs_ibs_b2b = m.registrar(
        "RN-07",
        "Híbrido, B2B: CBS e IBS a pagar",
        format!("{tributo_b2b} − {}", e.creditos_cbs_ibs),
        tributo_b2b - e.creditos_cbs_ibs,
    );
    let hibrido_b2b = ResultadoRegime {
        regime: Regime::SimplesHibrido,
        cenario: Cenario::B2bRegimeRegular,
        base: base_b2b,
        recebido: recebido_b2b,
        das: das_b2b,
        cbs_ibs_a_pagar: cbs_ibs_b2b,
        credito_entregue: tributo_b2b,
        resultado: m.registrar(
            "RN-08",
            "Híbrido, B2B: resultado",
            format!("{recebido_b2b} − {das_b2b} − {cbs_ibs_b2b} − {compras_pagas}"),
            recebido_b2b - das_b2b - cbs_ibs_b2b - compras_pagas,
        ),
    };

    // RN-09: ponto de equilíbrio.
    let perda_cf = resultado_puro_total - hibrido_cf.resultado;
    let ganho_b2b = hibrido_b2b.resultado - resultado_puro_total;
    let ponto_equilibrio = ponto_equilibrio(perda_cf, ganho_b2b)?;

    // Mistura real de vendas.
    let fatia_b2b = e
        .vendas_cnpj_regular
        .fracao_de(vendas)
        .unwrap_or(Fracao::ZERO);
    let resultado_hibrido = m.registrar(
        "RN-08",
        "Resultado do híbrido com a fatia B2B real",
        format!(
            "{fatia_b2b} × {} + {} × {}",
            hibrido_b2b.resultado,
            fatia_b2b.complemento(),
            hibrido_cf.resultado
        ),
        (hibrido_b2b.resultado * fatia_b2b + hibrido_cf.resultado * fatia_b2b.complemento())
            .arredondar(),
    );

    let recomendacao = if resultado_hibrido > resultado_puro_total {
        Regime::SimplesHibrido
    } else {
        Regime::SimplesPuro
    };

    Ok(Comparacao {
        resultados: vec![
            puro(Cenario::ConsumidorFinal),
            puro(Cenario::B2bRegimeRegular),
            hibrido_cf,
            hibrido_b2b,
        ],
        fatia_b2b,
        ponto_equilibrio,
        resultado_puro: resultado_puro_total,
        resultado_hibrido,
        recomendacao,
        confianca: confianca(e.fracao_classificada, fatia_b2b, ponto_equilibrio),
        memoria: m.passos(),
    })
}

/// RN-09: `s* = Perda_consumidor ÷ (Ganho_B2B + Perda_consumidor)`.
fn ponto_equilibrio(
    perda_cf: Dinheiro,
    ganho_b2b: Dinheiro,
) -> Result<Option<Fracao>, ErroCalculo> {
    if ganho_b2b.valor() <= Decimal::ZERO {
        // O híbrido não ganha nem vendendo só para empresas: nunca compensa.
        return Ok(None);
    }
    if perda_cf.valor() <= Decimal::ZERO {
        // O híbrido não perde nem vendendo só a consumidor: sempre compensa.
        return Ok(Some(Fracao::ZERO));
    }
    Fracao::nova(perda_cf.valor() / (ganho_b2b.valor() + perda_cf.valor())).map(Some)
}

/// RN-10.
fn confianca(classificada: Fracao, s: Fracao, s_estrela: Option<Fracao>) -> Confianca {
    let perto_do_equilibrio = s_estrela
        .map(|se| (s.valor() - se.valor()).abs() < Decimal::new(5, 2))
        .unwrap_or(false);
    if perto_do_equilibrio || classificada.valor() < Decimal::new(70, 2) {
        Confianca::Baixa
    } else if classificada.valor() <= Decimal::new(90, 2) {
        Confianca::Media
    } else {
        Confianca::Alta
    }
}
