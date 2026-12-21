#![allow(dead_code)]

use motor::{Aliquota, Anexo, Dinheiro, EntradaComparador, FaixaSimples, Fracao, Partilha, Regras};
use rust_decimal::Decimal;
use rust_decimal_macros::dec;

pub fn reais(v: Decimal) -> Dinheiro {
    Dinheiro::new(v)
}

pub fn pct(v: Decimal) -> Aliquota {
    Aliquota::de_percentual(v).expect("alíquota de teste válida")
}

pub fn fracao_pct(v: Decimal) -> Fracao {
    Fracao::de_percentual(v).expect("fração de teste válida")
}

/// Regras de 2027 usadas nos testes.
///
/// - Anexo I, 1ª faixa: partilha de CBS e IBS conforme a tabela de 2027 (15,33% e 0,17%).
/// - Anexo I, 2ª faixa: alíquota nominal e parcela a deduzir reais; a partilha é FICTÍCIA,
///   só para os testes de alíquota efetiva. Não usar como dado legal.
pub fn regras_2027() -> Regras {
    Regras {
        versao: "teste-2027".into(),
        vigencia: "2027-01-01".into(),
        t_cbs: pct(dec!(10.4)),
        t_ibs: pct(dec!(0.1)),
        faixas: vec![
            FaixaSimples {
                anexo: Anexo::I,
                numero: 1,
                limite_rbt12: reais(dec!(180000)),
                aliquota_nominal: pct(dec!(4)),
                parcela_deduzir: reais(dec!(0)),
                partilha: Partilha {
                    cbs: fracao_pct(dec!(15.33)),
                    ibs: fracao_pct(dec!(0.17)),
                },
            },
            FaixaSimples {
                anexo: Anexo::I,
                numero: 2,
                limite_rbt12: reais(dec!(360000)),
                aliquota_nominal: pct(dec!(7.3)),
                parcela_deduzir: reais(dec!(5940)),
                partilha: Partilha {
                    cbs: fracao_pct(dec!(15.33)),
                    ibs: fracao_pct(dec!(0.17)),
                },
            },
        ],
    }
}

/// Caso de referência do documento de requisitos: comércio, Anexo I, 1ª faixa,
/// R$ 10.000 de vendas e R$ 6.000 de compras com R$ 630 de CBS e IBS destacados.
pub fn entrada_referencia(vendas_cpf: Decimal, vendas_cnpj_regular: Decimal) -> EntradaComparador {
    EntradaComparador {
        anexo: Anexo::I,
        rbt12: reais(dec!(120000)),
        vendas_cpf: reais(vendas_cpf),
        vendas_cnpj_regular: reais(vendas_cnpj_regular),
        vendas_cnpj_simples: reais(dec!(0)),
        compras_com_credito: reais(dec!(6000)),
        creditos_cbs_ibs: reais(dec!(630)),
        compras_sem_credito: reais(dec!(0)),
        fracao_classificada: Fracao::UM,
    }
}
