# Testing

Tests are part of Rythme: `test "name" ... end`, with `assert` and `assert_eq`. `facile test` runs them **against your application**: requests go straight to it, through the shield, the middlewares and your handlers, without opening a port, and each test starts on an empty database in memory.

```rythme
# tests/tasks_test.ry

test "a task is created, then listed"
  created = client.post("/api/tasks" {json: {title: "Milk"}})
  assert_eq(created.status 201)
  assert_eq(created.json.title "Milk")
  assert_eq(len(client.get("/api/tasks").json) 1)
end

test "the home page lists the tasks"
  response = client.get("/")
  assert_eq(response.status 200)
  assert(response.body.contains("<h1>My tasks</h1>") "the heading of the page")
end
```

```sh
facile test
# tests/tasks_test.ry
#   ✓ a task is created, then listed
#   ✓ the home page lists the tasks
# 1 file(s), 2 test(s): 2 passed, 0 failed (12 ms)
```

`facile new` writes a first test file, `tests/app_test.ry`, and `facile add test checkout` another one (see [Generators](/en/docs/generators)).

## Running the tests

| Command | Runs |
|---|---|
| `facile test` | every `.ry` file of the project that has tests: those of `tests/`, and the tests written next to the code (in a model's file, for instance) |
| `facile test my-app` | the tests of the application in `my-app/` |
| `facile test tests/tasks_test.ry` | one file (or a folder), in the folder of the application |
| `facile test --filter task` | the tests whose name contains `task`, whatever the case |
| `facile test --sqlite` | the same tests, each on an empty SQLite database in memory (see [The database](#the-database)) |
| `facile test --nuage` | the same tests, each on a branch of its own of the Nuage DB server of `NUAGE_URL`: a copy of its data (see [The database](#the-database)) |

A test passes when it ends without an error and its value is not `false`, `Err(...)` nor `None`. A test that fails shows where, with both values:

```text
tests/tasks_test.ry
  ✓ a task is created, then listed
  ✗ the home page lists the tasks
error[E015]: assertion failed: the values are different
 --> tests/tasks_test.ry:12:3
   |
12 |   assert_eq(response.status 200)
   |   ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
   |
   = note: got:      404
       expected: 200

1 file(s), 2 test(s): 1 passed, 1 failed (14 ms)
```

The command ends with a status other than 0 when a test fails, when a file of tests has errors, when a filter finds no test, and when the application itself does not load or start: CI can count on it. When a handler stops on an error, its message is shown too.

The tests are Rythme's own, so everything `rythme test` knows works here: several checks in a test, `?` on a `Result`, `check_all` for properties.

## What a test starts from

Before **each** test:

- the database is emptied: a new one, **in memory**, whatever `NUAGE_URL`, `DATABASE_URL`, `nuage(app "data")` or `database(app ...)` say. The data of your project (the folder `data/`, a file, a server) is never opened;
- the application is started on it as the server starts it: its [migrations](/en/docs/orm#migrations) run, the tables of its models are made, then `on_start` runs. A test of an application whose `on_start` adds two rows starts with those two rows;
- nothing is left of the test before: no cookie, no key in the [key-value store](/en/docs/orm#the-key-value-store), no request counted by a rate limit, no failed login, no response kept.

Tests run one after the other, in the order of their file. The application runs as with `facile dev` (detailed errors), with the request log off.

## Sending requests

| Function | Request |
|---|---|
| `client.get(path options)` | `GET` |
| `client.post(path options)` | `POST` |
| `client.put(path options)` | `PUT` |
| `client.patch(path options)` | `PATCH` |
| `client.delete(path options)` | `DELETE` |
| `client.request(method path options)` | any method: `client.request(:head "/")`, `client.request(:options "/api/tasks")` |

| Option | Effect |
|---|---|
| `json: {title: "Milk"}` | a JSON body, with `content-type: application/json` |
| `form: {email: "ada@example.com"}` | the body of a form, encoded; a list sends its name several times |
| `body: "text"` | a raw body: a text, or bytes (`body: [137 80 78 71]`) sent as they are |
| `multipart: {title: "Holidays" photo: {filename: "beach.png" content_type: "image/png" body: bytes}}` | a form with files, as a browser sends it: a field whose value is a record with a `filename` is a file (`body` is its content, a text or bytes; `content_type` is guessed from the name when not given); a list sends its name several times |
| `headers: {accept: "text/html" "x-api-key": "secret"}` | headers; one written here replaces the one `json` or `form` sets |
| `query: {q: "two words" page: 2}` | the query, encoded, added to the path |

```rythme
client.post("/login" {form: {email: "ada@example.com" password: "correct horse battery"}})
client.get("/search" {query: {q: "café crème"}})
client.get("/api/tasks?done=true" {headers: {authorization: "Bearer {token}"}})
```

A request comes from the machine of the server (`req.ip()` is `127.0.0.1`), as your browser's do while you develop: the [admin panel](/en/docs/admin) and the [metrics](/en/docs/operations) answer it. The functions of `client` exist in tests only: an application that calls one does not pass `facile check`.

## Reading responses

Each function gives the response as a record:

| Field | Value |
|---|---|
| `response.status` | the status, a number: `assert_eq(response.status 404)` |
| `response.headers` | a record, by name in lowercase: `response.headers.location`, `response.headers["content-type"]`; a header sent several times has its values separated by commas |
| `response.body` | the body, a text |
| `response.bytes()` | the body as it came, a list of bytes: what is not text (an image, a download) |
| `response.json` | the body read as JSON when the response is JSON (objects are records: `response.json.title`), `None` otherwise |

Redirections are not followed: a handler that returns `redirect("/")` gives the status `303` and `response.headers.location`. A body made over time (`stream`, `sse.stream`) comes whole, its function stepped to the end without waiting for `every`; a route of `on_sse` gives what a client gets when it connects (see [Streams and Server-Sent Events](/en/docs/streaming#in-tests)).

```rythme
test "bad input is refused"
  assert_eq(client.post("/api/tasks" {body: "\{oops"}).status 400)          # not JSON
  refused = client.post("/api/tasks" {json: {}})
  assert_eq(refused.status 422)
  assert_eq(refused.json.fields.title "is required")
  assert_eq(client.get("/api/tasks/999").status 404)
  assert_eq(client.post("/").status 405)
end
```

## Cookies, sessions and logins

The cookies a response sets are sent back by the next requests **of the same test**, as a browser does: a [session](/en/docs/authentication#sessions) lasts for the test.

```rythme
test "the cart keeps what was added"
  client.post("/cart/42")
  client.post("/cart/43")
  assert_eq(client.get("/cart").json [42 43])
end
```

With [accounts](/en/docs/authentication), `client.login` logs a user in without going through the login page:

```rythme
test "the dashboard is for users who logged in"
  assert_eq(client.get("/dashboard").status 401)
  user = client.login({email: "ada@example.com" name: "Ada"})
  assert_eq(client.get("/dashboard").body "Hello Ada")
  client.logout()
  assert_eq(client.get("/dashboard").status 401)
end

test "the back office is for administrators"
  client.login("ada@example.com")
  assert_eq(client.get("/back").status 403)
  client.login({email: "boss@example.com" admin: true})
  assert_eq(client.get("/back").status 200)
end
```

| Function | Effect |
|---|---|
| `client.login({email name password admin})` | the user of this address is logged in for the next requests; it is made when it does not exist (`admin: true` for an administrator). An address alone is enough: `client.login("ada@example.com")`. Gives the user, `{id email name admin ...}` |
| `client.login(user)` | logs in a user that `auth.create_user` made |
| `client.logout()` | the next requests come from a visitor; the other cookies are kept. With the sessions kept on the server (`settings(app {session: {store: :kv}})`), the login is deleted from the store, as by the page of logout |
| `client.forget()` | no cookie is left: a new visitor |
| `client.cookies()` | the cookies kept, by name: `client.cookies().facile_session` |

The pages of the accounts are tested like any other (`client.post("/login" {form: {...}})`, `client.post("/register" ...)`). **Passwords are hashed with almost no work under `facile test`**, without writing `hasher: :fast_for_tests`: a test that signs up or logs in does not wait for Argon2id. A key signs the sessions and the logins of the tests: there is no `APP_KEY` to set. With `settings(app {session: {store: :kv}})`, `client.login` keeps the login in the key-value store of the test, as the login page does: `auth.logout_everywhere(user)` ends it.

## The database

A test reads and writes the database with `db`, like a handler. It uses the files that define the models:

```rythme
use ../models/task

test "done tasks are not listed"
  db.insert(task.tasks {title: "Old" done: true})?
  db.insert(task.tasks {title: "New"})?
  listed = client.get("/api/tasks?done=false").json
  assert_eq(listed.map { |t| t.title }, ["New"])
  assert_eq(db.count(task.tasks) 2)
end
```

> Inside brackets, a list of one element written right after a call, a block, a text or a name is read as an index (`names["New"]`), unless something else in the brackets is written without commas: put a comma before it, as above (`facile check` says when it finds one).

The database of the tests is Facile's own database in memory (`memory://`): models, queries, relations, transactions, the key-value store work on it as on the others. It does not read SQL: an application that writes SQL by hand (`db.sql`, migrations in SQL) runs its tests with

```sh
facile test --sqlite
```

where each test starts on an empty SQLite database, in memory too. To check a migration on another database, write its step for each one (`{postgres: "..." default: fn() = ...}`, see [ORM](/en/docs/orm#migrations)).

To test against a copy of real data, `NUAGE_URL=https://... NUAGE_TOKEN=... facile test --nuage` runs each test on a branch of its own of a [Nuage DB](/en/docs/nuage#branches-for-previews) server: the branch starts with what the main database holds, the application starts on it (its migrations, its tables, `on_start`), and the branch is deleted when the test ends. A test there does not start from an empty database: it counts what it adds (`db.count(tasks)` before and after), not the rows there are.

## An application built in a test

`client.get("/")` asks the application of the project, the `app.ry` that `facile test` was started for. With an application first, a request asks that one: small applications written in the test file, to test a middleware or a handler alone.

```rythme
fn only_with_token(req next) = match req.header("x-token")
  Some("secret") -> next(req)
  _ -> problem(403 "a token is needed")
end

guarded = app("Guarded") |> on_get("/" fn(req) = "in" [only_with_token])

test "the middleware stops requests without the token"
  assert_eq(client.get(guarded "/").status 403)
  assert_eq(client.get(guarded "/" {headers: {"x-token": "secret"}}).body "in")
end
```

Such an application is started the first time a test asks it (its tables, its migrations given as a list, `on_start`), on the database of the test, which keeps its rows. `client.login(members {email: "ada@example.com"})` logs in to it. Its settings (accounts, sessions, admin panel) replace those of the project's application while it answers.

## Testing security

The shield runs in tests too:

```rythme
test "attacks are refused"
  # An SQL injection in the query: refused by the firewall.
  assert_eq(client.get("/" {query: {q: "1' OR '1'='1"}}).status 403)
  # A known attack tool: told there is nothing here.
  assert_eq(client.get("/" {headers: {"user-agent": "sqlmap/1.7"}}).status 404)
  # A request that writes, sent by another site: refused by the CSRF check.
  assert_eq(client.post("/api/tasks" {json: {title: "x"} headers: {"sec-fetch-site": "cross-site"}}).status 403)
end
```

The rate limit counts the requests of a test, all from the same address: a test that sends more than the limit gets `429`. The next test starts from zero.

## What the tests do not cover

- **WebSocket conversations**: `client` sends requests, not frames. A plain request on a WebSocket route gets `426`; test the handler itself by calling it with an event (see [WebSocket](/en/docs/websocket#testing)).
- **The network**: no port is opened. What only the engine does (reading a request from a socket, time-outs, TLS, HTTP/2 and HTTP/3) is not there.
- **The browser**: an island is tested by its HTML (`response.body`), and its `update` function by calling it; nothing runs JavaScript or WebAssembly.
- **Several workers**: the tests run on one thread.

## In continuous integration

The workflow `facile deploy github` writes (`.github/workflows/ci.yml`) runs `facile check .` then `facile test .` on each push. Neither needs a database nor a key.

## Next

- [Generators](/en/docs/generators): `make:test`, and the tests the other generators write.
- [Requests and responses](/en/docs/requests): what handlers read and return.
- [The reference](/en/docs/reference#client-in-tests): every function of `client`.
