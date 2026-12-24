# your_own_cfo

Planejador de caixa e impostos para empresas do Simples Nacional, vendido por escritórios de contabilidade aos seus clientes.

A Fase 1 responde a duas perguntas a partir das notas fiscais da empresa:

1. **Simples puro ou híbrido?** Em 2027 a empresa do Simples passa a escolher, a cada semestre, se recolhe IBS e CBS dentro do DAS ou pelo regime regular. O comparador calcula o resultado nos dois regimes e o ponto de equilíbrio entre eles.
2. **Quanto posso gastar com segurança?** O saldo do banco, menos impostos a pagar, custos fixos, reserva e lucro separado.

## Estado atual

| Parte | Situação |
| --- | --- |
| `crates/engine`: alíquota efetiva do Simples, comparador puro × híbrido, agregação das notas e configurações do contador | Pronto e testado com o caso de referência |
| `crates/nfe-parser`: leitura de NF-e, NFC-e, NFS-e nacional e cancelamentos | Pronto e testado com XMLs sintéticos; falta conferir com notas reais |
| `crates/job-queue`: fila de tarefas no Postgres | Pronta, com implementação em memória para testes |
| `crates/db`: acesso ao banco com queries checadas na compilação | Escritórios, empresas, importação, regras legais, classificação de clientes, configurações e cálculos |
| `crates/storage`: arquivos no S3 (SeaweedFS local, Supabase Storage em produção) | Pronto |
| `crates/report`: relatório da comparação em PDF (typst) | Pronto, com link de download de 24 horas |
| `bins/worker`: importação de ZIP de XMLs, comparador com as notas importadas e relatório em PDF | Prontos; expurgo ainda pendente |
| Configurações do contador, por escritório e por empresa | Prontas no banco e na linha de comando; tela ainda não iniciada |
| Registro da decisão do contador, por empresa e semestre | Pronto no banco e na linha de comando; tela ainda não iniciada |
| Regras legais de 2027, com os cinco anexos do Simples | Prontas em `rules/2027.1.json`; a validação é registrada com `validate-rules` quando o contador assinar o documento |
| Caixa seguro, API, telas | Ainda não iniciados |

## Estrutura

```text
crates/
  engine/       cálculos puros: sem banco, rede, disco ou relógio
  nfe-parser/   XML → documentos fiscais (quick-xml, em streaming)
  job-queue/    fila de tarefas na tabela `job` (FOR UPDATE SKIP LOCKED)
  db/           queries sqlx::query! (dados salvos em .sqlx/)
  storage/      BlobStore: put/get/delete e URLs pré-assinadas de upload e download
  report/       relatório em PDF: textos, template typst e fontes embutidas
bins/
  worker/       consome a fila: import, recalculation, report, purge
migrations/     SQL aplicado em ordem pelo worker
rules/          regras legais, um arquivo JSON por versão
fixtures/xml/   XMLs sintéticos para testes (nunca dados reais); services/ tem as notas de serviço
dev/seaweedfs/  credenciais de desenvolvimento e criação do bucket
dev/rules/      alíquotas de teste de 2026, só para desenvolvimento
```

A dependência entre crates segue um sentido só: `worker` → `db`, `storage`, `job-queue`, `nfe-parser`, `report` → `engine`. O `engine` não depende de nenhum outro crate do projeto.

O código (nomes, comentários, mensagens de erro e logs) é escrito em inglês. A documentação e os textos mostrados ao usuário final ficam em português. Veja o glossário no [CLAUDE.md](CLAUDE.md).

### Como a importação funciona

