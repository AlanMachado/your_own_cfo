# your_own_cfo

Planejador de caixa e impostos para empresas do Simples Nacional, vendido por escritórios de contabilidade aos seus clientes.

A Fase 1 responde a duas perguntas a partir das notas fiscais da empresa:

1. **Simples puro ou híbrido?** Em 2027 a empresa do Simples passa a escolher, a cada semestre, se recolhe IBS e CBS dentro do DAS ou pelo regime regular. O comparador calcula o resultado nos dois regimes e o ponto de equilíbrio entre eles.
2. **Quanto posso gastar com segurança?** O saldo do banco, menos impostos a pagar, custos fixos, reserva e lucro separado.

## Estado atual

| Parte | Situação |
| --- | --- |
| `crates/motor`: alíquota efetiva do Simples e comparador puro × híbrido | Pronto e testado com o caso de referência |
| `crates/nfe-parser`: leitura de NF-e, NFC-e e cancelamentos | Pronto e testado com XMLs sintéticos; NFS-e nacional pendente |
| `crates/fila`: fila de tarefas no Postgres | Pronto, com implementação em memória para testes |
| `bins/worker`: laço de execução das tarefas | Estrutura pronta; as tarefas ainda não têm implementação |
| Caixa seguro, API, telas | Ainda não iniciados |

## Estrutura

```text
crates/
  motor/        cálculos puros: sem banco, rede, disco ou relógio
  nfe-parser/   XML → documentos fiscais (quick-xml, em streaming)
  fila/         fila de tarefas na tabela `job` (FOR UPDATE SKIP LOCKED)
bins/
  worker/       consome a fila: importação, recálculo, relatório, expurgo
migrations/     SQL aplicado em ordem
fixtures/xml/   XMLs sintéticos para testes (nunca dados reais)
```

A dependência entre crates segue um sentido só: `worker` → `fila`, `nfe-parser` → `motor`. O motor não depende de nenhum outro crate do projeto.

## Como rodar

Pré-requisitos: Rust 1.97 (o `rust-toolchain.toml` instala a versão certa) e Docker para o Postgres local.

```bash
# Testes e verificações, os mesmos do CI
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# Postgres local com as migrações aplicadas
docker compose up -d
cp .env.example .env

# Worker
export $(cat .env | xargs)
cargo run -p worker
```

## Fluxo de trabalho

| Branch | Uso |
| --- | --- |
| `main` | O que está em produção |
| `develop` | Integração do desenvolvimento |
| `feature/<task_number>_<funcionalidade_nome>` | Uma tarefa, criada a partir de `develop` |

O número da tarefa começa em 0, e o nome da funcionalidade usa `snake_case`, sem acentos. Exemplo: `feature/0_importacao_xml`.

Cada feature volta para `develop` por pull request, com o CI verde. A `develop` vai para a `main` quando uma versão é liberada.

## Documentação

- **Requisitos da Fase 1:** regras de negócio (RN-01 a RN-13), funcionalidades, caso de referência e cronograma.
- **Análise técnica da Fase 1:** arquitetura, modelo de dados, formatos de importação, segurança e plano de testes.

As regras de negócio citadas no código (`RN-xx`) seguem a numeração do documento de requisitos.

## Aviso

Os cálculos são uma ferramenta de apoio e não substituem a análise do contador responsável. As tabelas legais precisam ser validadas por um contador antes de qualquer uso real.
