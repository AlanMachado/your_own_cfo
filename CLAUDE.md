# Convenções do your_own_cfo

Planejador de caixa e impostos para o Simples Nacional, em Rust. Leia o README para o contexto do produto. As regras de negócio (`RN-xx`) seguem o documento de requisitos da Fase 1.

## Branches e pull requests

- `main` = produção. `develop` = desenvolvimento. Nunca faça commit direto nelas: todo trabalho entra por pull request.
- Nome da branch: `feature/<task_number>_<funcionalidade_nome>`.
  - `task_number` começa em 0 e sobe uma unidade por tarefa.
  - `funcionalidade_nome` em `snake_case`, sem acentos. Exemplo: `feature/3_comparador_relatorio_pdf`.
- A feature sai de `develop` e volta para `develop` por PR. A `develop` vai para a `main` numa liberação de versão.
- Um PR só é aberto com o CI verde localmente (ver "Antes de enviar").

## Commits

- Mensagens em português, no imperativo, com o tipo na frente (Conventional Commits): `feat:`, `fix:`, `test:`, `docs:`, `refactor:`, `chore:`, `ci:`.
- Exemplo: `feat(motor): calcula o ponto de equilíbrio entre puro e híbrido`.
- Um commit por mudança lógica; nada de "ajustes" genéricos.

## Dinheiro e cálculo (regras inegociáveis)

- Valores monetários são sempre `Dinheiro`; alíquotas, `Aliquota`; partes de um todo, `Fracao` (`crates/motor/src/valores.rs`).
- **Nunca** use `f32` ou `f64` para dinheiro, alíquota ou percentual. O clippy está configurado para recusar aritmética de ponto flutuante.
- Arredonde só o valor final de cada tributo, com `Dinheiro::arredondar` (duas casas, metade para cima — RN-01). Nunca arredonde passos intermediários.
- Decimais trafegam em JSON como string, nunca como número.
- Regras legais (alíquotas, faixas, partilha) são **dados** com vigência e fonte legal, carregados de fora. Nenhuma alíquota fica escrita no código, exceto em testes.
- Todo cálculo registra os passos na memória de cálculo citando a `RN-xx` aplicada.

## Arquitetura

- `crates/motor` é puro: sem banco, rede, disco, relógio, async ou aleatoriedade. Datas e regras entram como parâmetros.
- Dependências em um sentido só: binários → crates de infraestrutura (`fila`, `nfe-parser`) → `motor`. O `motor` não importa nenhum outro crate do projeto.
- Bibliotecas usam `thiserror`, com um código estável por variante de erro (`fn codigo()`). `anyhow` só nos binários.
- Sem `unwrap()` fora de testes. Em testes, prefira `expect("o que se esperava")`.
- Sem `unsafe` (proibido no workspace).
- SQL fica em `migrations/`, numerado (`0002_nome.sql`). Uma migração publicada nunca é editada: corrija com uma nova.

## Nomes e idioma

- Tipos, funções e variáveis do domínio em português, sem acentos nos identificadores (`aliquota_efetiva`, `EntradaComparador`). Termos técnicos consagrados podem ficar em inglês (`payload`, `pool`).
- Comentários, mensagens de erro e documentação em português.

## Testes

- Toda regra de negócio tem teste. Uma mudança em fórmula vem com o caso que a justifica.
- `crates/motor/tests/caso_referencia.rs` precisa bater ao centavo com o documento de requisitos. Não altere os valores esperados sem a validação do contador.
- Invariantes vão em `proptest` (`crates/motor/tests/propriedades.rs`).
- Fixtures de XML em `fixtures/xml/` são **sintéticas**. Nunca faça commit de nota fiscal real, CPF ou CNPJ de verdade (LGPD).

## Antes de enviar

```bash
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Se o `rustup` não conseguir baixar a versão fixada no `rust-toolchain.toml` (ambiente sem acesso a `static.rust-lang.org`), rode com `RUSTUP_TOOLCHAIN=stable` desde que a versão instalada seja a mesma.
