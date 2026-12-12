# Nuage DB

[Nuage DB](https://github.com/maxlestage/Nuage) is a database written in Rust, by the author of Facile. An application keeps its data in a folder of the project while you develop, and on a Nuage DB server in production, with the same code:

```rythme
app("Blog")
  |> nuage("data")          # the folder data/ while you develop; a server when NUAGE_URL says so
  |> models([posts])
```

Models, queries, relations, aggregates, pages, transactions, `resource`, `db.sql`, migrations and the key-value store work on it as on the other databases (see [ORM](/en/docs/orm)). An application gets this line from its first model (`facile add model`), or from `facile new --full`; its tests (`facile test`) never open the folder: each one runs on an empty database in memory.

## Why Nuage DB

- **Nothing to install while you develop**: the engine is inside `facile`. The folder is made at the first start.
- **It looks after itself**: each change is written to a log and synced to disk before it is answered, the database is recovered when it starts after a crash, pages and log carry checksums.
- **On disk, not limited by memory**: tables and indexes live in one file with a bounded cache; a row found by its id or by an indexed field is read alone.
- **A server for production**, one program configured by variables: backups to a folder or to S3-compatible storage (restored on their own on an empty disk, which makes Heroku work), a console (`/admin`), a live dashboard (`/app`), **branches** made in an instant for previews, and a **key-value store** next to each database.

## Development and production

The environment decides where the data goes:

| Environment | Database | The startup line ends with |
|---|---|---|
| nothing | the folder of `nuage(app "data")`, in the application's folder | `nuage, local (data)` |
| `NUAGE_URL=https://my-nuage.example.com` and `NUAGE_TOKEN=...` | a Nuage DB server | `nuage (https://my-nuage.example.com)` |
| `NUAGE_URL=other-folder` | that folder | `nuage, local (other-folder)` |
| `DATABASE_URL=...` and no `NUAGE_URL` | that database: PostgreSQL, SQLite... | `postgres`, `sqlite`... |

`NUAGE_URL` wins over `DATABASE_URL`, which wins over the folder of `nuage(app ...)` (and over `database(app ...)`). `NUAGE_URL` works without `nuage(app ...)` too: any application runs on Nuage DB by setting it. A `.env` file next to `app.ry` may hold `NUAGE_URL` and `NUAGE_TOKEN` (never commit it).

If the server cannot be reached or refuses the token, the application does not start, and says why. The token is never part of the address (an address with one is refused), and no message shows it.

### The folder

`nuage(app "data")` (or `nuage(app)`: `data` is the default) keeps the database in `data/`: a page file, `nuage.db`, and its log, `wal/`. Add `/data` to `.gitignore` (and to `.dockerignore` if you have one).

It is the engine a Nuage DB server runs, in the process of your application: the workers share it, each with its own transactions. The folder belongs to **one process at a time**: `facile db:migrate` or a second server on a folder a running server holds is refused, with a message that says so. With Docker, mount the folder as a volume (`-v blog-data:/app/data`); on a host whose disk is emptied at each start (Heroku), use a server.

`NUAGE_ENCRYPTION_KEY` (64 hexadecimal digits, the base64 of 32 bytes, or a passphrase) encrypts the folder, as a server encrypts its own. The folder mode needs the feature `nuage` of `facile`, which is on unless you turned the default features off; a server is reached without it.

## Run a server on your machine

The server is the `nuage` program of the [Nuage repository](https://github.com/maxlestage/Nuage):

```sh
cargo install --locked --git https://github.com/maxlestage/Nuage nuage
NUAGE_TOKEN=dev-token NUAGE_ENCRYPTION_KEY=$(openssl rand -hex 32) NUAGE_ADMIN_PASSWORD=dev-password nuage
# nuage: listening on 0.0.0.0:8080
```

Then, in your project:

```sh
NUAGE_URL=http://localhost:8080 NUAGE_TOKEN=dev-token facile dev
# Facile · Blog · http://localhost:3000 · 8 workers · development · nuage (http://localhost:8080)
```

The console is at `http://localhost:8080/admin`, the dashboard at `/app`. Deploying the server (Heroku, Docker, a machine of yours), its backups and its settings are in the [Nuage repository](https://github.com/maxlestage/Nuage); keep its `NUAGE_ENCRYPTION_KEY`, without which its data cannot be read.

## Connect your application

Each application has its own application on the server: a database of its own, opened by its own token. One command makes it, in the project's folder:

```sh
export NUAGE_URL=https://my-nuage.example.com NUAGE_ADMIN_TOKEN=...   # the server, and its management token
facile nuage create               # named after the folder; or: facile nuage create shop "The shop"
# ✓ application `my-app` created on https://my-nuage.example.com, with its own database
#   .env: NUAGE_URL and NUAGE_TOKEN written: `facile dev` runs on it
#   production: set the same two variables on your host, e.g. on Heroku:
#   heroku config:set NUAGE_URL=https://my-nuage.example.com NUAGE_TOKEN=nuage_...
```

`NUAGE_ADMIN_TOKEN` is the server's (its settings): it opens every application of the server, so it is read from the environment of your terminal only, never from `.env`. `facile nuage create --print` shows the two lines instead of writing them, and `facile nuage list` lists the applications of the server. `.env` is added to `.gitignore` when it is not there.

In production, set the two variables on the host of your application:

| Variable | Value |
|---|---|
| `NUAGE_URL` | `https://my-nuage.example.com` |
| `NUAGE_TOKEN` | the token `facile nuage create` gave (or the server's `NUAGE_TOKEN`, for its first application) |

The application starts, checks the token, makes the tables of its models and runs its migrations. Each worker keeps one connection to the server open, over TLS for an `https://` address. A connection the server closed meanwhile is seen before the next request is written, and that request goes on a new one. When a connection ends after a request left and before its answer, a request that only reads (a `SELECT`, a `kv.get`) is sent again, once; a write is never sent twice: it stops on an error that says the server may or may not have applied it, since nothing tells which.

## Branches for previews

A branch is a copy of the database made in an instant, whatever its size: it shares every page of its parent and stores only its own changes. Set `NUAGE_BRANCH` next to `NUAGE_URL` on a preview application (a Heroku review app, a staging server):

```text
NUAGE_URL=https://my-nuage.example.com
NUAGE_TOKEN=...
NUAGE_BRANCH=preview-42
```

At startup, Facile makes the branch from the main database if it does not exist yet, then runs every query on it: the preview works on real data and cannot touch production's. Later changes of the main database do not reach the branch. The folder has no branches.

Reset or delete a branch in the server's console, or from the application:

```rythme
db.reset_branch("preview-42")      # Ok(true): it holds again what its parent holds; Ok(false): no such branch
db.delete_branch("preview-42")     # Ok(true): deleted
```

Both give `Err(message)` on a database that has no branches (anything but a Nuage DB server), and the application does not delete the branch it runs on, nor `main`.

**Tests on real data.** `facile test` runs on an empty database in memory: fast, and right for most tests. `facile test --nuage` runs each test on **a branch of its own** of the server named by `NUAGE_URL` (with `NUAGE_TOKEN`): a copy of what the main database holds, made in an instant, deleted when the test ends. What a test writes never reaches the main database, nor the next test.

```sh
NUAGE_URL=https://my-nuage.example.com NUAGE_TOKEN=... facile test --nuage
```

## Transactions

A statement outside `db.transaction` takes its turn and is on disk when it answers. A transaction reads the database as it was when it started, plus what it wrote; when it ends, everything it wrote is kept at once, unless another transaction or statement changed a table it used meanwhile. That is a conflict: nothing is kept and `db.transaction` runs the function again, as on the other databases (five times in all, see [ORM](/en/docs/orm#transactions)). So two requests never block each other, and a function given to `db.transaction` may run more than once.

A transaction inside another one is undone alone, as a savepoint is; Nuage DB does it by starting the outer transaction afresh and running its earlier statements again, which costs their time once more when (and only when) an inner transaction fails.

On a server, a transaction left without a statement for 30 seconds is given up by the server, and an application has 64 open at most: keep a slow call to another service out of `db.transaction`.

## The key-value store

`kv.get`, `kv.set`, `kv.incr`... (see [ORM](/en/docs/orm#the-key-value-store)) use the application's store on the Nuage DB server: every instance of your application shares it, so a lock or a rate limit holds across all of them. It is in the server's memory, or in the application's database with the server's `NUAGE_KV_STORAGE=database`. With the folder, the keys are in a table of the folder, `facile_kv`.

## SQL

`db.sql` works on Nuage DB, with `?` parameters:

```rythme
db.sql("SELECT status, COUNT(*) AS n FROM tasks WHERE priority >= ? GROUP BY status", [3])
```

Its SQL covers what applications write by hand: `SELECT` with joins (`JOIN`, `LEFT JOIN`), `GROUP BY`, `HAVING`, subqueries, `UNION`, the usual functions and aggregates; `INSERT` (with `ON CONFLICT`, `RETURNING`), `UPDATE`, `DELETE`; `CREATE TABLE`, `CREATE INDEX`, `ALTER TABLE ... ADD COLUMN`, `DROP TABLE`. Not there: `RIGHT` and `FULL` joins, `WITH`, window functions, views, renaming or dropping a column (make a new table with `CREATE TABLE ... AS SELECT`).

On a server, inside `db.transaction`, the names of the columns of a `SELECT` are asked apart, the first time each statement runs.

## Limits

- **One writer at a time**: writes are applied one after another, reads run together; one server (or one process on the folder) per database.
- **The folder is for one machine**: no branches, no console, no backups to S3 (the engine checkpoints and recovers by itself). Copy the folder, with the server stopped, to save it.
- **Joins, `GROUP BY` and aggregates** other than `COUNT(*)` read the rows they combine into memory, after the filters of each table.

## Moving an existing application

Without `NUAGE_URL` and without `nuage(app ...)`, nothing changes: the database comes from `DATABASE_URL`, and is in memory without it. To move to Nuage DB, add `|> nuage("data")` to the application, `/data` to `.gitignore`, and set `NUAGE_URL` and `NUAGE_TOKEN` in production. To copy existing rows, open the old database next to the new one in a [seed](/en/docs/orm#seeds), read there and insert here (see [Another database](/en/docs/orm#another-database)):

```rythme
fn copy()
  old = db.open(env("OLD_DATABASE_URL"))
  db.insert_all(tasks db.on(old fn() = db.all(tasks)))
end
```

A row inserted this way gets a new `id` when ids are numbers the database makes; with `{id: :text}` or `{id: :uuid}`, rows keep theirs.
