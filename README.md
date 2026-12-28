# BusinessOS

Business operating system for a product company in India: catalogue, stock with batches and expiry, purchasing,
multi-channel sales, GST invoicing, accounting, field force, offline POS and marketing.

What works today and what does not: [docs/DEVELOPMENT_STATUS.md](docs/DEVELOPMENT_STATUS.md).

## Run from source
Needs Rust (stable), Node 22 with pnpm, [uv](https://docs.astral.sh/uv/) and PostgreSQL 16. Create the database once:

```bash
sudo -u postgres psql -c "CREATE ROLE businessos LOGIN CREATEDB PASSWORD 'businessos'" -c "CREATE DATABASE businessos OWNER businessos"
```

Then start the API (8080), marketing service (8090) and web app (5173):

```bash
infrastructure/scripts/dev.sh
```

## Test

```bash
cargo test --workspace
```

```bash
pnpm lint && pnpm test && pnpm build
```

```bash
cd backend/python-services && uv run pytest -q
```

Tests create and drop their own databases, using `DATABASE_URL`.

## Documents
| | |
|---|---|
| [ARCHITECTURE](docs/ARCHITECTURE.md), [DATABASE_DESIGN](docs/DATABASE_DESIGN.md), [DECISIONS](docs/DECISIONS.md) | How it is built and why |
| [API contract](docs/contracts/README.md), [workflows and posting rules](docs/contracts/WORKFLOWS.md), [marketing](docs/contracts/MARKETING.md) | Behaviour other code relies on |
| [DEPLOYMENT](docs/DEPLOYMENT.md) | Installing, backing up, restoring, upgrading |
| [PROJECT_MASTER_PLAN](docs/PROJECT_MASTER_PLAN.md), [AGENT_TASK_BOARD](docs/AGENT_TASK_BOARD.md), [INTEGRATION_REPORT](docs/INTEGRATION_REPORT.md) | Plan, tasks, verification evidence |
