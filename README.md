# your_own_cfo

Planejador de caixa e impostos para empresas do Simples Nacional, vendido por escritórios de contabilidade aos seus clientes.

A Fase 1 responde a duas perguntas a partir das notas fiscais da empresa:

1. **Simples puro ou híbrido?** Em 2027 a empresa do Simples passa a escolher, a cada semestre, se recolhe IBS e CBS dentro do DAS ou pelo regime regular. O comparador calcula o resultado nos dois regimes e o ponto de equilíbrio entre eles.
2. **Quanto posso gastar com segurança?** O saldo do banco, menos impostos a pagar, custos fixos, reserva e lucro separado.

## Estado atual

| Parte | Situação |
| --- | --- |
| `crates/engine`: alíquota efetiva do Simples e comparador puro × híbrido | Pronto e testado com o caso de referência |
| `crates/nfe-parser`: leitura de NF-e, NFC-e e cancelamentos | Pronto e testado com XMLs sintéticos; NFS-e nacional pendente |
| `crates/job-queue`: fila de tarefas no Postgres | Pronta, com implementação em memória para testes |
| `crates/db`: acesso ao banco com queries checadas na compilação | Escritórios, empresas, lotes de importação, notas, duplicatas e cancelamentos |
| `crates/storage`: arquivos no S3 (SeaweedFS local, Supabase Storage em produção) | Pronto |
| `bins/worker`: importação de ZIP de XMLs | Pronta; recálculo, relatório e expurgo ainda pendentes |
| Caixa seguro, API, telas | Ainda não iniciados |

## Estrutura

```text
crates/
  engine/       cálculos puros: sem banco, rede, disco ou relógio
  nfe-parser/   XML → documentos fiscais (quick-xml, em streaming)
  job-queue/    fila de tarefas na tabela `job` (FOR UPDATE SKIP LOCKED)
  db/           queries sqlx::query! (dados salvos em .sqlx/)
  storage/      BlobStore: put/get/delete e URL pré-assinada de upload
bins/
  worker/       consome a fila: import, recalculation, report, purge
migrations/     SQL aplicado em ordem pelo worker
fixtures/xml/   XMLs sintéticos para testes (nunca dados reais)
dev/seaweedfs/  credenciais de desenvolvimento e criação do bucket
```

A dependência entre crates segue um sentido só: `worker` → `db`, `storage`, `job-queue`, `nfe-parser` → `engine`. O `engine` não depende de nenhum outro crate do projeto.

O código (nomes, comentários, mensagens de erro e logs) é escrito em inglês. A documentação e os textos mostrados ao usuário final ficam em português. Veja o glossário no [CLAUDE.md](CLAUDE.md).

### Como a importação funciona

1. O ZIP vai para o storage em `uploads/<lote>.zip`, e um job `import` entra na fila com `{"import_batch_id": ...}`.
2. O worker abre o ZIP com limites contra arquivo malicioso: até 200 MB, 20 mil arquivos, 5 MB por arquivo, 2 GB descompactados e taxa de compressão suspeita (zip bomb). Arquivos do macOS (`__MACOSX/`, `._*`, `.DS_Store`) são pulados; PDFs e outros anexos contam como "ignorados".
3. Cada XML é lido, conferido com o CNPJ da empresa (entrada, saída ou de outra empresa) e guardado comprimido em `xml/<empresa>/<sha256>.xml.gz` até 31/12 do quinto ano seguinte à emissão.
4. Notas, duplicatas e cancelamentos vão para o banco. A chave é `(empresa, chave de acesso)`, então reimportar o mesmo ZIP não duplica nada, e um cancelamento que chega antes da nota é aplicado quando a nota chegar.
5. O lote guarda os contadores e até mil erros por arquivo, com o código estável de cada um. ZIP inválido encerra o lote como `failed` sem novas tentativas; falha de banco ou storage devolve o job para a fila.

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

As migrações agora são aplicadas pelo worker, não pelo Docker. Se o seu banco local foi criado antes desta mudança, recrie-o uma vez:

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

O resultado esperado com os fixtures é `total: 6`, `new_documents: 2`, `cancellations: 1`, `ignored: 0` e `failed: 3`. As três falhas são esperadas: `NOT_AUTHORIZED` (nota sem protocolo de autorização), `UNSUPPORTED_TYPE` (CT-e) e `NOT_IMPLEMENTED` (NFS-e nacional, ainda pendente). Rodar de novo dá `duplicated: 3` (as duas notas e o cancelamento) e nenhuma nota nova.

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

### 6. Outras tarefas na fila

Os outros tipos ainda falham de propósito com "not implemented yet", o que serve para ver as novas tentativas:

```powershell
docker compose exec postgres psql -U cfo -d cfo -c "insert into job (kind, payload) values ('recalculation', jsonb_build_object('company_id', 'test'));"
docker compose exec postgres psql -U cfo -d cfo -c "update job set run_at = now() where status = 'queued';"
```

O `jsonb_build_object` evita aspas duplas, que o PowerShell remove ao repassar o comando para o Docker. O segundo comando antecipa a próxima tentativa, sem esperar o intervalo.

### 7. Parar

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

- **Requisitos da Fase 1:** regras de negócio (RN-01 a RN-13), funcionalidades, caso de referência e cronograma.
- **Análise técnica da Fase 1:** arquitetura, modelo de dados, formatos de importação, segurança e plano de testes.

As regras de negócio citadas no código (`RN-xx`) seguem a numeração do documento de requisitos.

## Aviso

Os cálculos são uma ferramenta de apoio e não substituem a análise do contador responsável. As tabelas legais precisam ser validadas por um contador antes de qualquer uso real.
