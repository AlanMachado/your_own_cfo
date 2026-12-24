# Convenções do your_own_cfo

Planejador de caixa e impostos para o Simples Nacional, em Rust. Leia o README para o contexto do produto. As regras de negócio (`RN-xx`) seguem o documento de requisitos da Fase 1.

## Idioma

- **Todo código é escrito em inglês:** nomes de crates, módulos, arquivos, tipos, funções, variáveis, campos, comentários, doc comments, mensagens de erro, logs, nomes de testes, tabelas e colunas SQL, valores de enums no banco e chaves de JSON.
- Ficam em português só os **textos exibidos ao usuário final** (contador e empresário), como `CalcStep::description` e `CalcStep::formula` na memória de cálculo, e o formato brasileiro de número (`R$ 1.234,56`, `10,4%`).
- Mensagens de erro são para desenvolvedores, em inglês. A tela traduz para o usuário a partir do código estável do erro (`fn code()`).
- Siglas e termos legais brasileiros sem tradução fiel ficam como estão, em minúsculas nos identificadores: `das`, `cbs`, `ibs`, `icms`, `iss`, `rbt12`, `cnpj`, `cpf`, `crt`, `Simples`.
- Documentação (README, este arquivo, docs) e mensagens de commit continuam em português.

## Glossário (termo do negócio → nome no código)

| Português | Código |
| --- | --- |
| Dinheiro / valor em reais | `Money` |
| Alíquota | `TaxRate` |
| Fração, fatia, participação | `Fraction` |
| Alíquota efetiva | `EffectiveRate`, `effective_rate` |
| Anexo do Simples | `Annex` |
| Faixa de faturamento | `SimplesBracket` |
| Alíquota nominal / parcela a deduzir | `nominal_rate` / `deduction` |
| Partilha do DAS | `Apportionment` |
| Regras legais, vigência | `Rules`, `effective_from` |
| Validação das regras (quem, quando) | `validated`, `validated_by`, `validated_on` |
| Versão que substitui outra | `--replaces`, `replaced_by` |
| Teto do ISS dentro do DAS | `IssCap`, `iss_cap`, `iss_capped` |
| Sublimite de receita | `revenue_sublimit` |
| Aviso de sublimite perto (alerta / valor escolhido) | `ComparisonWarning::NearSublimit` / `sublimit_alert_from` |
| Análise manual | `needs_manual_review` |
| Relatório em PDF | `report`, `ComparisonReport`, `TEMPLATE_VERSION` |
| Simples puro / híbrido | `SimplesRegime::Pure` / `SimplesRegime::Hybrid` |
| Regime regular | standard regime (`B2bStandardRegime`, `sales_to_standard_regime`) |
| Consumidor final | `Scenario::FinalConsumer` |
| Ponto de equilíbrio | `break_even` |
| Memória de cálculo | `Trace`, `CalcStep` |
| Nota fiscal / documento fiscal | `FiscalDocument` |
| Chave de acesso | `access_key` |
| Emitente / destinatário | `issuer` / `recipient` |
| Nota de serviço nacional (prestador / tomador) | `NfseNational`, `nfse_national` (`issuer` / `recipient`) |
| Competência | `accrual_date` |
| Serviço exportado | `exported_service` |
| Nota que a NFS-e substitui | `replaces` |
| Duplicata | `Installment` |
| Entrada / saída | `Direction::Inbound` / `Direction::Outbound` |
| Cancelamento | `CancellationEvent` |
| Fila / tarefa | `JobQueue` / `Job` |
| Importação, recálculo, relatório, expurgo | `JobKind::Import`, `Recalculation`, `Report`, `Purge` |
| Guardar até (prazo legal) | `keep_until` |
| Escritório de contabilidade | `office` |
| Empresa cliente | `company` |
| Lote de importação | `ImportBatch`, `import_batch` |
| Evento de cancelamento | `cancellation_event` |
| Nota de outra empresa (CNPJ não participa) | `other_cnpj` |
| Arquivo ignorado (não é XML) | `ignored` |
| Armazenamento de arquivos | `BlobStore` |
| Conjunto de regras legais (vigência) | `RuleSet`, `rule_set` |
| Classificação de cliente (regular / Simples) | `customer_classification` (`standard` / `simples`) |
| Cálculo guardado | `calculation` |
| Agregação das notas do período | `aggregate`, `Aggregation`, `AggregationSummary` |
| Venda / compra / comprador | `Sale` / `Purchase` / `Buyer` |
| Finalidade da nota (`finNFe`) / direção declarada (`tpNF`) | `Purpose` / `OperationType` |
| Receita da nota (sem IPI e ICMS-ST) | `revenue` |
| Opção de regime do emitente (`tpRegimeIBSCBS`) | `ibs_cbs_regime` |
| CBS e IBS devidos dentro do DAS (`gTribSN`) | `simples_cbs`, `simples_ibs` |
| Notas do período / devoluções | `PeriodInvoices` / `sale_returns`, `purchase_returns` |
| Origem do RBT12 (digitado / calculado) | `Rbt12Source::Entered` / `Rbt12Source::Computed` |
| RBT12 de empresa nova (proporcional / dois primeiros meses) | `Rbt12Source::Proportional` / `Rbt12Source::FirstBracket` |
| Data de abertura da empresa | `activity_started_on` |
| Mês do calendário | `YearMonth` |
| Meses sem venda (no período / no RBT12) | `empty_months` / `rbt12_empty_months` |
| Redução de alíquota (30%, 60%, zero) | `RateReduction` (`RegulatedProfessions`, `EssentialItems`, `ZeroRated`), `rate_reductions` |
| Vendas com alíquota reduzida / alíquotas das vendas | `ReducedSales`, `reduced_sales` / `sales_rates` |
| Saldo credor (valor / o que fazer com ele) | `credit_balance` / `CreditBalance` |
| Exportação | `export_sales`, `ComparisonWarning::ExportSales` |
| Sensibilidade | `sensitivity`, `SensitivityPoint` |
| Semestre | `semester_of` |
| Configuração do contador / escolhas de um nível | `Settings` / `SettingsOverride` |
| Padrão do escritório, exceção da empresa, origem | `ResolvedSettings`, `SettingSource`, `SettingsScope` |
| Histórico de configurações | `settings_change` |
| Base da CBS e do IBS no híbrido | `HybridBase` |
| CFOPs que contam como venda | `SaleCfops`, `SaleCfop` |
| Período de teste da CBS e do IBS (alíquotas, crédito) | `test_rates`, `TestPeriodCredit` |
| Ganho anual / ganho mínimo | `annual_gain` / `minimum_annual_gain` |
| Confiança / motivos que a limitam | `Confidence` / `ConfidenceReason`, `confidence_reasons` |
| Cobertura mínima das vendas sobre o RBT12 digitado | `minimum_sales_coverage` |
| Dia em que a opção passa a valer | `rules_on` |
| Decisão do contador / alertas | `regime_decision`, `Decision` / `DecisionWarning` |
| Decisão em vigor no semestre | `in_force` |

