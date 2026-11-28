# The facile command

| Command | Effect |
|---|---|
| `facile new NAME` | creates a whole application in the folder `NAME` |
| `facile dev [APP]` | serves, reloading at each change of a `.ry` file, with detailed errors |
| `facile serve [APP]` | serves for production |
| `facile check [APP]` | checks the whole application (Rythme's checker) without serving it |
| `facile routes [APP]` | lists the routes (a WebSocket route is shown as `WS`) |
| `facile db:migrate [APP]` | runs the migrations that have not run yet, then makes or completes the tables of the models |
| `facile db:status [APP]` | lists the migrations: applied (and when) or pending |
| `facile db:seed [APP]` | runs the functions given to `seed(app ...)` (after the migrations and the tables) |
| `facile nuage create [NAME] [DESCRIPTION]` | makes an application on a Nuage DB server and writes its `NUAGE_URL` and `NUAGE_TOKEN` in `.env` (`--print` shows them instead) |
| `facile nuage list` | lists the applications of that server |
| `facile reference` | every function Facile adds to Rythme, as Markdown |
| `facile version` | the versions of Facile and Rythme |

`APP` is a folder holding `app.ry`, or a `.ry` file; by default, the current folder. Paths written in the application (`read`, `write`, `read_file`, `sqlite://app.db`, `memory://app.facile`, `assets`) start from its folder; a web address given to `read` stays a web address.

Options: `--port N`, `--workers N`, `--lang fr|en|es|de|pt|zh` (the language of the messages; `settings(app {lang: "en"})` sets it for the application).

`dev`, `serve`, `check`, `routes` and the `db:` commands first read the `.env` file of the application's folder, if there is one: `KEY=value` lines, `#` comments, an optional `export`, quotes. A variable the environment already has keeps its value.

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

`facile dev` starts the server again as soon as a `.ry` file, or the `.env` file, changes. If the application has an error, the message shows and `facile dev` waits for the next fix. Static files are read again at each request: a changed stylesheet shows by reloading the page.
