# Getting started

Facile is the web framework of the [Rythme](https://github.com/maxlestage/Rythme) language. An application is an `app.ry` file that ends with **the value of the application**: its routes, its middlewares, its models. The server, the API and the browser's components are all written in Rythme.

## Install

Facile is installed with Rythme, as a ready-to-use program: no Rust, no Cargo. If Rythme is not there yet, its installer puts it first (on Windows: `irm https://raw.githubusercontent.com/maxlestage/Rythme/master/install.ps1 | iex`):

```sh
curl -fsSL https://raw.githubusercontent.com/maxlestage/Rythme/master/install.sh | sh
rythme install facile
facile version
```

The `facile` command holds everything, in one program of about 32 MB: the HTTP engine (with HTTPS, HTTP/2 and WebSocket), the Rythme interpreter, the ORM with its databases (in memory, SQLite, PostgreSQL, MySQL and MariaDB, Redis, Nuage DB), and the WebAssembly modules it serves to browsers. Two things are only compiled when asked, because they bring many dependencies: MongoDB (`--features mongodb`) and HTTP/3 (`--features http3`), which need Facile built from its source: `cargo install --git https://github.com/maxlestage/Facile facile --locked --features mongodb`.

## A first application

```sh
facile new my-app
cd my-app
facile dev                # http://localhost:3000, reloaded at each change
```

`facile new` creates this folder:

| File | Role |
|---|---|
| `app.ry` | the application: its routes, its pages |
| `models/task.ry` | a model: a table of the database, and its REST API |
| `client/counter.ry` | a component that lives in the browser (an island) |
| `tests/app_test.ry` | the tests, run by `facile test` |
| `public/` | files served as they are (CSS, images) |
| `.env.example` | the settings, to copy to `.env` |
| `Dockerfile`, `heroku.yml`, `app.json`, `.github/workflows/` | deployment and continuous integration: the green branches are merged and deployed (see [Deploying](/en/docs/deploy#from-github-even-from-a-phone)) |

Open http://localhost:3000: the page lists two tasks, kept by [Nuage DB](/en/docs/nuage) in the folder `data/` (nothing to install), and shows a counter that lives in the browser. Change `app.ry`: the server starts again and the page reloads by itself. The folder is a Git repository already (`git init` is done when `git` is installed and the folder is not inside a repository), with nothing committed yet. What `facile new` and the generators write is in English, names and comments, like most code; rename what you like, it is yours.

```sh
facile test               # the tests of tests/, against the application, in memory
facile check              # the whole application, without running it
facile make:page about    # a new page at /about, with its test
facile make:api Post title:string body:text    # a model, its REST API, a test
```

`facile new my-app --minimal` starts smaller: one page and its test, no model, nothing in the browser. See [The facile command](/en/docs/cli), [Generators](/en/docs/generators) and [Testing](/en/docs/testing).

## The smallest server

```rythme
fn hello(req) = "Hello, web!"

app("Hello") |> on_get("/" hello)
```

A handler is a **function from the request to a response**. The last line of the file is the application to serve: `app("name")` makes an empty one, and every function (`on_get`, `middleware`, `models`...) returns a new application. Rythme values never change.

## A page, an API, an island

```rythme
use client/counter

tasks = model("tasks" {
  title: field(:text {required: true max: 120})
  done: field(:bool {default: false})
})

fn home(req) = page({title: "My tasks" lang: "en"} [
  h1("My tasks")
  island(counter.component {start: 3})
])

app("Tasks")
  |> models([tasks])
  |> resource("/api/tasks" tasks)
  |> on_get("/" home)
  |> assets("/static" "public")
  |> middleware(mw.shield())
```

- `page(...)` renders a whole HTML document, with its SEO tags;
- `resource(...)` makes a complete REST API, checked by the rules of the fields;
- `island(...)` computes the component on the server, then brings it to life in the browser (`client/counter.ry` is the one `facile new` writes);
- `mw.shield()` sets a firewall, security headers, CSRF checks and a rate limit at once.

> Rythme's error messages say **where**, **why** and **how to fix it**. `facile check` checks the whole application without running it, and `facile dev` shows the detailed error in the browser.

## Next

- [Routes and pages](/en/docs/routes), [Requests and responses](/en/docs/requests), [Middlewares](/en/docs/middlewares): paths, parameters, groups, what a handler reads and returns;
- [ORM and databases](/en/docs/orm) and [Nuage DB](/en/docs/nuage): models, queries, relations, transactions, migrations;
- [Views and SEO](/en/docs/views), [WebAssembly islands](/en/docs/islands) and [3D in an island](/en/docs/3d): pages and templates, and Rythme components in the browser;
- [WebSocket](/en/docs/websocket) and [Streams and Server-Sent Events](/en/docs/streaming): sockets, rooms, live islands, feeds of events, bodies made over time;
- [Authentication](/en/docs/authentication) and [Admin panel](/en/docs/admin): sessions, accounts, and a panel for your models;
- [Security](/en/docs/security), [Operations](/en/docs/operations) and [Deploying](/en/docs/deploy): the shield, health checks and metrics, Docker, Heroku, HTTPS without a proxy;
- [The facile command](/en/docs/cli), [Generators](/en/docs/generators) and [Testing](/en/docs/testing): `facile make:*`, `facile test`, `facile doctor`;
- [Reference](/en/docs/reference): every function;
- [Coming from Paquets](/en/docs/paquets): the names of Paquets in Facile, and what differs.