Termo novo do domínio: escolha o nome em inglês, use-o de forma consistente e acrescente-o a esta tabela no mesmo PR.

## Branches e pull requests

- `main` = produção. `develop` = desenvolvimento. Nunca faça commit direto nelas: todo trabalho entra por pull request.
- Nome da branch: `feature/<task_number>_<funcionalidade_nome>`.
  - `task_number` começa em 0 e sobe uma unidade por tarefa.
  - `funcionalidade_nome` em `snake_case`, em inglês, sem acentos. Exemplo: `feature/3_comparison_pdf_report`.
- A feature sai de `develop` e volta para `develop` por PR. A `develop` vai para a `main` numa liberação de versão.
- Um PR só é aberto com o CI verde localmente (ver "Antes de enviar").

## Commits

- Mensagens em português, no imperativo, com o tipo na frente (Conventional Commits): `feat:`, `fix:`, `test:`, `docs:`, `refactor:`, `chore:`, `ci:`.
- Exemplo: `feat(engine): calcula o ponto de equilíbrio entre puro e híbrido`.
- Um commit por mudança lógica; nada de "ajustes" genéricos.

## Dinheiro e cálculo (regras inegociáveis)

- Valores monetários são sempre `Money`; alíquotas, `TaxRate`; partes de um todo, `Fraction` (`crates/engine/src/values.rs`).
- **Nunca** use `f32` ou `f64` para dinheiro, alíquota ou percentual. O clippy está configurado para recusar aritmética de ponto flutuante.
- Arredonde só o valor final de cada tributo, com `Money::rounded` (duas casas, metade para cima — RN-01). Nunca arredonde passos intermediários.
- Decimais trafegam em JSON como string, nunca como número.
- Regras legais (alíquotas, faixas, partilha) são **dados** com vigência e fonte legal, carregados de fora. Nenhuma alíquota fica escrita no código, exceto em testes.
- Todo cálculo registra os passos no `Trace` citando a `RN-xx` aplicada.
- Regras legais entram por arquivo JSON (`worker load-rules`) e ficam em `rule_set` com `validated`. Os arquivos reais ficam em `rules/`, um por versão; `dev/rules/` é só para desenvolvimento. O `legal_source` aparece para o contador, então fica em português nos arquivos de `rules/`. Dois conjuntos não podem valer nas mesmas datas (`RULE_SET_OVERLAP`).
- **Só o contador valida um conjunto.** Um arquivo nunca se declara validado: a validação entra com `worker validate-rules`, com o nome dele e a data do documento assinado. Depois disso, o conteúdo não muda (`RULE_SET_LOCKED`). Correção ou mudança de lei é uma versão nova, carregada com `--replaces`. Ao mudar um arquivo de `rules/`, mantenha os testes de `bins/worker/tests/rules_2027.rs` passando.
- **Lei × configuração:** alíquota, faixa, partilha e datas são lei e ficam em `rule_set`, iguais para todos. Interpretação e critério de negócio são configuração (`crates/engine/src/settings.rs`), escolhida pelo contador por escritório ou por empresa. Nunca deixe o contador digitar uma alíquota legal, nem fixe no código uma interpretação em aberto.
- Configuração nova é sempre uma opção fechada, com padrão do sistema, teste para cada opção e o campo em `Settings`, `SettingsOverride` e `SettingSources`. A tabela `settings_change` só recebe inserções. O cálculo guarda as configurações usadas.
- **O sistema recomenda, o contador decide** (RN-16). Alertas nunca impedem uma decisão. A tabela `regime_decision` também só recebe inserções, e cada decisão aponta para o cálculo em que se baseou.
- Mudou o resultado de algum cálculo? Suba a versão do crate `engine`: ela fica gravada em cada cálculo (RN-13).
- A agregação das notas é pura e fica no `engine` (`aggregate`); o worker só carrega os dados e grava o resultado.
- **Dado que falta aparece na confiança.** Quando um dado ausente pode mudar a recomendação, crie um `ConfidenceReason` com o teto certo e o texto no relatório. Nunca preencha a lacuna em silêncio.
- **Redução de alíquota:** o percentual é lei e fica em `rule_set`; que parte das vendas se enquadra é configuração. A redução não vale para o Simples puro.
- O crédito de uma compra segue o regime do **fornecedor** (RN-05), lido dos campos da nota, não só do CRT. O `vNF` não inclui a CBS e o IBS cobrados por fora: nunca os subtraia dele.

