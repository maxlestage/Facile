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

## Deploy on Heroku

```sh
heroku create --stack container
heroku addons:create heroku-postgresql:essential-0
heroku config:set APP_KEY="$(openssl rand -base64 48)"
git push heroku main
```

Heroku empties the disk at each start: the application runs there on the Postgres add-on (`DATABASE_URL`), or on a Nuage DB server when `NUAGE_URL` and `NUAGE_TOKEN` are set.

## Deploy from GitHub, even from a phone

`.github/workflows/ci.yml` checks and tests every push; when everything is green, it brings the branch into `main` by itself (but the branches whose name starts with `wip/`) and starts `.github/workflows/heroku.yml`, which deploys `main` through Heroku's API, without the Heroku CLI. In the repository on GitHub, **Settings → Secrets and variables → Actions**:

| Name | Kind | Value |
|---|---|---|
| `HEROKU_API_KEY` | secret | your Heroku API key (Heroku: Account settings, API Key, Reveal) |
| `HEROKU_APP_NAME` | variable | the name of the Heroku app; it is made when it does not exist |
| `HEROKU_REGION` | variable, optional | `us` (the default) or `eu`, when the app is made |

To deploy again by hand: **Actions → Deploy to Heroku → Run workflow**. Without the secret and the variable, the deployment is skipped with a notice.
