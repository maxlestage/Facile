# Getting started

Facile is the web framework of the [Rythme](https://github.com/maxlestage/Rythme) language. An application starts as one file, `app.ry`: its pages and its routes, then, when it needs them, its models, its accounts and its components in the browser. All of it is Rythme.

## 1. Install

```sh
curl -fsSL https://pub-557c67d3ac8344c8a14acaf22f106562.r2.dev/install.sh | sh   # Rythme
rythme install facile                                                               # Facile
facile version
```

Linux and macOS; on Windows, in WSL. No Rust, no Cargo: `facile` is one ready-to-use program of about 32 MB, with everything inside (the server, the Rythme interpreter, the databases, the WebAssembly it sends to browsers).

## 2. Create an application

```sh
facile new my-app
cd my-app
facile dev                # http://localhost:3000
```

`facile new` writes four files: `app.ry`, its tests in `tests/app_test.ry`, a `README.md` and a `.gitignore`; the folder is a Git repository already, with nothing committed. `facile help` shows the few commands you need now.

## 3. Edit app.ry

```rythme
# The home page: `page` writes the whole HTML document.
fn home(req) = page({title: "my-app" theme: true} main([
  h1("my-app")
  p("Edit app.ry: this page reloads by itself.")
  p(a({href: "/hello/Ada"} "Say hello to Ada"))
]))

# A page with a parameter in its path: /hello/Ada, /hello/Bob...
fn hello(req) = page({title: "Hello" theme: true} main([
  h1("Hello, {req.params.name}!")
  p(a({href: "/"} "Back home"))
]))

# The application: one route per line.
app("my-app")
  |> on_get("/" home)
  |> on_get("/hello/:name" hello)
  |> middleware(mw.shield())  # security headers, CSRF checks, a rate limit
```

- A handler is **a function from the request to a response**; here, a page with its SEO tags.
- `req.params.name` is the part of the path that `:name` stands for.
- The last expression of the file is **the application**: `app("my-app")` makes an empty one, and each `|>` returns it with one thing more.

Save: the server starts again and the page reloads by itself. An error says **where**, **why** and **how to fix it**, in the terminal and in the browser.

## 4. Test

```sh
facile test               # the tests of tests/, against the application, in memory
facile check              # the whole application, without running it
```

## 5. Add what you need, one command each

```sh
facile add page about                       # pages/about.ry, at /about, with its test
facile add api Post title:string body:text  # a table of the database, its REST API at /api/posts
facile add island counter                   # client/counter.ry: a component alive in the browser
facile add auth                             # accounts: sign-up, login, password resets
facile add admin Post                       # an admin panel at /admin
```

Each writes ordinary Rythme, adds its lines to `app.ry` and a test; read it, change it, it is yours. The first model gives the application its database: [Nuage DB](/en/docs/nuage), in the folder `data/`, with nothing to install. See [Generators](/en/docs/generators).

## 6. Deploy

```sh
facile deploy docker      # Dockerfile, .dockerignore, .env.example
docker build -t my-app .
docker run -p 3000:3000 -v my-app-data:/app/data my-app
```

The volume `my-app-data` keeps the database. The image runs on any Docker host; `facile deploy github` adds a workflow that tests each push and merges the green branches. See [Deploying](/en/docs/deploy).

`facile new my-app --full` starts with all of this at once: a page, a model and its REST API, an island, and the files of a deployment (see [The facile command](/en/docs/cli#a-new-application)).

## Next

- [Routes and pages](/en/docs/routes), [Requests and responses](/en/docs/requests), [Middlewares](/en/docs/middlewares): paths, parameters, groups, what a handler reads and returns;
- [ORM and databases](/en/docs/orm) and [Nuage DB](/en/docs/nuage): models, queries, relations, transactions, migrations;
- [Views and SEO](/en/docs/views), [WebAssembly islands](/en/docs/islands) and [3D in an island](/en/docs/3d): pages and templates, and Rythme components in the browser;
- [WebSocket](/en/docs/websocket) and [Streams and Server-Sent Events](/en/docs/streaming): sockets, rooms, live islands, feeds of events, bodies made over time;
- [Authentication](/en/docs/authentication) and [Admin panel](/en/docs/admin): sessions, accounts, and a panel for your models;
- [Security](/en/docs/security), [Operations](/en/docs/operations) and [Deploying](/en/docs/deploy): the shield, health checks and metrics, Docker, a server of yours, HTTPS without a proxy;
- [The facile command](/en/docs/cli), [Generators](/en/docs/generators) and [Testing](/en/docs/testing): `facile add`, `facile deploy`, `facile test`, `facile doctor`;
- [Reference](/en/docs/reference): every function;
- [Coming from Paquets](/en/docs/paquets): the names of Paquets in Facile, and what differs.