## Arquitetura

- `crates/engine` é puro: sem banco, rede, disco, relógio, async ou aleatoriedade. Datas e regras entram como parâmetros.
- Dependências em um sentido só: binários → crates de infraestrutura (`db`, `storage`, `job-queue`, `nfe-parser`, `report`) → `engine`. Os crates de infraestrutura não dependem uns dos outros; quem junta banco, storage e parser é o binário (`bins/worker`). O `engine` não importa nenhum outro crate do projeto.
- Lógica do worker fica em `bins/worker/src/lib.rs` e seus módulos; o `main.rs` só trata a linha de comando. Assim os testes em `bins/worker/tests/` usam a mesma lógica. Cada tipo de job roda pela trait `TaskRunner`, que permite testar o laço da fila sem banco.
- **Relatório em PDF** (`crates/report`): nada é calculado ali. `view.rs` transforma os valores guardados em texto em português, e o template `templates/comparison.typ` só distribui na página. O mesmo dado gera sempre os mesmos bytes: sem relógio, rede ou fonte do sistema. Mudou o template ou um texto? Suba `TEMPLATE_VERSION`, porque ela faz parte do nome do arquivo. Para ver as páginas, rode `cargo test -p report` com `REPORT_SAMPLE_DIR` apontando para uma pasta.
- Um erro que tentar de novo não resolve (`needs_manual_review`) usa `JobQueue::reject`: a tarefa falha na hora, com o código do erro no início da mensagem.
- Bibliotecas usam `thiserror`, com um código estável por variante de erro (`fn code()`, em `UPPER_SNAKE_CASE`). `anyhow` só nos binários.
- Sem `unwrap()` fora de testes. Em testes, prefira `expect("what was expected")`.
- Sem `unsafe` (proibido no workspace).
- SQL fica em `migrations/`, numerado (`0002_name.sql`). Depois do primeiro deploy, uma migração publicada nunca é editada: corrija com uma nova. Quem aplica as migrações é o worker (`db::migrate`, ao iniciar ou com `worker migrate`).
- Queries ficam no crate `db`, sempre com as macros `sqlx::query!`/`query_as!`, conferidas na compilação. O `.cargo/config.toml` liga `SQLX_OFFLINE=true`, e a conferência usa os dados em `.sqlx/`. Depois de mudar qualquer SQL ou migração, regenere com o banco migrado e faça commit de `.sqlx/` junto:
  ```bash
  SQLX_OFFLINE=false DATABASE_URL=postgres://cfo:cfo@localhost:5432/cfo cargo sqlx prepare --workspace
  ```
  O CI falha (`cargo sqlx prepare --check`) se `.sqlx/` estiver desatualizado.
