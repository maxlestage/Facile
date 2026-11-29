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
| `nuage(app "data")`, `NUAGE_URL=https://...` | [Nuage DB](/en/docs/nuage): a folder of the project, or a Nuage DB server | yes |

The URL comes from the `DATABASE_URL` variable, or from `database(app "sqlite://app.db")`; `NUAGE_URL` (a Nuage DB server, or a folder) wins over both. If the URL is wrong or the server cannot be reached, the application does not start, and says why. See [Choosing the database](#choosing-the-database) for which one to take, and what each one needs.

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

Each table has an `id` (an integer made by the database) and, unless `model(... {timestamps: false})`, `created_at` and `updated_at`. The `id` can be of another kind: see [Ids that are not numbers](#ids-that-are-not-numbers).

| Kind | Rythme value |
|---|---|
| `:text`, `:int`, `:float`, `:bool` | Text, Int, Float, Bool |
| `:date` | a text `2026-10-19` |
| `:datetime` | a text `2026-10-19T08:30:00Z` |
| `:time` | a text `08:30:00` (`"08:30"` is accepted, and kept with its seconds) |
| `:json` | any value (list, record...) |
| `:uuid` | a text `550e8400-e29b-41d4-a716-446655440000`, in lowercase; **made for a new row that gives none** |
| `:binary` | bytes, as a Base64 text (`"aGVsbG8="`), in records and in JSON; a list of bytes (`bytes("hello")`, `req.bytes()`) and a file of `req.multipart()` are accepted when writing; `binary(row.image "image/png")` sends them back |

A `:uuid` field you do not give gets a new one (version 4, random): a token, a public identifier. Given as `None`, an optional one stays empty and a `required` one is made; `field(:uuid {default: None})` never makes one. `min` and `max` on a `:binary` field count its bytes. The three are kept as texts by every database, and compared as they are kept: a UUID whatever its case, a time with or without its seconds.

The rules of `field`: `required`, `unique`, `default`, `min` and `max` (the value of a number, the length of a text), `email`, `one_of`, `index`, and `fulltext` for a text [searched by words](#searching-words). An empty field reads as `None`.

**Several fields together.** `unique` and `index` on a field are about that field alone. The options of the model take groups of fields: no two rows may have the same values for all the fields of a `unique` group, while each field alone may repeat; an `index` group is one index over its fields, for the queries that filter on them together.

```rythme
memberships = model("memberships" {
  user: belongs_to("users")
  team: belongs_to("teams")
  role: field(:text {default: "member"})
} {unique: [[:user :team]] index: [[:team :role]]})
```

A second row with the same user and team gets `Err({status: 409 ... fields: {user_id: "is already taken" team_id: "is already taken"}})`, on every database (a unique index where the database has them: SQLite, PostgreSQL, MySQL, Nuage DB, MongoDB; kept by Facile on the others). A group is a list of fields, named by themselves or by their relation (`:user` for `user_id`); a row where one of them is empty is never taken. `db.update_where` does not change a field of a `unique` group: change those rows one by one with `db.update`.

### Ids that are not numbers

```rythme
countries = model("countries" {name: field(:text {required: true})} {id: :text})    # an id you give: "fr"
orders = model("orders" {total: :float country: belongs_to("countries")} {id: :uuid})   # an id Facile makes
```

| `id` | A new row | In the database |
|---|---|---|
| `:int` (the default) | gets the next number, from the database | an integer primary key |
| `:uuid` | gets a new UUID (version 4), unless it gives one | a text primary key of 36 characters |
| `:text` | gives its id (`{id: "fr" name: "France"}`): 255 characters at most, on one line; without one, `422` on `id` | a text primary key |

Everything that takes an id takes these: `db.find(countries "fr")`, `db.update`, `db.delete`, `db.save`, `db.upsert` (which inserts the row when no row has the id), `where(:id :in [...])`, `include` both ways, `resource` (`GET /api/countries/fr`, with the id written as paths write it), and the admin panel. A `belongs_to` to such a model keeps ids of its kind (`country_id` is a text above). An id another row has is refused like a `unique` value (`409`, on `id`); an id never changes once the row is written. Without `order_by`, rows come by their id: as texts, byte by byte.

The kind of `id` is chosen when the table is made: changing it for a table that has rows is a migration of your own.

**Another column name.** `field(:text {column: "e_mail"})` keeps the field in the column `e_mail`: for a table that exists already, or a field you rename without moving its data. Records, queries, `resource` and the admin panel use the name of the field; only `db.sql` and migrations in SQL see the column.

**Tables make themselves**: at startup, `facile` creates the tables of the models given to `models(...)` and adds the columns they lack. Table and field names are checked (lowercase, digits, `_`): they cannot carry SQL injection, and every value is sent as a parameter.

A new field must be one the rows that exist can do without: optional, or with a `default`. A new field that is `required` and has no `default`, on a table that has rows, **stops the start** before anything changes:

```text
cannot add the field `tasks.slug`: existing rows would have no value for it: give it a `default`, leave it optional (without `required: true`), or fill it in a migration that has the model as a step
```

The migration is the way to add such a field: it adds the column, fills it, and the start goes on (see [Migrations](#migrations): `migration(3 "fill_slug" [tasks fn() = ...])`). An empty table takes any field. On Redis and MongoDB, where a table has no list of columns, Facile remembers the fields each table was given (in `facile_columns`), from the first start with this version.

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

Rows come in the same order from every database: by their `id` without `order_by`; with it, an empty field before the others and texts byte by byte (`"Zoe"` before `"adam"`, `"é"` after `"z"`). Rows with the same value have no order of their own: add `order_by(:id)` after the others to give them one. The comparisons that ignore the case (`:contains`, `:starts_with`, `:ends_with`, `:ilike`, `search`) ignore it for accented letters too (`É` and `é`).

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
| every word of a search, as whole words | `where(q :title :matches "rust orm")` (see [Searching words](#searching-words)) |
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

### Searching words

`:contains` looks for a text anywhere, inside a word too. `:matches` looks for **words**: the rows whose text holds every word of the search, each as a whole word, whatever the case and the order.

```rythme
posts |> where(:title :matches "rust orm") |> db.all    # "An ORM for Rust!", not "Rusty nails"
```

A word is a run of letters and digits (`l'été` is `l` and `été`, `rust-orm_2` is `rust`, `orm` and `2`); a search without any word finds nothing, and an empty field never matches. The rule is the same on every database, and `:matches` goes with the other conditions, in `where_not` and in `where_any`, with `limit`, `db.count`, the aggregates and the writes. `search` and `:contains` are unchanged.

`memory://` and Redis tell the words themselves. The other databases are asked for the rows that contain each word, and Facile tells the whole words from those rows: a search is as fast as a `:contains` of its words. `field(:text {fulltext: true})` prepares the field for it where the database can:

| Database | `fulltext: true` |
|---|---|
| PostgreSQL | an index of the trigrams of the text (the extension `pg_trgm`, made when the server allows it): the rows are found without reading the table, for `:matches` and for `:contains` |
| the others | accepted, and nothing more to do: the rows are read as for `:contains` |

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

### Many to many

Posts have many tags and tags have many posts: a third model links them, with a `belongs_to` to each, and `has_many(... {through: ...})` reads across it.

```rythme
posts = model("posts" {title: :text tags: has_many("tags" {through: "post_tags"})})
tags = model("tags" {name: :text posts: has_many("posts" {through: "post_tags"})})
post_tags = model("post_tags" {
  post: belongs_to("posts" {on_delete: :cascade})
  tag: belongs_to("tags" {on_delete: :cascade})
} {unique: [[:post :tag]] timestamps: false})

posts |> include(:tags) |> db.all                 # each post has the list of its tags
db.insert(post_tags {post: hello tag: news})       # a link is a row: inserted, deleted, counted like any other
```

`include` makes **two more queries** (the links, then the rows they name), however many rows it starts from; the rows of a relation come in the order of their links. The fields of the table between are found by what they refer to; name them when it refers twice to the same table: `has_many("users" {through: "follows" from: :follower to: :followed})`. With `on_delete: :cascade` on both, deleting a post or a tag deletes its links and nothing else.

### References stay true

A `belongs_to` is a foreign key that Facile keeps itself, the same way on every database: the row it names must exist, and deleting that row does what `on_delete` says to the rows that belong to it.

```rythme
tasks = model("tasks" {
  title: :text
  project: belongs_to("projects")                            # :restrict, the default
  list: belongs_to("lists" {on_delete: :cascade})
  owner: belongs_to("users" {on_delete: :set_null})
})
```

| `on_delete` | Deleting the row referred to |
|---|---|
| `:restrict` (the default) | is refused while rows belong to it |
| `:cascade` | deletes the rows that belong to it too (and what belongs to them, by their own rules) |
| `:set_null` | keeps them, with an empty reference (not with `required: true`: said when the model is written) |
| `:ignore` | checks nothing, neither here nor when a row is written: the reference may name a row that does not exist |

| When | What you get |
|---|---|
| a row is written with a reference to a row that does not exist | `Err({status: 409 error: "..." fields: {project_id: "refers to no row of `projects`"}})` from `db.insert`, `db.update`, `db.save`, `db.update_where`; `409` from `resource` |
| a row others belong to is deleted (`:restrict`) | `Err({status: 409 error: "..."})` instead of `true` from `db.delete`, instead of the number from `db.delete_where`; `409` from `resource`; nothing is deleted |

The check and the write, or the delete and what goes with it, run in one transaction (a savepoint inside yours): undone together. The rules apply between the models of the application (those given to `models`, `resource` and `admin_panel`), and to a reference whose table has a model; rows written before, or by `db.sql`, are not looked at.

> Up to version 0.2.0 a `belongs_to` checked nothing. An application that relied on it (rows that refer to rows deleted since, parents deleted before their children) keeps loading, and now gets the `409` above: give those references `{on_delete: :ignore}` to keep the old behaviour, or `:cascade` or `:set_null` to say what a delete does.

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

**Insert or change: `db.upsert`.** The row that is already there gets the fields given (the others keep their values); without one, the record is inserted. The row is found by the record's `id`, or by what `on` names: a `unique` field, or fields that are unique together.

```rythme
db.upsert(pages {slug: "home" title: "Welcome"} {on: :slug})           # Ok(record), Err({status: 422 ...})
db.upsert(memberships {user: ada team: red role: "lead"} {on: [:user :team]})
db.upsert(countries {id: "fr" name: "France"})                         # on the id (a model with `{id: :text}`)
```

The check and the write run in one transaction. Naming a field that is not unique in `on` stops the request, with what to write. An integer `id` is made by the database: `db.upsert(tasks {id: 99 ...})` changes the row 99 or gives `Err(:not_found)`; without an `id` it inserts.

**Numbers added by the database: `db.increment`, `db.decrement`.** In the changes of `db.update` and `db.update_where`, they add to what the field holds when the row is written, in one step: two requests that count at the same moment both count.

```rythme
db.update_where(pages |> where(:slug "home") {views: db.increment()})      # Ok(1): one row, one more view
db.update(accounts 7 {balance: db.decrement(50) note: "rent"})             # Ok(record), with the new balance
```

They are for `:int` and `:float` fields (a whole number for an `:int`); an empty field counts as 0. The rules `min` and `max` are not asked about the result, and a `unique` field takes a value, not an addition.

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

A statement that reads gives its rows; a statement that writes gives the number of rows it added, changed or removed (`db.sql("UPDATE tasks SET done = ? WHERE priority < ?" [true 2])` is `Ok(3)`), and a statement with `RETURNING` its rows.

`db.to_sql(query)` shows the SQL Facile itself writes for a query, without running it: `{sql: "SELECT ... WHERE \"done\" = ? ORDER BY \"id\" LIMIT 20" params: [false]}`, in the SQL of the database in use, or of the one you name (`db.to_sql(q :postgres)`; `:sqlite`, `:mysql`, `:nuage`), which a database that does not read SQL asks for. A `:matches` is shown as the search of its words (the whole words are told from the rows).

The `?` are parameters (Facile writes them `$1`, `$2`... for PostgreSQL). `db.sql` is for the databases that read SQL (SQLite, PostgreSQL, MySQL, Nuage DB); with the others it gives `Err(message)`. A list of one parameter needs a comma after the text (`db.sql("SELECT * FROM tasks WHERE id = ?", [id])`): without it, the list right after the text is read as an index of the text, which would take a character out of it. A list of several parameters needs none.

## Another database

An application has one database, named by its URL. `db.open` opens another one next to it, to read an old database, copy rows from one to the other, or write a report elsewhere; `db.on` runs a function **there**:

```rythme
old = db.open("sqlite://old.db")                         # any URL of the table at the top of this page
rows = db.on(old fn() = tasks |> where(:done false) |> db.all)
db.insert_all(tasks rows)                                # here, in the application's own database

archive = db.open(env("ARCHIVE_URL") {models: [tasks]})   # its tables are made there, or completed
db.on(archive fn() = db.insert_all(tasks rows))
```

Inside `db.on`, everything `db` does (queries, writes, `db.transaction`, `db.sql`) is done on the other database, with the same models; its value is the function's. A transaction open on the application's database stays open and untouched meanwhile: the two databases do not share a transaction. `db.open` connects at once (an address that is wrong or does not answer stops there, and says why), once per worker; called where the application is written, it is checked when the application loads.

| Option | Effect |
|---|---|
| `models: [tasks users]` | makes the tables of these models there, and adds the columns they lack |
| `branch: "preview-42"` | a Nuage DB server: this branch, made from the main database when it is missing (without it, the main database) |
| `token: "..."` | a Nuage DB server: the token of another application than the one of `NUAGE_TOKEN` |

## A REST API in one line

```rythme
app("API") |> resource("/api/tasks" tasks)
```

| Request | Effect |
|---|---|
| `GET /api/tasks` | the list; `?done=false` filters, `?q=milk` searches, `?order=-id` sorts, `?limit=10&offset=20`, or `?page=2&per_page=10`; the number of rows before `limit` and `offset` is in the `X-Total-Count` header |
| `POST /api/tasks` | creates (JSON or form): `201` and the row |
| `GET /api/tasks/:id` | one row |
| `PUT /api/tasks/:id` | replaces every field: one the body leaves out goes back to its `default`, or is emptied without one |
| `PATCH /api/tasks/:id` | changes the fields given |
| `DELETE /api/tasks/:id` | `204` |

| When | Status | Body |
|---|---|---|
| the body is not a JSON object (nor a form) | `400` | `{"error": "the body must be a JSON object"}` |
| `?limit=` or `?offset=` is not a whole number, zero or more | `400` | ``{"error": "`limit` must be a whole number, zero or more (got `abc`)"}`` |
| no row has this `id` (an `id` no row of the model can have too: not a number, not a UUID) | `404` | `{"error": "not found"}` |
| a `unique` value is already taken | `409` | `{"status": 409, "error": "email is already taken", "fields": {"email": "is already taken"}}` |
| the rules of the fields refuse the row | `422` | `{"status": 422, "error": "...", "fields": {"title": "is required"}}` |
| the method has no action (`resource(app path model [:list :show])`) | `405` | with the `Allow` header |

`resource(app path model [:list :show])` keeps only some actions. The middlewares of the application apply to these routes too; to guard an API, mount it: `mount(app "/api" api)` with `middleware(api mw.bearer(token))`.

## An admin panel in one line

```rythme
app("Tasks") |> admin_panel({models: [tasks projects]})
```

`/admin` lists the rows of each model, searches, sorts and filters them, and creates, changes and deletes them through forms made from the fields and checked by their rules. See [Admin panel](/en/docs/admin).

## Migrations

**Tables make themselves** from the models. What the models cannot say (filling a new column, moving or cleaning data, an index written by hand, SQL of your own) goes in versioned migrations:

```rythme
app("Blog")
  |> models([posts])
  |> migrations([
    migration(1 "create_posts" posts)
    migration(2 "first_posts" fn() = db.insert(posts {title: "Hello"}))
    migration(3 "fill_slug" [posts fn() = db.update_where(posts |> where(:slug None) {slug: "to-come"})])
    migration(4 "index_titles" "CREATE INDEX posts_title ON posts (title)")
  ])
```

Each migration runs **once**, in the order of its version, in a **transaction**, when the server starts and with `facile db:migrate`. The table `facile_migrations` remembers the ones that ran, on whichever database the application uses. A migration that fails keeps nothing of what it wrote and stops the start, with its version, its name and what went wrong; the ones before it stay.

When the server starts, the migrations run first, then the tables of `models` are made or completed, then `on_start` runs. So a migration that needs a table, or a column a model just got, starts with that model as a step (`fill_slug` above): the model's table is then made, or given the columns it lacks, as the model is today.

A step of `migration(version name steps)` is:

| Step | Effect |
|---|---|
| a text | SQL, run as `db.sql` runs it (one statement per text) |
| a model | its table is made, or given the columns it lacks |
| a function | called without arguments; it uses `db` and fails by returning `Err(...)` (or by stopping on an error) |
| a record | a step for each database: `{sqlite: "..." postgres: "..." default: fn() = ...}` |
| a list | several steps, in order |

A record names the databases as `health` does (`memory`, `sqlite`, `postgres`, `mysql`, `redis`, `mongodb`, `nuage`); the database in use takes its step, or the one of `default`, and has nothing to do when there is neither. SQL in a plain text is for the databases that read it: on `memory://`, Redis or MongoDB it fails, so write those steps as functions or as records.

```rythme
migration(5 "no_empty_views" {
  postgres: "UPDATE posts SET views = 0 WHERE views IS NULL"
  mysql: "UPDATE posts SET views = 0 WHERE views IS NULL"
  default: fn() = db.update_where(posts |> where(:views None) {views: 0})
})
```

Migrations run on a new, empty database too, where a model step makes the table as the model is today: write the ones that change data so that they have nothing to do there. MySQL keeps a statement that changes a table (`CREATE`, `ALTER`) at once, whatever the transaction: its rule, not Facile's.

**One migration per file**: `migrations(app "migrations")` reads every `.ry` file of the folder `migrations`, in the order of their names; each file ends with its `migration(...)`. Adding a migration is adding a file:

```rythme
# migrations/0004_index_titles.ry
migration(4 "index_titles" "CREATE INDEX posts_title ON posts (title)")
```

A file that needs a model uses the file that defines it (`use "../models.ry" as models`, then `models.posts`). Two migrations with the same version are refused when the application loads, and `facile check` says it. Each file has its own top-level names, like a file brought in with `use ... as`: two migrations may both define `fn up()` or `fn slug()`, and each runs its own. A file also sees the top-level names of `app.ry` (not the files `app.ry` uses), so it cannot define one of those again: `facile check` says which.

`facile make:migration index_titles` writes the next file of the folder, with its version, and adds `migrations("migrations")` to the application (see [Generators](/en/docs/generators#migrations)).

```sh
facile db:status       # each migration: applied (and when) or pending
facile db:migrate      # runs the ones that have not run yet
```

## Seeds

`seed(app function)` gives the application rows to start with. The functions run with `facile db:seed`, in the order they were given, and **never when the server starts** (that is `on_start`):

```rythme
fn examples()
  db.insert(posts {title: "Hello" slug: "hello"})?
  db.insert(posts {title: "Second post" slug: "second"})?
  Ok("two posts")
end

app("Blog") |> models([posts]) |> seed(examples)
```

```sh
facile db:seed         # the migrations and the tables first, then the seeds
```

A seed that returns `Err(...)` stops the command, with what it said. Run twice, it writes twice: check first (`db.count(posts) == 0`) in a seed that must not.

## The key-value store

Next to its tables, an application has a **key-value store**: a cache, counters, locks, things that expire. Nothing to declare:

```rythme
fn dashboard(req)
  # A cache in one call: read, or computed and kept five minutes.
  total = kv.remember("orders:total" 300 fn() = db.count(orders))
  # A counter with its window: a rate limit in one step.
  ip = req.ip()
  hits = kv.incr("hits:{ip}" 1 {ttl: 60})
  # One worker at a time: a lock that frees itself after 30 seconds.
  if kv.set("lock:report" "me" {if_absent: true ttl: 30}) then do
    # ... the work ...
    kv.delete("lock:report")
  end else ()
  "{total} orders, {hits} requests from you this minute"
end
```

| Call | Effect |
|---|---|
| `kv.get(key)` | `Some(value)`, or `None` when there is none or it expired |
| `kv.set(key value options)` | keeps a value; `true` when it was written. Options: `{ttl: 60}` (seconds; `0.5` is half a second), `{if_absent: true}`, `{if_present: true}`, `{keep_ttl: true}` |
| `kv.delete(key)`, `kv.exists(key)` | `true` if the key existed, if it exists |
| `kv.incr(key by options)` | adds 1 (or `by`) and gives the new value, in one step; `{ttl: 60}` is the expiry of a counter this call creates |
| `kv.expire(key seconds)`, `kv.persist(key)` | sets, removes the expiry; `true` if the key exists |
| `kv.ttl(key)` | `Some(seconds)` left, `None` without an expiry (or without the key) |
| `kv.keys(prefix)` | the keys that start with the prefix (all of them without one), sorted |
| `kv.clear()` | deletes every key; how many there were |
| `kv.remember(key seconds function)` | the value kept under the key, or the result of the function, then kept that long (`None`: for good) |

A value is a text, a number, a boolean, a list or a record: it is kept as JSON and comes back as it was written. A key is a text of 1 to 512 bytes. `kv.incr` and `kv.set` with `if_absent` are decided in one step even when several workers, or several servers, ask at once: one of them gets the lock, no count is lost. A response that read or wrote the store is never kept by the cache of pure responses.

Where the keys live depends on the database:

| Database | Store | Shared by | A restart |
|---|---|---|---|
| a Nuage DB server | the application's store on the server | every instance of the application | empties it, unless the server keeps it in its database (`NUAGE_KV_STORAGE=database`) |
| Redis | Redis itself, under `facile:kv:` (the `?prefix=` of the address) | every instance | keeps what Redis keeps |
| `memory://`, `memory://file` | the memory of the server | its workers | empties it |
| SQLite, PostgreSQL, MySQL, MongoDB, Nuage DB in a folder | a table, `facile_kv`, made at the first call | everything that shares the database | keeps it |

In a table, the store is part of the database: a key written inside a `db.transaction` that is undone is undone with it, and expired keys are removed now and then by the writes. Requests that write the same key at the same moment take turns there, each trying again after the other: right for locks, caches and counters of one visitor; a counter the whole site adds to on every request is better kept in Redis or on a Nuage DB server. The other stores are apart from transactions. From Rust, the same store is `facile::kv` (`get`, `set_with`, `set_if_absent`, `incr`, `expire`, `ttl`, `keys`...).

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
| `nuage(app "data")` and `NUAGE_URL` | nothing to install while you develop, a Nuage DB server with backups, branches and a console in production ([Nuage DB](/en/docs/nuage)) |

Every feature of this page works on each of them: models, added columns, validation, `unique`, relations, aggregates, pages, transactions with savepoints, `resource`, migrations, seeds, the key-value store. `db.sql` needs a database that reads SQL.

### The in-memory database kept in a file

`DATABASE_URL=memory://data/app.facile` keeps everything in memory, shared by the workers like `memory://`, and also writes every change to the file, which is read back when the server starts again. The path starts from the application's folder; the file and its folder are made when they are missing.

The file is text, one change per line, each with a checksum. A change is added at the end, in one write, when it is kept (at the end of its transaction): it survives a crash of the server. A line cut short by a crash is recognised by its checksum and dropped at the next start (a copy of the file is kept next to it, with `.damaged`). From time to time, and at each start, the file is written whole again, shorter: to a file next to it, which then takes its place at once, so the file is never half written.

It needs a disk that stays (not Heroku's), and one server process: two processes must not open the same file.

**Encrypted.** With `MEMORY_ENCRYPTION_KEY`, the file is encrypted: nothing of the tables can be read in it, and it does not open without its key.

```sh
MEMORY_ENCRYPTION_KEY=$(openssl rand -hex 32) DATABASE_URL=memory://data/app.facile facile serve
```

The variable holds a key (64 hexadecimal digits, or the Base64 of 32 bytes) or a passphrase of 12 characters or more, like `NUAGE_ENCRYPTION_KEY`, and the primitives are the ones Nuage DB encrypts its log with: AES-256-GCM for each change, under keys derived with HKDF-SHA256 (Argon2id for a passphrase), new each time the file is written whole. A file that was not encrypted is, from the next start with the variable. Without the variable, or with another key, the application does not start and says why; nothing is read, nothing is written. Keep the key: without it the file cannot be read.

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