1. O ZIP vai para o storage em `uploads/<lote>.zip`, e um job `import` entra na fila com `{"import_batch_id": ...}`.
2. O worker abre o ZIP com limites contra arquivo malicioso: até 200 MB, 20 mil arquivos, 5 MB por arquivo, 2 GB descompactados e taxa de compressão suspeita (zip bomb). Arquivos do macOS (`__MACOSX/`, `._*`, `.DS_Store`) são pulados; PDFs e outros anexos contam como "ignorados".
3. Cada XML é lido, conferido com o CNPJ da empresa (entrada, saída ou de outra empresa) e guardado comprimido em `xml/<empresa>/<sha256>.xml.gz` até 31/12 do quinto ano seguinte à emissão.
4. Notas, duplicatas e cancelamentos vão para o banco. A chave é `(empresa, chave de acesso)`, então reimportar o mesmo ZIP não duplica nada, e um cancelamento que chega antes da nota é aplicado quando a nota chegar.
5. O lote guarda os contadores e até mil erros por arquivo, com o código estável de cada um. ZIP inválido encerra o lote como `failed` sem novas tentativas; falha de banco ou storage devolve o job para a fila.

### Como a nota de serviço (NFS-e) é lida

O leitor aceita a NFS-e do **padrão nacional** (raiz `NFSe`), nos leiautes 1.00, 1.01 (NT 004) e 1.02 (NT 009), que funcionam em paralelo. As que têm leiaute próprio da prefeitura dão `UNSUPPORTED_TYPE`.

- **Competência:** a nota conta no mês do serviço (`dCompet`), não no da emissão. Um serviço de março com nota emitida em abril entra em março. O campo no banco é `accrual_date`, e nas outras notas ele é a data de emissão.
- **Quem vendeu:** é o prestador (`prest`), mesmo quando quem emite é o cliente. Um prestador pessoa física ou do exterior fica sem CNPJ.
- **Valor:** preço do serviço menos o desconto incondicionado. O imposto retido pelo cliente faz parte do preço, então o valor líquido (`vLiq`) não é usado.
- **Crédito das compras:** o regime do prestador vem de `opSimpNac` e `regApIBSCBSSN`. O do Simples puro dá só o que ele deve no DAS (`gTribSN`). O leiaute 1.01 não traz esses campos, então a compra de um prestador do Simples nesse leiaute fica sem crédito e é contada em `simples_suppliers_without_tax_count`, que aparece no relatório.
- **Exportação:** serviço com `tribISSQN` = 3 fica fora da comparação, como a mercadoria exportada.
- **Substituição:** a nota nova traz a chave da antiga, e a antiga é cancelada mesmo que o evento não esteja no ZIP. Sem isso, o mesmo serviço contaria duas vezes.
- **Eventos:** só os quatro que cancelam são lidos (a pedido, por substituição, deferido pelo fisco e de ofício). Os outros, como a confirmação do cliente, dão `UNSUPPORTED_TYPE`.
- **Ambiente de teste:** nota ou evento de homologação (`tpAmb` = 2) dá `TEST_DOCUMENT`. Vale também para a NF-e.

### Como o comparador usa as notas

1. As regras legais (CBS, IBS e faixas do Simples) ficam no banco como um conjunto com vigência e fonte (`rule_set`), carregado de um arquivo JSON. Dois conjuntos não podem valer nas mesmas datas. Veja "Como as regras legais são validadas".
2. O job `recalculation` recebe `{"company_id", "period_from", "period_to"}` (datas inclusivas, horário de Brasília) e usa o conjunto de regras vigente no primeiro dia do período. Para decidir um semestre futuro com notas passadas, `rules_on` diz em que dia a opção passa a valer, e as regras desse dia são usadas.
3. O RBT12 é o digitado na empresa. Sem ele, é a receita das notas importadas, menos as devoluções, em 12 meses. A partir de 2027, essa janela termina um mês antes: para março de 2027, vai de fevereiro de 2026 a janeiro de 2027. Quando `rules_on` é posterior ao período, são os 12 meses que terminam com ele.

   **Empresa nova.** Com a data de abertura informada, o RBT12 segue a regra de início de atividade: 1ª faixa nos dois primeiros meses e, do 3º ao 13º, a média mensal até então × 12. O mês de abertura conta inteiro. Em um período mais longo, vale o último mês dele. O período também passa a começar na abertura, para não diluir o ganho anual. Uma nota emitida antes da abertura indica data errada, e a comparação é recusada. Sem a data, uma empresa nova parece uma empresa antiga com notas faltando.
