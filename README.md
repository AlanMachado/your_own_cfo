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
| `bins/worker`: laço de execução das tarefas | Estrutura pronta; as tarefas ainda não têm implementação |
| Caixa seguro, API, telas | Ainda não iniciados |

## Estrutura

```text
crates/
  engine/       cálculos puros: sem banco, rede, disco ou relógio
  nfe-parser/   XML → documentos fiscais (quick-xml, em streaming)
  job-queue/    fila de tarefas na tabela `job` (FOR UPDATE SKIP LOCKED)
bins/
  worker/       consome a fila: import, recalculation, report, purge
migrations/     SQL aplicado em ordem
fixtures/xml/   XMLs sintéticos para testes (nunca dados reais)
```

A dependência entre crates segue um sentido só: `worker` → `job-queue`, `nfe-parser` → `engine`. O `engine` não depende de nenhum outro crate do projeto.

O código (nomes, comentários, mensagens de erro e logs) é escrito em inglês. A documentação e os textos mostrados ao usuário final ficam em português. Veja o glossário no [CLAUDE.md](CLAUDE.md).

## Como rodar no Windows (PowerShell)

Pré-requisitos: [Rust](https://rustup.rs) (o `rust-toolchain.toml` instala a versão 1.97.0), [Docker Desktop](https://www.docker.com/products/docker-desktop/) aberto com "Engine running" e Git.

### 1. Testes e verificações (os mesmos do CI)

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Só o caso de referência dos R$ 10 mil:

```powershell
cargo test -p engine --test reference_case
```

### 2. Postgres local

```powershell
docker compose up -d
docker compose exec postgres psql -U cfo -d cfo -c "\d job"
```

As migrações só rodam quando o volume do banco é criado. Depois de puxar uma migração nova ou alterada, recrie o banco:

```powershell
docker compose down -v
docker compose up -d
```

### 3. Worker (terminal 1)

```powershell
$env:DATABASE_URL = "postgres://cfo:cfo@localhost:5432/cfo"
$env:RUST_LOG = "info"
cargo run -p worker
```

Espere aparecer `worker started`. As variáveis valem só para essa janela.

### 4. Mandar uma tarefa para a fila (terminal 2)

```powershell
docker compose exec postgres psql -U cfo -d cfo -c "insert into job (kind, payload) values ('recalculation', jsonb_build_object('company_id', 'test'));"
```

O `jsonb_build_object` evita aspas duplas, que o PowerShell remove ao repassar o comando para o Docker.

Acompanhar o estado das tarefas:

```powershell
docker compose exec postgres psql -U cfo -d cfo -c "select id, kind, status, attempts, error, run_at from job;"
```

Antecipar a próxima tentativa, sem esperar o intervalo:

```powershell
docker compose exec postgres psql -U cfo -d cfo -c "update job set run_at = now() where status = 'queued';"
```

### 5. Parar

`Ctrl+C` no terminal do worker encerra depois da tarefa atual. Para desligar o Postgres:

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
