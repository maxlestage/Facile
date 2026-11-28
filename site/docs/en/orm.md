# ORM and databases

Facile's ORM describes data with **models**, looks for it with **queries** that are values, and reads or writes it with `db`. The same code runs on every database below, chosen by a URL.

| URL | Database | In `facile` |
|---|---|---|
| `memory://` (the default) | in memory, shared by the workers, emptied when the server stops | always |
| `memory://data/app.facile` | in memory, kept in a file and read back at startup | always |
| `sqlite://app.db` | SQLite, in a file: nothing to install | yes |
| `postgres://user:pass@host/db` | PostgreSQL, over TLS (Heroku Postgres, Supabase...) | yes |
| `mysql://user:pass@host/db`, `mariadb://...` | MySQL and MariaDB | yes |
| `redis://host:6379`, `rediss://...` | Redis | yes |
| `mongodb://host/db`, `mongodb+srv://...` | MongoDB | with the feature `mongodb` |

The URL comes from the `DATABASE_URL` variable, or from `database(app "sqlite://app.db")`. If the URL is wrong or the server cannot be reached, the application does not start, and says why. See [Choosing the database](#choosing-the-database) for which one to take, and what each one needs.

## Models

```rythme
projects = model("projects" {
  name: field(:text {required: true unique: true max: 80})
  tasks: has_many("tasks" :project)
})

tasks = model("tasks" {
  title: field(:text {required: true min: 2 max: 120})
  done: field(:bool {default: false})
  priority: field(:int {default: 1 min: 1 max: 5})
  due: :date
  tags: :json
  email: field(:text {email: true})
  status: field(:text {one_of: ["open" "closed"] default: "open"})
  project: belongs_to("projects")
})

app("Projects") |> models([projects tasks])
```

Each table has an `id` (an integer made by the database) and, unless `model(... {timestamps: false})`, `created_at` and `updated_at`.

| Kind | Rythme value |
|---|---|
| `:text`, `:int`, `:float`, `:bool` | Text, Int, Float, Bool |
| `:date` | a text `2026-10-19` |
| `:datetime` | a text `2026-10-19T08:30:00Z` |
| `:json` | any value (list, record...) |

The rules of `field`: `required`, `unique`, `default`, `min` and `max` (the value of a number, the length of a text), `email`, `one_of`, `index`. An empty field reads as `None`.

**Tables make themselves**: at startup, `facile` creates the tables of the models given to `models(...)` and adds the columns they lack. Table and field names are checked (lowercase, digits, `_`): they cannot carry SQL injection, and every value is sent as a parameter.

## Queries

A model is also the query of all its rows. Each function returns a new one:

```rythme
urgent = tasks
  |> where(:done false)                         # equal
  |> where(:priority ">=" 4)                   # =, !=, <, <=, >, >=
  |> where(:title :contains "milk")            # :contains, :starts_with, :ends_with (case ignored)
  |> where(:status :in ["open"])               # :in, :not_in
  |> where(:due None)                           # IS NULL
  |> order_by(:due)                              # :asc by default, or :desc
  |> order_by(:priority :desc)
  |> limit(20)
  |> offset(40)

either = tasks |> where_any([[:priority 5] [:done true]])           # one or the other
found = tasks |> search([:title :email] "ada")                       # a text in one of the fields
light = tasks |> pick([:id :title])                                   # only these fields
```

### Conditions

`where(query field value)` keeps the rows where the field has the value; `where(query field operator value)` compares it. Several `where` must all hold.

| Condition | Write |
|---|---|
| equal, different | `where(q :done false)`, `where(q :status "!=" "closed")` (also `:eq`, `:ne`) |
| comparisons | `"<"`, `"<="`, `">"`, `">="` (also `:lt`, `:le`, `:gt`, `:ge`): `where(q :priority ">=" 3)` |
| between two values, both included | `where(q :price :between [10 20])` |
| in a list, not in a list | `where(q :status :in ["open" "late"])`, `:not_in` |
| empty, not empty | `where(q :due None)` or `:is_null`; `where(q :due "!=" None)` or `:not_null` |
| a text inside, at the start, at the end (case ignored) | `:contains`, `:starts_with`, `:ends_with` |
| a pattern | `where(q :title :like "Inv_ice %")`: `%` is any text, `_` one character; `:ilike` ignores the case |
| one of several conditions | `where_any(q [[:priority 5] [:done true]])` |
| the opposite of a condition | `where_not(q :status "closed")`, `where_not(q :price :between [10 20])` |

In a pattern, write `\%` and `\_` for the characters themselves (in a Rythme text, where `\` is written twice: `"100\\%"`). `:contains`, `:starts_with` and `:ends_with` take their text as it is: a `%` in it is a `%`.

Conditions combine. In `where_any`, a condition can be a list of conditions that must all hold, or `[:not condition]`:

```rythme
# (priority above 2 and in this project) or done
tasks |> where_any([[[:priority ">" 2] [:project_id 7]] [:done true]])

# not late, or without a due date
tasks |> where_any([[:not [:due "<" "2026-11-01"]] [:due :is_null]])

# not (open and urgent)
tasks |> where_not([[:status "open"] [:priority 5]])
```

An empty field is neither equal to a value nor different from it, as in SQL: `where(q :weight "!=" 1.5)` and `where_not(q :weight 1.5)` do not keep the rows without a weight. Add them with `where_any(q [[:weight "!=" 1.5] [:weight :is_null]])`.

## Reading

```rythme
db.all(q)                   # the list of records
db.first(q)                 # Some(record) or None
db.find(tasks 42)          # Some(record) or None
db.count(q)                 # an Int
db.exists(q)                # a Bool
db.sum(q :priority)        # Some(n), or None without rows; also db.avg, db.min, db.max
db.count_by(q :status)     # a Dict: value -> number of rows
db.paginate(q 2 20)       # {items, page, per_page, total, pages}
```

## Relations

```rythme
with_project = tasks |> include(:project) |> db.all      # each task has its `project` field: Some(...) or None
with_tasks = projects |> include(:tasks) |> db.all       # each project has the list of its tasks
```

`belongs_to("projects")` stores `project_id`; `has_many("tasks" :project)` reads the tasks whose `project_id` is the project's id. `include` makes **one more query**, not one per row.

## Writing

```rythme
match db.insert(tasks {title: "Milk" project: home})
  Ok(task) -> json(task 201)                            # with its id and its dates
  Err(e) -> json(e e.status)                            # {status: 422, error, fields: {title: "..."}}
end

db.insert_all(tasks [{title: "A"} {title: "B"}])       # all or none
db.update(tasks 42 {done: true})                       # Ok(record), Err(:not_found), Err({status: 422...})
db.save(tasks task)                                     # inserts without an id, updates with one
db.update_where(tasks |> where(:done true) {status: "closed"})   # Ok(number)
db.delete(tasks 42)                                     # true if it existed
db.delete_where(tasks |> where(:status "closed"))       # the number of rows
db.validate(tasks {title: "x"})                         # checks without writing
```

Every write is checked by the rules of the fields: a record they refuse gives `Err({status: 422 ...})`, an unknown field too; a `unique` value another row already has gives `Err({status: 409 ...})`, with the field in `fields` all the same.

## Transactions

```rythme
fn transfer(req) = db.transaction do
  db.update(accounts 1 {balance: 50})?
  db.update(accounts 2 {balance: 150})?
  Ok("done")
end
```

Everything the function writes is kept, unless it returns `Err(...)` or stops on an error: then **nothing** is kept. A transaction inside another becomes a savepoint.

**Retried on conflicts.** When two transactions get in each other's way, the database stops one of them: a deadlock (PostgreSQL, MySQL), a serialization failure (PostgreSQL), a database another connection wrote to meanwhile (SQLite), tables another client changed while the transaction ran (Redis). `db.transaction` then undoes everything and runs the function again, up to five times in all, with a short wait in between. So the function may run more than once: keep in it what belongs to the transaction (reads and writes of the database), not what must happen once (sending an e-mail). After five conflicts in a row, the request stops on an error and nothing is written.

## SQL written by hand

```rythme
db.sql("SELECT status, COUNT(*) AS n FROM tasks WHERE priority >= ? AND done = ? GROUP BY status" [3 false])
# Ok([{status: "open", n: 4}, ...]) or Err(message)
```

The `?` are parameters (Facile writes them `$1`, `$2`... for PostgreSQL). `db.sql` is for the SQL databases (SQLite, PostgreSQL, MySQL); with the others it gives `Err(message)`. Put a comma between the text and the list: a list right after a text would take a character out of it.

## A REST API in one line

```rythme
app("API") |> resource("/api/tasks" tasks)
```

| Request | Effect |
|---|---|
| `GET /api/tasks` | the list; `?done=false` filters, `?q=milk` searches, `?order=-id` sorts, `?limit=10&offset=20`, or `?page=2&per_page=10`; the number of rows before `limit` and `offset` is in the `X-Total-Count` header |
| `POST /api/tasks` | creates (JSON or form): `201` and the row |
| `GET /api/tasks/:id` | one row |
| `PUT /api/tasks/:id` | replaces every field |
| `PATCH /api/tasks/:id` | changes the fields given |
| `DELETE /api/tasks/:id` | `204` |

| When | Status | Body |
|---|---|---|
| the body is not a JSON object (nor a form) | `400` | `{"error": "the body must be a JSON object"}` |
| no row has this `id` | `404` | `{"error": "not found"}` |
| a `unique` value is already taken | `409` | `{"status": 409, "error": "email is already taken", "fields": {"email": "is already taken"}}` |
| the rules of the fields refuse the row | `422` | `{"status": 422, "error": "...", "fields": {"title": "is required"}}` |
| the method has no action (`resource(app path model [:list :show])`) | `405` | with the `Allow` header |

`resource(app path model [:list :show])` keeps only some actions. The middlewares of the application apply to these routes too; to guard an API, mount it: `mount(app "/api" api)` with `middleware(api mw.bearer(token))`.

## Choosing the database

| Take | When |
|---|---|
| `memory://` | you develop or test: nothing to install, emptied at each start |
| `memory://data/app.facile` | a small application on one machine with a disk: the speed of memory, and the data kept |
| `sqlite://app.db` | one machine with a disk, more data than fits comfortably in memory, SQL by hand |
| `postgres://...` | production, several machines, a managed database (the default choice) |
| `mysql://...`, `mariadb://...` | your host or your company runs MySQL or MariaDB |
| `redis://...` | sessions, caches, queues, tables of a modest size that must be fast |
| `mongodb://...` | your data already lives in MongoDB |

Every feature of this page works on each of them: models, added columns, validation, `unique`, relations, aggregates, pages, transactions with savepoints, `resource`. `db.sql` needs an SQL database.

### The in-memory database kept in a file

`DATABASE_URL=memory://data/app.facile` keeps everything in memory, shared by the workers like `memory://`, and also writes every change to the file, which is read back when the server starts again. The path starts from the application's folder; the file and its folder are made when they are missing.

The file is text, one change per line, each with a checksum. A change is added at the end, in one write, when it is kept (at the end of its transaction): it survives a crash of the server. A line cut short by a crash is recognised by its checksum and dropped at the next start (a copy of the file is kept next to it, with `.damaged`). From time to time, and at each start, the file is written whole again, shorter: to a file next to it, which then takes its place at once, so the file is never half written.

It needs a disk that stays (not Heroku's), and one server process: two processes must not open the same file.

### MySQL and MariaDB

`mysql://user:password@host:3306/database` (or `mariadb://`, the same thing). Add `?sslmode=require` for TLS (`verify_ca` or `verify_identity` to check the certificate as well).

Tables are made in `utf8mb4` with the collation `utf8mb4_bin`: texts are compared and sorted as in the other databases (`"a"` differs from `"A"`). MySQL cannot index a text of any length: a `:text` field that is `unique` or `index` is a `VARCHAR` of its `max` (255 without one), so give `max` to the long ones; the other texts have no limit.

### Redis

`redis://host:6379`, `redis://:password@host:6379/0`, `rediss://...` for TLS (add `#insecure` when the certificate is the server's own, as on Heroku). Each row is a JSON object in a hash, readable by other programs (`HGET facile:{tasks}:rows 1`); `?prefix=shop` puts another word than `facile` in front of the keys, so that several applications share one server.

A row asked for by its id is read alone. Any other query reads the rows of its table and is run on them by Facile, like `memory://`: right for thousands of rows, not for millions. Each write is one script that Redis runs alone; a transaction is sent whole at its end, and refused (then run again) when another client changed its tables meanwhile.

### MongoDB

The driver of MongoDB brings a large tree of crates, so it is not in the `facile` you install by default:

```sh
cargo install --git https://github.com/maxlestage/Facile facile --locked --features mongodb
```

Without it, a `mongodb://` URL stops the application at startup with this very command. Each model is a collection, each row a document whose `_id` is the row's `id`; an empty field is left out of the document, and a `:json` field is the value itself. Filters, sorting, `limit` and `offset` run in MongoDB. On a replica set (MongoDB Atlas), `db.transaction` is a transaction of MongoDB; on a single server, which has none, what the function wrote is undone write by write when it fails.