4. As notas do período, sem as canceladas, são separadas pela direção da mercadoria (`tpNF`) e pela finalidade (`finNFe`):
   - venda com CPF ou sem destinatário: consumidor final;
   - venda a CNPJ marcado como Simples: também conta como consumidor final;
   - venda a qualquer outro CNPJ: regime regular, o padrão da RN-04;
   - devolução de venda: reduz as vendas do período em que ocorreu;
   - compra de fornecedor do regime regular ou do Simples híbrido: a CBS e o IBS destacados viram crédito;
   - compra de fornecedor do Simples puro: o crédito é só o que ele deve no DAS (`gTribSN`);
   - compra de MEI ou sem imposto informado: sem crédito;
   - devolução de compra: reduz a compra e o crédito;
   - notas de ajuste, de crédito e de débito: ficam de fora e aparecem em `needs_review_count`;
   - exportação (CFOP que começa com 7): fica fora da comparação e do RBT12 calculado, e aparece em `export_sales` com o alerta `ExportSales`. Ela não paga CBS e IBS em nenhum dos regimes, então a diferença entre eles não muda. As compras ligadas a ela continuam na conta.

   O valor da venda é produtos + serviços + frete + seguro + outras despesas − descontos, sem IPI nem ICMS-ST.

   **Alíquota reduzida.** Alguns produtos e serviços pagam menos CBS e IBS no regime regular: 30% menos, 60% menos ou zero (LC 214/2025, arts. 125, 127, 128 e 143). O contador informa que parte das vendas está em cada redução (`reduced_sales`), e o resto paga a alíquota cheia. A redução vale só no híbrido: no puro, a alíquota do anexo cobre qualquer venda. O sistema não descobre isso sozinho pelas notas, e esquecer de marcar pode inverter a recomendação. Por isso, o relatório diz quando nenhuma venda foi marcada.

   **Saldo credor.** Quando os créditos das compras passam da CBS e do IBS devidos no híbrido, a sobra aparece em `credit_balance`, com o alerta `CreditBalance`. O contador decide se ela conta como ganho ou fica fora do resultado.

   **Sensibilidade.** `sensitivity` mostra o ganho anual e a recomendação com 10 pontos a menos e a mais de vendas para empresas.
5. A confiança (RN-10) só é alta quando nada a limita. Os motivos ficam em `confidence_reasons`, e vale o limite mais baixo:

   | Motivo | Quando | Confiança máxima |
   | --- | --- | --- |
   | `ShortPeriod` | menos de 12 meses de notas | média |
   | `SomeUnclassifiedSales` | de 70% a 90% das vendas classificadas | média |
   | `ManyUnclassifiedSales` | menos de 70% das vendas classificadas | baixa |
   | `NearBreakEven` | `s` a menos de 5 pontos do ponto de equilíbrio | baixa |
   | `EmptyMonths` | algum mês inteiro do período sem nota de venda | média |
   | `MissingSales` | vendas do período, levadas a um ano, abaixo do mínimo esperado para o RBT12 digitado | baixa |
   | `IncompleteRbt12` | RBT12 vindo das notas, com algum mês inteiro sem venda | baixa |
   | `MissingPurchases` | comércio ou indústria (Anexos I e II) sem nenhuma compra importada | baixa |

   Contam como classificadas as vendas a pessoa física e a clientes que o contador marcou. Um CNPJ que ficou no padrão conta como suposição. O `MissingSales` não se aplica ao RBT12 calculado, que vem das mesmas notas. Os meses sem venda ficam em `empty_months` e `rbt12_empty_months`, e o relatório os lista. O `MissingPurchases` existe porque, sem os créditos das compras, o híbrido parece pior do que é. A confiança não muda os valores nem a recomendação.
6. O cálculo fica guardado em `calculation`, com as entradas, as configurações usadas, a versão das regras, se elas foram validadas e a versão do motor (RN-13).

### O que o contador configura

A lei é igual para todos e fica em `rule_set`. O que é interpretação ou critério de negócio, o contador escolhe (RN-14). Ele define um padrão para o escritório e muda só o que for diferente em cada empresa. Cada escolha vale na ordem empresa → escritório → padrão do sistema.

