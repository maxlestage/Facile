# {{name}}

An application written in [Rythme](https://github.com/maxlestage/Rythme) with [Facile](https://github.com/maxlestage/Facile).

```sh
facile dev          # http://localhost:3000, reloaded at each change
facile check        # checks the whole application
facile test         # runs the tests of tests/, in memory
facile routes       # lists the routes
facile doctor       # checks what the project needs
facile serve        # for production (PORT, WEB_CONCURRENCY, APP_KEY, NUAGE_URL or DATABASE_URL)
```

{{files}}

## Generators

```sh
facile make:model Post title:string body:text published:bool   # models/post.ry
facile make:api Post title:string       # the model, its REST API at /api/posts, a test
facile make:page about                  # pages/about.ry, routed at /about, with a test
facile make:migration add_slug          # migrations/0001_add_slug.ry
facile make:test checkout               # tests/checkout_test.ry
facile make:auth                        # accounts: sign-up, login, password resets
facile make:admin Post                  # an admin panel at /admin
```

## The database

While you develop, the data is kept by [Nuage DB](https://github.com/maxlestage/Nuage) in the folder `data/` (`nuage("data")` in `app.ry`; the folder is in `.gitignore`). In production, set `NUAGE_URL` and `NUAGE_TOKEN` (a Nuage DB server: `facile nuage create` makes the application on it) or `DATABASE_URL` (PostgreSQL, MySQL, SQLite...): the code does not change. `.env.example` lists the settings; copy it to `.env`. The tests never touch `data/`: each one starts on an empty database in memory.

## Deploy

```sh
openssl rand -base64 48      # makes the key, once: APP_KEY
docker build -t {{image}} .
docker run -p 3000:3000 -v {{image}}-data:/app/data -e APP_KEY="the key" {{image}}
```

The image runs on any Docker host. `APP_KEY` signs sessions and logins: keep the same from one start to the next. The data is in the volume mounted on `/app/data`; on a host whose disk is emptied at each start, set `NUAGE_URL` and `NUAGE_TOKEN`, or `DATABASE_URL`, instead. Behind a proxy, say where the visitor's address is: `settings(app {client_ip: :forwarded})`.

## The tests on GitHub

`.github/workflows/ci.yml` checks and tests every push; when everything is green, it brings the branch into `main` by itself (but the branches whose name starts with `wip/`). It needs no secret, and deploys nothing.
