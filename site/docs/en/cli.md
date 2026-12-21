# The facile command

| Command | Effect |
|---|---|
| `facile new NAME` | creates an application in the folder `NAME`: one page, its tests, a README; `--full`: a page, a model and its REST API, an island, the files of a deployment |
| `facile dev [APP]` | serves, starting again at each change, with detailed errors; open pages reload by themselves |
| `facile serve [APP]` | serves for production: one worker per core, HTTPS, HTTP/2 and HTTP/3 itself when it is given a certificate (see [Serving](#serving)) |
| `facile check [APP]` | checks the whole application (Rythme's checker) without serving it |
| `facile fix [APP]` | applies the safe fixes `facile check` finds, in every file of the application: it rewrites code written before Rythme 3.0 (blocks `do \|x\| ... end`, `unless`, `#{x}`, calls without parentheses) |
| `facile test [APP]` | runs the tests written in Rythme against the application, in memory (see [Testing](/en/docs/testing)) |
| `facile routes [APP]` | lists the routes, with what each one does (a WebSocket route is shown as `WS`) |
| `facile doctor [APP]` | checks what the project needs: the application, the database, `APP_KEY`, the certificate of HTTPS, the port... |
| `facile add KIND ...`, `facile make:KIND ...` | generators (`page`, `model`, `api`, `island`, `auth`, `admin`, `migration`, `test`): they write the code and add it to `app.ry` (see [Generators](/en/docs/generators)) |
| `facile deploy docker\|heroku\|github` | writes the files of a deployment, those that are not there yet (see [Deploying](#deploying)) |
| `facile help [all\|make\|deploy]` | the commands of a first application; `all`: every command, as this table |
| `facile db:migrate [APP]` | runs the migrations that have not run yet, then makes or completes the tables of the models |
| `facile db:status [APP]` | lists the migrations: applied (and when) or pending |
| `facile db:seed [APP]` | runs the functions given to `seed(app ...)` (after the migrations and the tables) |
| `facile nuage create [NAME] [DESCRIPTION]` | makes an application on a Nuage DB server and writes its `NUAGE_URL` and `NUAGE_TOKEN` in `.env` (`--print` shows them instead) |
| `facile nuage list` | lists the applications of that server |
| `facile reference` | every function Facile adds to Rythme, as Markdown |
| `facile version` | the versions of Facile and Rythme |

`APP` is a folder holding `app.ry`, or a `.ry` file; by default, the current folder. Paths written in the application (`read`, `write`, `read_file`, `sqlite://app.db`, `memory://app.facile`, `assets`) start from its folder; a web address given to `read` stays a web address.

Options: `--port N`, `--workers N`, `--lang fr|en|es|de|pt|zh` (the language of the messages; `settings(app {lang: "en"})` sets it for the application).

`dev`, `serve`, `check`, `test`, `routes`, `doctor`, the generators and the `db:` commands first read the `.env` file of the application's folder, if there is one: `KEY=value` lines, `#` comments, an optional `export`, quotes. A variable the environment already has keeps its value.

## A new application

```sh
facile new my-app
# ✓ my-app created (4 files).
#
#   cd my-app
#   facile dev        http://localhost:3000
#   facile test       its tests, in memory
```

| File | Role |
|---|---|
| `app.ry` | the application: a home page, a page whose path takes a parameter (`/hello/:name`), the shield |
| `tests/app_test.ry` | its tests, run by `facile test` |
| `README.md` | the four commands of the project: `dev`, `test`, `add`, `deploy` |
| `.gitignore` | keeps `data/`, the databases and `.env` out of Git |

That is all: the rest comes when you need it, one command each. `facile add page about` writes a page, `facile add api Post title:string` a model with its REST API, `facile add island counter` a component that lives in the browser (see [Generators](/en/docs/generators)), and `facile deploy heroku` the files of a deployment (below).

The first model (or `facile add auth`) gives the application its database: `nuage("data")` keeps it with [Nuage DB](/en/docs/nuage) in the folder `data/` while you develop (nothing to install; the folder is in `.gitignore`), and `NUAGE_URL` with `NUAGE_TOKEN` point it to a Nuage DB server in production, without changing the code. `DATABASE_URL` (PostgreSQL, MySQL, SQLite...) still chooses another database. The tests never touch `data/`.

`facile new my-app --full` writes the larger application `facile new` used to write (14 files): a page, a model (`models/task.ry`) with its REST API at `/api/tasks`, an island (`client/counter.ry`), `public/style.css`, a health check, its tests, and every file of [deploying](#deploying) below. `--minimal` is the default, and still accepted.

What `facile new` writes is in English, names and comments, like what the generators write; with `--lang fr`, the comments and the texts of the small application are in French. `facile check` has nothing to say about either.

`facile new` then runs `git init` in the folder (on the branch `main`, the one pushed to Heroku), and says so: nothing is added nor committed. It does not when `git` is not installed, nor when the folder is already inside a repository (an application made in a folder of a larger project belongs to that project's repository); the application is as complete without it.

The name is the folder's: a path is allowed (`facile new sites/blog`), a folder that exists must be empty. The name is ASCII letters, digits, `-` and `_`, starting with a letter, 64 characters at most (`my-app`, `blog2`, `todo_list`, `Shop`): it is written in `app.ry`, the README and `app.json`. Another one is refused before anything is written: `` `My App` is not a valid name: use letters, digits, `-` and `_`, starting with a letter ``. Paquets asks for lowercase letters, because its name is a Cargo package's; nothing in Facile needs it.

## Deploying

`facile deploy` writes, in the folder of the application, the files a deployment needs; a file that is there already is kept as it is, and nothing is sent anywhere: it prints what to run next. `facile make:deploy heroku` says the same.

| Command | Writes |
|---|---|
| `facile deploy docker` | `Dockerfile` (a light image, run by a user that is not root), `.dockerignore`, `.env.example` (the settings, to copy to `.env`) |
| `facile deploy heroku` | the same, with `heroku.yml` and `app.json`; the Postgres add-on is in `app.json` only when the application has models or accounts |
| `facile deploy github` | the same as `heroku`, with `.github/workflows/ci.yml` (on each push: `facile check .` and `facile test .`; when they pass, the branch is merged into the default branch, but `wip/...`) and `.github/workflows/heroku.yml` (deploys the default branch to Heroku through its API: `HEROKU_API_KEY`, `HEROKU_APP_NAME`, `HEROKU_REGION`) |

See [Deploying](/en/docs/deploy) for each host, and [from GitHub, even from a phone](/en/docs/deploy#from-github-even-from-a-phone).

## Serving

```sh
facile dev                                  # while you develop
facile serve my-app --port 8080 --workers 4 # in production
# Facile · Shop · http://localhost:8080 · 4 workers · production · sqlite
```

Both run the application from its source files. The startup line says the address, the number of workers, the mode and the database the application runs on (never an address with a password or a token).

| | `facile dev` | `facile serve` |
|---|---|---|
| A file changes | the server starts again, open pages reload (see [Reloading](#reloading)) | nothing: files are read once, when the server starts |
| A handler fails | Rythme's whole message, in the browser | a short page; the details stay in the logs (`FACILE_ENV=development` shows them) |
| Static files | read again at each request | read once, compressed, with an `ETag` and cache headers |
| Cookies | without `Secure` in plain HTTP | `Secure` |

| What | Chosen by, in this order | Default |
|---|---|---|
| the port | `--port`, `PORT`, `settings(app {port: ...})` | 3000 |
| the workers | `--workers`, `WEB_CONCURRENCY`, `settings(app {workers: ...})` | one per core |
| the database | `NUAGE_URL`, `DATABASE_URL`, `nuage(app ...)` or `database(app ...)` | in memory |
| HTTPS | `TLS_CERT` and `TLS_KEY`, `settings(app {tls: {...}})` | plain HTTP |

**HTTPS.** Given a certificate and its private key (two PEM files), `serve` and `dev` speak HTTPS themselves, with HTTP/2, on the same port, and the startup line says so:

```sh
TLS_CERT=/etc/facile/fullchain.pem TLS_KEY=/etc/facile/privkey.pem facile serve my-app --port 443
# Facile · Shop · https://localhost:443 · HTTP/2 · 4 workers · production · sqlite
```

The two variables win over `settings(app {tls: {cert key}})`, whose other fields stay (`http2: false`, `http3: true`, `redirect: 80`, `challenges`); one variable without the other stops the server, as does a certificate that cannot be used, before it listens. HTTP/3 needs a `facile` built with it (`cargo install ... --features http3`); the startup line then ends its address with `· HTTP/2 · HTTP/3`. Certificates, renewals and ports below 1024 are in [Deploying](/en/docs/deploy#https-without-a-proxy); `facile doctor` checks the two files without starting anything.

| Signal | Effect |
|---|---|
| `SIGTERM`, `Ctrl-C` | the server stops taking connections, finishes the responses being written, closes WebSockets (`1001`), tells HTTP/2 and HTTP/3 clients which requests were handled, and stops: within 10 seconds, even when a client does not read |
| `SIGHUP` | with HTTPS: the certificate and its key are read again from their files (after a renewal), without closing a connection |

**What stops the start.** The server does not listen, and the command ends with a status other than 0, when the application does not load (two routes for one method and one path, a wrong setting...), when the database does not answer, when `on_start` returns `Err(...)` or fails, and when the port is taken by another program or another server: `the port 3000 is already in use`, said before the database is touched. The workers of one server share its port; nothing else may.

## Routes

```sh
facile routes
# GET     /api/tasks      List the tasks rows
# POST    /api/tasks      Create a row of tasks
# GET     /api/tasks/:id  Get a row of tasks
# GET     /login          Login page
# GET     /stats          Statistics
# GET     /
# GET     /health         Health check
```

One line per route: its method, its path, and what it does when something says it: the `summary` given by [`describe`](/en/docs/operations#describing-a-route), the action of a `resource`, the pages of the accounts and of the admin panel, the routes Facile adds (`health`, `metrics`, `api_docs`, `pwa`). These texts are those of the API documentation: the ones Facile writes are in English.

## Doctor

`facile doctor` checks what a project needs, one line per check:

```sh
facile doctor
# facile 0.6.0 (Rythme 3.0.0)
#
#   ✓ the application loads: Blog, 14 route(s)
#   ✓ the database answers: nuage, local (data)
#   ! 1 migration(s) have not run yet
#       → `facile db:migrate` runs them (the server too, when it starts)
#   ! APP_KEY is not set: fine while you develop
#       → in production, set it on your host: `openssl rand -base64 48` makes one
#   ✓ islands: 1 component(s) in client/, the WebAssembly runtime is inside facile (5221 kB)
#   ✓ 3 file(s) of tests in tests/: `facile test` runs them
#   ✓ HTTPS: the certificate `/etc/facile/fullchain.pem` and its private key `/etc/facile/privkey.pem` go together (HTTP/1.1, HTTP/2)
#   ✓ the port 443 is free
#   ✓ the port 80, which sends plain HTTP to HTTPS (port 443), is free
#
# Ready: `facile dev` to develop, `facile test` to test, `facile serve` in production.
```

`✓` is right, `!` is something to know, `✗` is a problem: with one, the command ends with a status other than 0, so a deploy script can count on it.

| Check | A problem (`✗`) when | Something to know (`!`) when |
|---|---|---|
| the application | it does not load (`facile check` shows where) | |
| the database | it does not answer: a wrong `NUAGE_URL`, `NUAGE_TOKEN` or `DATABASE_URL`, a server that is down | a running server holds the folder of Nuage DB (it belongs to one process); migrations have not run yet |
| `APP_KEY` | it is shorter than 32 bytes; it is missing with `FACILE_ENV=production` | it is missing while you develop |
| the static files | a folder given to `assets(app prefix folder)` does not exist | |
| the islands | there are components in `client/` and this `facile` has no WebAssembly runtime | |
| the tests | | there is no test in `tests/` |
| `.env` | | the file exists and `.gitignore` does not list it |
| HTTPS, with `settings(app {tls: ...})` or `TLS_CERT` and `TLS_KEY` | the certificate or its key cannot be used; `http3: true` in a `facile` built without HTTP/3 | the folder of `challenges` does not exist |
| the port | | it is taken (`--port`, then `PORT`, then `settings(app {port})`, then 3000), or below 1024 for a user who may not open it; the same for the port of `redirect` |

**The certificate is read as the server reads it**: the same two files (`TLS_CERT` and `TLS_KEY`, from the environment or `.env`, win over the settings; paths start from the application's folder), the same checks, the same words. What stops `facile serve` before it listens is a problem here:

```sh
facile doctor
#   ✗ HTTPS: the private key `/etc/facile/privkey.pem` is not the key of the certificate `/etc/facile/fullchain.pem`: give the two files made together, the certificate first in its file
#       → the server would stop before it listens: check TLS_CERT and TLS_KEY (the environment, then the `.env` file)
```

| What is wrong | What `doctor` says |
|---|---|
| a file is missing, or cannot be read by this user | `the certificate ... cannot be read`, `the private key ... cannot be read`, with the reason |
| the two files are given the wrong way round, or a file is not PEM | `... holds no certificate`, `... holds no private key`, with what the file must start with |
| the key belongs to another certificate | `the private key ... is not the key of the certificate ...` |
| one variable is set without the other | `TLS_CERT is set without TLS_KEY` (or the reverse) |
| `http3: true`, in a `facile` built without it | `this facile was built without HTTP/3`, with the `cargo install` line that adds it |

Without `tls` and without the two variables, `doctor` says nothing about HTTPS. It does not ask whether the certificate is still valid, nor whether it is the one of your domain: it checks what stops the server.

The database is opened as the server opens it (a folder or a file that does not exist yet is made), and asked one question; nothing else starts. Run it on the host with `FACILE_ENV=production` to check an application as production runs it: the key is then required, and what production refuses (the hasher of tests, for instance) stops the application from loading. Outside a project it only shows the versions.

## The database

`db:migrate`, `db:status` and `db:seed` load the application as the server does, open its database (`NUAGE_URL`, then `DATABASE_URL`, then what the application says), say which one on their first line, and serve nothing:

```sh
facile db:status
# database: sqlite
#   1  create_posts  applied 2026-11-28T08:30:00Z
#   2  index_titles  pending
facile db:migrate
# database: sqlite
# ✓ 2 index_titles
# 1 migration ran
facile db:seed
# database: sqlite
# 2 seeds ran
```

`on_start` does not run with these commands. A migration or a seed that fails stops the command with a status other than 0: a deploy script can count on it. See [ORM](/en/docs/orm#migrations).

`facile nuage create` and `facile nuage list` talk to the management API of a Nuage DB server, in the current folder: the server is `NUAGE_URL` (the environment, or `.env`), its management token `NUAGE_ADMIN_TOKEN`, read from the environment only. Without a name, the application is named after the folder. See [Nuage DB](/en/docs/nuage#connect-your-application).

## Reloading

`facile dev` starts the server again as soon as one of these changes:

| What changes | Why |
|---|---|
| a `.ry` file, anywhere in the project | the application, its pages, its models, its migrations, the components of `client/` |
| a file of `public/` (changed, added, removed) | stylesheets, scripts, images |
| a file of `templates/` (changed, added, removed) | the templates of `template(...)`, compiled when the server starts |
| a `.md` file | the Markdown the application reads when it starts (`read("docs/guide.md")`) |
| `.env` | the settings |

Hidden folders, `target/` and `node_modules/` are not watched; what the application writes while it runs (its database in `data/`, an SQLite file, uploads) starts nothing again. The server takes a moment to start: sessions and logins survive it.

**Open pages reload by themselves.** Under `facile dev` only, each `page` links a small script (`/_facile/live.js`) that asks the server, every second, whether it started again, and reloads the page when it did. The script is a file of the site itself, so the Content-Security-Policy of the shield allows it as it is; its requests are not in the request log. `facile serve` never adds it.

If the application has an error, the message shows in the terminal and `facile dev` waits for the next change; a handler that fails shows Rythme's whole message in the browser.

**Stopping it.** `Ctrl-C`, `kill PID` (`SIGTERM`) and a terminal that closes (`SIGHUP`) stop `facile dev` and the server it started: the server gets `SIGTERM` and stops as `facile serve` does, within 15 seconds at most. Killed without a chance to say it (`kill -9`), `facile dev` leaves a server that sees it is gone and stops by itself, within a second. Nothing is left holding the port, nor the folder of Nuage DB.

## Before a deployment

```sh
facile check       # the whole application, without running it
facile test        # its tests, in memory
facile doctor      # what it needs: the database, APP_KEY...
```

**There is no `facile build`.** Other frameworks compile the application; a Facile application is not compiled: `facile serve` runs it from its source files, reads and compresses the static files when it starts, and holds the WebAssembly runtime of the islands. There is nothing to prepare before a deployment, so the command does not exist (typing it says so): what a build step checks elsewhere is what the three commands above check.