| Configuração | Opções | Padrão do sistema |
| --- | --- | --- |
| `hybrid_base`: o ICMS e o ISS pagos no DAS saem da base da CBS e do IBS no híbrido? | `full_amount` (não saem), `excluding_icms_iss` (saem) | `full_amount` |
| `sale_cfops`: quais CFOPs contam como venda, na comparação e no RBT12 | `all` ou uma lista de CFOPs de saída | `all` |
| `test_period_credit`: crédito das compras emitidas no período de teste da CBS e do IBS | `as_shown` (valor da nota), `convert` (converte para as alíquotas em vigor), `convert_and_estimate` (converte e estima as notas que não informam) | `convert` |
| `simples_supplier_credit_rate`: crédito estimado do fornecedor do Simples no período de teste | percentual sobre a nota; só vale com `convert_and_estimate` | 0% |
| `minimum_annual_gain`: ganho anual mínimo para recomendar o híbrido (RN-15) | valor em reais | R$ 0,00 |
| `minimum_sales_coverage`: parte do RBT12 digitado que as vendas do período, levadas a um ano, precisam alcançar (RN-10) | percentual; 0% desliga a verificação | 70% |
| `sublimit_alert_from`: RBT12 a partir do qual avisar que o sublimite está perto (RN-02) | valor em reais | R$ 3.000.000,00 |
| `reduced_sales`: parte das vendas internas em cada redução de alíquota | percentual para `regulated_professions` (30% menos), `essential_items` (60% menos) e `zero_rated` (zero); a soma não passa de 100% | nenhuma |
| `credit_balance`: o que fazer com os créditos que sobram no híbrido | `count_as_gain` (conta como ganho), `ignore` (fica fora do resultado) | `count_as_gain` |

- Toda mudança registra quem fez, quando e por quê. As versões antigas ficam em `settings_change`.
- Cada cálculo guarda as configurações que usou e de onde veio cada uma. Mudar depois não altera os cálculos antigos.
- O resultado mostra quanto do crédito foi convertido, quanto foi estimado e a receita excluída por CFOP.

### Como as regras legais são validadas

1. O arquivo entra com `load-rules`, sempre como **não validado**. O engine confere se as faixas estão em ordem e se as fatias não passam de 100%. Enquanto é rascunho, carregar de novo corrige o conteúdo.
2. Quando o contador assina o documento de validação, `validate-rules` grava o nome dele e a data. A partir daí, o conteúdo daquela versão não muda mais (`RULE_SET_LOCKED`).
3. Mudou a lei, ou apareceu um erro? Crie uma versão nova e carregue com `--replaces <versão antiga>`. A antiga sai de vigor, mas fica no banco, porque cálculos e decisões apontam para ela.

O arquivo `rules/2027.1.json` tem os cinco anexos, com seis faixas cada:

- **Teto do ISS:** na 5ª faixa dos Anexos III e IV, o ISS para em 5% da receita. O que sobra da alíquota efetiva é dividido com fatias próprias de CBS e IBS (RN-02).
- **Sublimite:** acima de R$ 3,6 milhões de RBT12, o ICMS, o ISS e o IBS saem do DAS. Por decisão do contador, o sistema não recomenda nenhum regime nesse caso: a comparação é recusada com `RBT12_ABOVE_SUBLIMIT`, que a tela traduz como "precisa de análise manual", e a tarefa da fila falha de vez, sem novas tentativas.
- **Reduções de alíquota:** quanto cada redução tira da CBS e do IBS. Quais vendas se enquadram é escolha do contador (`reduced_sales`).
- **Perto do sublimite:** a partir de R$ 3 milhões (configurável), o cálculo sai normalmente, com o alerta `NearSublimit`, que também aparece na decisão e no relatório.

### Como a decisão do contador é registrada

O sistema recomenda, e quem decide é o contador (RN-16). Cada decisão guarda a empresa, o semestre, o regime escolhido, o cálculo em que ela se baseou, quem decidiu, quando e por quê.