- Arquivos (ZIPs enviados, XMLs originais, relatórios) passam pelo `storage::BlobStore`. Localmente é o SeaweedFS do `docker-compose.yml`; em produção, o Supabase Storage pela API S3. Não use MinIO: o projeto parou de publicar imagens.
- **Período é por competência:** toda busca de notas usa `accrual_date`, nunca `issued_at`, que serve só para o prazo de guarda.
- **NFS-e:** o leitor (`nfe-parser/src/nfse.rs`) aceita os leiautes 1.00, 1.01 e 1.02 ao mesmo tempo. Antes de ler um campo novo, confira o caminho no XSD ou na nota técnica do portal gov.br/nfse. O regime do prestador vira os mesmos códigos da NF-e (`CRT` e `tpRegimeIBSCBS`), para o motor tratar as duas do mesmo jeito.
- O conteúdo enviado pelo usuário é hostil até prova em contrário: o ZIP passa pelos limites de `safe_zip` e o XML pelo limite de profundidade do `nfe-parser`.

## Testes

- Toda regra de negócio tem teste. Uma mudança em fórmula vem com o caso que a justifica.
- `crates/engine/tests/reference_case.rs` precisa bater ao centavo com o documento de requisitos. Não altere os valores esperados sem a validação do contador.
- Invariantes vão em `proptest` (`crates/engine/tests/properties.rs`).
- Testes de integração (Postgres + S3) leem `TEST_DATABASE_URL` e `TEST_S3_ENDPOINT` e são pulados sem elas. O CI define `REQUIRE_INTEGRATION_TESTS=1`, que transforma a ausência em falha. Cada teste cria o próprio escritório e a própria empresa, para não depender de ordem nem de dados antigos. Testes que precisam de regras usam os conjuntos `test-2090`, que vale só em 2090, e `test-2089-rates`, com alíquotas de teste em 2089, para não colidir com regras reais ou de desenvolvimento. O preparo comum fica em `bins/worker/tests/common/`, e a empresa do caso de referência em `common/reference.rs`.
- Fixtures de XML em `fixtures/xml/` são **sintéticas**. Nunca faça commit de nota fiscal real, CPF ou CNPJ de verdade (LGPD).

## Comandos para o usuário

O desenvolvedor usa Windows. Ao passar comandos para ele rodar na máquina dele, use **PowerShell**, não bash. Em comandos `psql` repassados pelo `docker compose exec`, evite aspas duplas dentro do SQL (use `jsonb_build_object` para JSON).

## Antes de enviar

```bash
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Se o `rustup` não conseguir baixar a versão fixada no `rust-toolchain.toml` (ambiente sem acesso a `static.rust-lang.org`), rode com `RUSTUP_TOOLCHAIN=stable` desde que a versão instalada seja a mesma.
