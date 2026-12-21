//! Caso de referência da seção "Caso de referência" dos requisitos da Fase 1.
//! Todos os valores precisam bater ao centavo.

mod comum;

use comum::{entrada_referencia, reais, regras_2027};
use motor::{Anexo, Cenario, ErroCalculo, Fracao, Regime, aliquota_efetiva, comparar};
use rust_decimal_macros::dec;

#[test]
fn resultados_por_regime_e_cenario() {
    let c = comparar(&entrada_referencia(dec!(10000), dec!(0)), &regras_2027()).expect("calcula");

    let puro_cf = c.resultados[0];
    assert_eq!(puro_cf.das, reais(dec!(400.00)));
    assert_eq!(puro_cf.credito_entregue, reais(dec!(62.00)));
    assert_eq!(puro_cf.resultado, reais(dec!(2970.00)));

    let hib_cf = c.resultados[2];
    assert_eq!(hib_cf.cenario, Cenario::ConsumidorFinal);
    assert_eq!(hib_cf.base, reais(dec!(9049.77)));
    assert_eq!(hib_cf.das, reais(dec!(305.88)));
    assert_eq!(hib_cf.cbs_ibs_a_pagar, reais(dec!(320.23)));
    assert_eq!(hib_cf.resultado, reais(dec!(2743.89)));

    let hib_b2b = c.resultados[3];
    assert_eq!(hib_b2b.cenario, Cenario::B2bRegimeRegular);
    assert_eq!(hib_b2b.base, reais(dec!(9938.00)));
    assert_eq!(hib_b2b.credito_entregue, reais(dec!(1043.49)));
    assert_eq!(hib_b2b.das, reais(dec!(335.90)));
    assert_eq!(hib_b2b.cbs_ibs_a_pagar, reais(dec!(413.49)));
    assert_eq!(hib_b2b.resultado, reais(dec!(3602.10)));

    assert_eq!(
        c.resultado(Regime::SimplesPuro, Cenario::B2bRegimeRegular),
        Some(reais(dec!(2970.00)))
    );
}

#[test]
fn ponto_de_equilibrio_de_26_35_por_cento() {
    let c = comparar(&entrada_referencia(dec!(10000), dec!(0)), &regras_2027()).expect("calcula");
    let s_estrela = c
        .ponto_equilibrio
        .expect("o híbrido compensa em algum ponto");
    assert_eq!(
        s_estrela.arredondar(4),
        Fracao::nova(dec!(0.2635)).expect("fração")
    );
}

#[test]
fn so_consumidor_final_recomenda_puro() {
    let c = comparar(&entrada_referencia(dec!(10000), dec!(0)), &regras_2027()).expect("calcula");
    assert_eq!(c.fatia_b2b, Fracao::ZERO);
    assert_eq!(c.recomendacao, Regime::SimplesPuro);
    assert_eq!(c.resultado_hibrido, reais(dec!(2743.89)));
}

#[test]
fn metade_b2b_recomenda_hibrido() {
    let c = comparar(&entrada_referencia(dec!(5000), dec!(5000)), &regras_2027()).expect("calcula");
    assert_eq!(c.fatia_b2b, Fracao::nova(dec!(0.5)).expect("fração"));
    assert_eq!(c.recomendacao, Regime::SimplesHibrido);
    // 0,5 × 3.602,10 + 0,5 × 2.743,89 = 3.172,995 → 3.173,00
    assert_eq!(c.resultado_hibrido, reais(dec!(3173.00)));
    assert_eq!(c.ganho_do_hibrido(), reais(dec!(203.00)));
}

#[test]
fn memoria_de_calculo_cita_as_regras() {
    let c = comparar(&entrada_referencia(dec!(10000), dec!(0)), &regras_2027()).expect("calcula");
    let das_hibrido_b2b = c
        .memoria
        .iter()
        .find(|p| p.descricao == "Híbrido, B2B: DAS sem a fatia de CBS e IBS")
        .expect("passo registrado");
    assert_eq!(das_hibrido_b2b.regra, "RN-07");
    assert_eq!(das_hibrido_b2b.formula, "R$ 9.938,00 × 4% × (1 − 15,5%)");
    assert_eq!(das_hibrido_b2b.valor, reais(dec!(335.90)));
}

#[test]
fn aliquota_efetiva_da_segunda_faixa() {
    // (360.000 × 7,3% − 5.940) ÷ 360.000 = 5,65%
    let ae = aliquota_efetiva(&regras_2027(), Anexo::I, reais(dec!(360000))).expect("calcula");
    assert_eq!(ae.faixa, 2);
    assert_eq!(ae.aliquota.valor(), dec!(0.0565));
}

#[test]
fn rbt12_acima_das_faixas_e_recusado() {
    let r = aliquota_efetiva(&regras_2027(), Anexo::I, reais(dec!(360000.01)));
    assert_eq!(
        r,
        Err(ErroCalculo::Rbt12ForaDasFaixas(reais(dec!(360000.01))))
    );
}

#[test]
fn anexo_sem_regra_e_recusado() {
    let r = aliquota_efetiva(&regras_2027(), Anexo::III, reais(dec!(1000)));
    assert_eq!(r, Err(ErroCalculo::RegraAusente { anexo: Anexo::III }));
}

#[test]
fn vendas_zeradas_e_valores_negativos_sao_recusados() {
    let regras = regras_2027();
    assert_eq!(
        comparar(&entrada_referencia(dec!(0), dec!(0)), &regras),
        Err(ErroCalculo::VendasZeradas)
    );
    let mut e = entrada_referencia(dec!(10000), dec!(0));
    e.creditos_cbs_ibs = reais(dec!(-1));
    assert_eq!(
        comparar(&e, &regras),
        Err(ErroCalculo::ValorNegativo {
            campo: "creditos_cbs_ibs"
        })
    );
}

#[test]
fn comparacao_serializa_decimais_como_texto() {
    let c = comparar(&entrada_referencia(dec!(10000), dec!(0)), &regras_2027()).expect("calcula");
    let json = serde_json::to_value(&c).expect("serializa");
    assert_eq!(json["resultado_puro"], "2970.00");
    assert_eq!(json["recomendacao"], "SimplesPuro");
}