- O semestre vem do próprio cálculo: é o que contém o `rules_on`.
- Uma decisão nova para o mesmo semestre substitui a anterior, que continua no histórico. A tabela `regime_decision` só recebe inserções.
- O contador pode decidir contra a recomendação. Nada impede a decisão, mas ela sai com alertas:

  | Alerta | Quando |
  | --- | --- |
  | `AgainstRecommendation` | o regime escolhido é diferente do recomendado |
  | `LowConfidence` | a confiança do cálculo é baixa |
  | `RulesNotValidated` | as regras legais usadas não foram validadas por um contador |
  | `NearSublimit` | o RBT12 está perto do sublimite de receita |
  | `RecommendationChanged` | um cálculo mais novo do mesmo semestre recomenda o outro regime |

Registrar a decisão aqui **não faz a opção pelo híbrido**. Ela continua sendo feita no Portal do Simples Nacional, dentro do prazo legal, que o sistema ainda não acompanha.

Limitações atuais:

- Devoluções não passam pelo filtro de CFOP.
- Uma empresa sazonal, que fecha em algum mês, também recebe o aviso de mês sem venda.
- Acima do sublimite de R$ 3,6 milhões, a análise é manual.
- A redução de alíquota vale igual para as vendas a consumidor e a empresas.
- Na NFS-e, o reembolso de despesas de terceiros (`vAjusteBC`) conta como receita, e o dígito verificador da chave não é conferido.
- Bares, restaurantes, hotéis e imóveis têm regimes específicos, com outras reduções e regras de crédito, que o sistema ainda não calcula nem avisa. O mesmo vale para substituição tributária e para empresa com mais de um anexo.
- Venda a comercial exportadora (CFOPs 5501, 5502, 6501 e 6502) conta como venda interna.

## Como rodar no Windows (PowerShell)

