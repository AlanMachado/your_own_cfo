//! Invariantes do motor testadas com entradas aleatórias (proptest).

mod comum;

use comum::{entrada_referencia, reais, regras_2027};
use motor::{Anexo, Dinheiro, Fracao, aliquota_efetiva, comparar};
use proptest::prelude::*;
use rust_decimal::Decimal;

/// Valores em centavos, de R$ 0,01 a R$ 10 milhões.
fn centavos() -> impl Strategy<Value = Decimal> {
    (1i64..1_000_000_000).prop_map(|c| Decimal::new(c, 2))
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2_000))]

    #[test]
    fn arredondar_duas_vezes_e_igual_a_uma(v in -1_000_000_000_000i64..1_000_000_000_000, escala in 0u32..6) {
        let d = Dinheiro::new(Decimal::new(v, escala));
        prop_assert_eq!(d.arredondar().arredondar(), d.arredondar());
    }

    #[test]
    fn aliquota_efetiva_fica_entre_zero_e_a_nominal(rbt12 in 0i64..36_000_000) {
        let regras = regras_2027();
        let rbt12 = reais(Decimal::new(rbt12, 2));
        let ae = aliquota_efetiva(&regras, Anexo::I, rbt12).expect("dentro das faixas");
        let faixa = regras.faixa(Anexo::I, rbt12).expect("faixa");
        prop_assert!(ae.aliquota.valor() >= Decimal::ZERO);
        prop_assert!(ae.aliquota <= faixa.aliquota_nominal);
    }

    #[test]
    fn mais_credito_nunca_piora_o_hibrido(
        vendas in centavos(),
        extra in (1i64..=600_000).prop_map(|c| Decimal::new(c, 2)),
    ) {
        let regras = regras_2027();
        let mut e = entrada_referencia(vendas, Decimal::ZERO);
        let antes = comparar(&e, &regras).expect("calcula");
        // Mesmo valor pago, mas uma parte maior vira crédito.
        e.creditos_cbs_ibs = e.creditos_cbs_ibs + reais(extra);
        e.compras_com_credito = e.compras_com_credito - reais(extra);
        prop_assume!(!e.compras_com_credito.e_negativo());
        let depois = comparar(&e, &regras).expect("calcula");
        prop_assert!(depois.resultados[2].resultado >= antes.resultados[2].resultado);
        prop_assert!(depois.resultados[3].resultado >= antes.resultados[3].resultado);
    }

    #[test]
    fn no_ponto_de_equilibrio_os_regimes_empatam(vendas in centavos()) {
        let regras = regras_2027();
        let c = comparar(&entrada_referencia(vendas, Decimal::ZERO), &regras).expect("calcula");
        // s* = 0 significa "o híbrido sempre compensa": não há ponto de empate a conferir.
        if let Some(s) = c.ponto_equilibrio.filter(|s| *s > Fracao::ZERO) {
            let hib_cf = c.resultados[2].resultado;
            let hib_b2b = c.resultados[3].resultado;
            let misto = hib_b2b * s + hib_cf * s.complemento();
            let diferenca = (misto - c.resultado_puro).valor().abs();
            prop_assert!(diferenca <= Decimal::new(1, 2), "diferença de {diferenca}");
        }
    }

    #[test]
    fn fatia_b2b_corresponde_as_vendas(cpf in centavos(), cnpj in centavos()) {
        let c = comparar(&entrada_referencia(cpf, cnpj), &regras_2027()).expect("calcula");
        let esperado = Fracao::nova(cnpj / (cpf + cnpj)).expect("fração");
        prop_assert_eq!(c.fatia_b2b, esperado);
    }
}