Pré-requisitos: [Rust](https://rustup.rs) (o `rust-toolchain.toml` instala a versão 1.97.0), [Docker Desktop](https://www.docker.com/products/docker-desktop/) aberto com "Engine running" e Git.

Compilar não precisa de banco: o `.cargo/config.toml` liga o `SQLX_OFFLINE`, e as queries são conferidas contra os dados salvos em `.sqlx/`.

### 1. Testes e verificações (os mesmos do CI)

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Sem as variáveis do passo 3, os testes de integração aparecem como aprovados mas são pulados (a mensagem `skipping` aparece com `-- --nocapture`).

Só o caso de referência dos R$ 10 mil:

```powershell
cargo test -p engine --test reference_case
```

### 2. Postgres e SeaweedFS locais

```powershell
docker compose up -d
docker compose ps
docker compose logs seaweedfs-init
```

O `docker compose ps` deve mostrar `postgres` e `seaweedfs` rodando; o `seaweedfs-init` aparece como encerrado, o que é normal, porque ele só cria o bucket e sai. O último comando deve mostrar `bucket your-own-cfo ready`. A página do SeaweedFS fica em http://localhost:9333.

As migrações agora são aplicadas pelo worker, não pelo Docker. Recrie o banco local uma vez se ele foi criado antes dessa mudança, ou se tem notas importadas antes da migração `0005`. Essas notas não têm todos os campos novos, e reimportar por cima não os preenche, porque a importação pula notas que já existem:

```powershell
docker compose down -v
docker compose up -d
```

### 3. Variáveis de ambiente (em cada terminal)

```powershell
$env:DATABASE_URL = "postgres://cfo:cfo@localhost:5432/cfo"
$env:S3_ENDPOINT = "http://localhost:8333"
$env:S3_ACCESS_KEY = "cfo-dev-access"
$env:S3_SECRET_KEY = "cfo-dev-secret"
$env:RUST_LOG = "info"
```

Para rodar os testes de integração contra esses serviços:

```powershell
$env:TEST_DATABASE_URL = $env:DATABASE_URL
$env:TEST_S3_ENDPOINT = $env:S3_ENDPOINT
$env:REQUIRE_INTEGRATION_TESTS = "1"
cargo test --workspace
```

### 4. Importar um ZIP de XMLs

Monte um ZIP com os XMLs sintéticos:

```powershell
Compress-Archive -Path fixtures\xml\*.xml -DestinationPath $env:TEMP\notas.zip -Force
```

Importar na hora, sem a fila (cria o escritório "Dev office" e a empresa, se não existirem):

```powershell
cargo run -p worker -- dev-import --cnpj 12345678000199 --zip $env:TEMP\notas.zip --now
```

Com `--now` basta o Docker estar no ar: o próprio comando faz a importação e termina, sem precisar do worker rodando. O `cargo` também não é um serviço, ele só compila e executa o programa.

O resultado esperado com os fixtures é `total: 5`, `new_documents: 2`, `cancellations: 1`, `ignored: 0` e `failed: 2`. As duas falhas são esperadas: `NOT_AUTHORIZED` (nota sem protocolo de autorização) e `UNSUPPORTED_TYPE` (CT-e). Rodar de novo dá `duplicated: 3` (as duas notas e o cancelamento) e nenhuma nota nova.

Pela fila, como em produção: sem `--now` o comando só envia o ZIP e cria o job. Deixe o worker rodando em outro terminal (com as mesmas variáveis):

```powershell
cargo run -p worker
```

### 5. Consultar o resultado

```powershell
docker compose exec postgres psql -U cfo -d cfo -c "select id, status, total, new_documents, duplicated, cancellations, other_cnpj, ignored, failed from import_batch order by created_at desc limit 5;"
docker compose exec postgres psql -U cfo -d cfo -c "select access_key, direction, doc_type, total, cancelled, keep_until from fiscal_document order by issued_at;"
docker compose exec postgres psql -U cfo -d cfo -c "select id, kind, status, attempts, error, run_at from job order by id desc limit 5;"
```

Os erros de cada arquivo ficam na coluna `errors` do lote:

```powershell
docker compose exec postgres psql -U cfo -d cfo -c "select jsonb_pretty(errors) from import_batch order by created_at desc limit 1;"
```

Os XMLs guardados podem ser vistos no navegador de arquivos do SeaweedFS, em http://localhost:8888/buckets/your-own-cfo/.

### 6. Comparar puro × híbrido

Carregue as regras de 2027 e as alíquotas de teste. Enquanto a validação não for registrada, o worker avisa em cada cálculo que as regras **não foram validadas**.

```powershell
cargo run -p worker -- load-rules --file rules/2027.1.json
cargo run -p worker -- load-rules --file dev/rules/dev-2026-test-rates.json
```

Se o banco ainda tem as regras antigas de desenvolvimento, o primeiro comando responde `overlaps rule set dev-2027-annex-i-unvalidated`. Nesse caso, substitua:

```powershell
cargo run -p worker -- load-rules --file rules/2027.1.json --replaces dev-2027-annex-i-unvalidated
```

Quem já tinha carregado a versão `2027.1` precisa carregar de novo, porque ela ganhou as reduções de alíquota. Sem isso, marcar vendas com alíquota reduzida dá o erro `MISSING_RATE_REDUCTION`.

O primeiro tem as regras de 2027, que começam em 01/03/2027 por causa do adiamento decidido no STF (ainda sem referendo do plenário). O segundo tem só as alíquotas de teste, que servem para ler as notas emitidas antes disso.

Depois de importar as notas (passo 4), compare um período. O `--rules-on` é o dia em que a opção passaria a valer: 01/07/2027 para quem decide na janela de março. O `--rbt12` é opcional e não inclui exportação; sem ele, o RBT12 vem das notas importadas. Para uma empresa nova, acrescente `--activity-start` com a data de abertura do CNPJ (`AAAA-MM-DD`). Os dois valores são gravados na empresa a cada comando, e omitir um deles o apaga:

```powershell
cargo run -p worker -- dev-compare --cnpj 12345678000199 --from 2027-01-01 --to 2027-01-31 --rules-on 2027-07-01 --rbt12 120000 --now
```

O resultado traz a recomendação, o `b2b_share` (s), o `break_even` (s*), os quatro cenários e a memória de cálculo em português. Com os fixtures, só a NFC-e de R$ 150 entra (a NF-e 55 foi cancelada), e a recomendação é o Simples puro: `144.00` contra `131.16` do híbrido. A confiança sai `Low`, por três motivos: `ShortPeriod` (um mês só), `MissingPurchases` (comércio sem nenhuma compra) e `MissingSales` (R$ 150 no mês dão R$ 1.800 no ano, longe dos R$ 84.000 esperados para um RBT12 de R$ 120.000).

**Empresa de serviços.** A pasta `fixtures/xml/services` tem as notas de março de 2027 de um prestador do Anexo III:

```powershell
Compress-Archive -Path fixtures\xml\services\*.xml -DestinationPath $env:TEMP\servicos.zip -Force
cargo run -p worker -- dev-import --cnpj 23456789000100 --annex III --name "Prestador Exemplo" --zip $env:TEMP\servicos.zip --now
cargo run -p worker -- dev-compare --cnpj 23456789000100 --from 2027-03-01 --to 2027-03-31 --rules-on 2027-07-01 --rbt12 120000 --now
```

A importação dá `total: 9`, `new_documents: 8`, `cancellations: 1` e `failed: 0`. A comparação usa R$ 12.000 de vendas: ficam fora a nota cancelada (R$ 5.000), a substituída (R$ 1.800) e a exportação (R$ 4.000), que gera um alerta. O resultado é `9677.10` no puro contra `9587.06` no híbrido, com recomendação do puro e ponto de equilíbrio em 88,39%. Hoje, 79,17% das vendas vão para empresas; com 10 pontos a mais, a recomendação mudaria.

Para marcar um cliente CNPJ como Simples, ou confirmar que ele é do regime regular:

```powershell
cargo run -p worker -- dev-classify --cnpj 12345678000199 --customer 98765432000155 --regime simples
```

Sem `--now`, o `dev-compare` só coloca o job `recalculation` na fila para o worker. Os cálculos guardados:

```powershell
docker compose exec postgres psql -U cfo -d cfo -c "select id, period_from, period_to, rules_version, rules_validated, result->>'recommendation' as recommendation, created_at from calculation order by created_at desc limit 5;"
```

Troque o `--rbt12` para ver outras faixas: com `500000`, a empresa cai na 3ª, com alíquota efetiva de 6,728%, e o resultado passa a `139.91` contra `128.03`. O `effective_rate` do resultado mostra a faixa, a alíquota e as fatias usadas. Acima de `3600000`, a comparação é recusada.

Com o documento assinado pelo contador em mãos, registre a validação. **Isso trava o conteúdo da versão**, então não use para testar:

```powershell
cargo run -p worker -- validate-rules --version 2027.1 --by "<nome e CRC do contador>" --on <data da assinatura, AAAA-MM-DD>
```

### 7. Configurar como o contador

Sem `--cnpj`, a escolha vale para o escritório inteiro. Com ele, só para aquela empresa. Toda mudança pede `--by` e `--reason`:

```powershell
cargo run -p worker -- dev-settings --hybrid-base excluding-icms-iss --minimum-annual-gain 1200 --by "Ana" --reason "padrao do escritorio"
cargo run -p worker -- dev-settings --cnpj 12345678000199 --sale-cfops "5102,6102" --by "Ana" --reason "so vende mercadoria"
```

Só com `--cnpj`, o comando mostra as escolhas da empresa, o resultado final com a origem de cada uma e o histórico:

```powershell
cargo run -p worker -- dev-settings --cnpj 12345678000199
```

Para voltar a herdar do escritório, use `--inherit`:

```powershell
cargo run -p worker -- dev-settings --cnpj 12345678000199 --inherit sale-cfops --by "Ana" --reason "volta ao padrao"
```

Repita o `dev-compare` depois de cada mudança para ver o efeito. Com `excluding-icms-iss`, o híbrido passa de `131.16` para `131.33`. Com `--minimum-sales-coverage-percent 0`, o motivo `MissingSales` some; a confiança continua `Low`, porque os fixtures não têm nenhuma compra válida. As outras opções aparecem com `cargo run -p worker -- dev-settings --help`.

Para marcar vendas com alíquota reduzida, informe o percentual das vendas em cada redução. O que faltar para 100% paga a alíquota cheia, e `none` desmarca tudo:

```powershell
cargo run -p worker -- dev-settings --cnpj 12345678000199 --reduced-sales "essential-items=100" --by "Ana" --reason "so vende medicamento"
cargo run -p worker -- dev-settings --cnpj 12345678000199 --reduced-sales "essential-items=40,zero-rated=10" --by "Ana" --reason "mercadinho"
```

Com os fixtures, o híbrido passa de `131.16` para `139.08` no primeiro caso e para `135.70` no segundo; o puro continua em `144.00`. Para deixar o saldo credor fora do resultado, use `--credit-balance ignore`. Os fixtures não têm crédito, então nada muda neles.

### 8. Registrar a decisão do contador

Depois de um `dev-compare`, registre o regime escolhido. A decisão usa o último cálculo da empresa; para usar outro, passe o `calculation_id` dele em `--calculation`:

```powershell
cargo run -p worker -- dev-decide --cnpj 12345678000199 --regime pure --by "Ana" --reason "so vende a consumidor final"
```

Com os fixtures, a decisão vale para o semestre de `2027-07-01` a `2027-12-31`, com os alertas `LowConfidence` e `RulesNotValidated`. Escolhendo `--regime hybrid`, aparece também `AgainstRecommendation`. Só com `--cnpj`, o comando lista todas as decisões, da mais nova para a mais antiga; `in_force` marca a que vale em cada semestre:

```powershell
cargo run -p worker -- dev-decide --cnpj 12345678000199
```

### 9. Gerar o relatório em PDF

O relatório tem duas páginas, ou três quando muitos alertas e critérios aparecem juntos: recomendação, decisão do contador, números, sensibilidade, confiança, premissas, critérios e regras usadas. Usa o último cálculo da empresa; para outro, passe `--calculation`:

```powershell
cargo run -p worker -- dev-report --cnpj 12345678000199 --out relatorio.pdf
Invoke-Item relatorio.pdf
```

O comando também mostra o link de download, que vale 24 horas. O PDF fica no storage em `reports/<empresa>/<cálculo>-d<decisão>-v<versão do template>.pdf`. O mesmo cálculo gera sempre o mesmo arquivo, e uma decisão nova gera outro. A decisão e o motivo aparecem no relatório, então escreva o motivo pensando em quem vai ler.

Cálculos feitos antes desta versão não têm todos os campos do relatório. Nesse caso, o comando pede para rodar a comparação de novo.

### 10. Outras tarefas na fila

O expurgo ainda falha de propósito com "not implemented yet", o que serve para ver as novas tentativas:

```powershell
docker compose exec postgres psql -U cfo -d cfo -c "insert into job (kind, payload) values ('purge', jsonb_build_object('test', true));"
docker compose exec postgres psql -U cfo -d cfo -c "update job set run_at = now() where status = 'queued';"
```

O `jsonb_build_object` evita aspas duplas, que o PowerShell remove ao repassar o comando para o Docker. O segundo comando antecipa a próxima tentativa, sem esperar o intervalo.

### 11. Parar

`Ctrl+C` no terminal do worker encerra depois da tarefa atual. Para desligar os serviços:

```powershell
docker compose down
```

## Fluxo de trabalho

| Branch | Uso |
| --- | --- |
| `main` | O que está em produção |
| `develop` | Integração do desenvolvimento |
| `feature/<task_number>_<funcionalidade_nome>` | Uma tarefa, criada a partir de `develop` |

O número da tarefa começa em 0, e o nome da funcionalidade usa `snake_case` em inglês, sem acentos. Exemplo: `feature/1_xml_import`.

Cada feature volta para `develop` por pull request, com o CI verde. A `develop` vai para a `main` quando uma versão é liberada.

## Documentação

- **Requisitos da Fase 1:** regras de negócio (RN-01 a RN-16), funcionalidades, caso de referência e cronograma.
- **Análise técnica da Fase 1:** arquitetura, modelo de dados, formatos de importação, segurança e plano de testes.

As regras de negócio citadas no código (`RN-xx`) seguem a numeração do documento de requisitos.

## Aviso

Os cálculos são uma ferramenta de apoio e não substituem a análise do contador responsável. As tabelas legais precisam ser validadas por um contador antes de qualquer uso real.
