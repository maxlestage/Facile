# Generators

`facile add KIND` (or `facile make:KIND`, the same command) writes the code you would write by hand (a page, a model, its REST API, an island, accounts, an admin panel, a migration, a test) and adds its lines to `app.ry`. The generated code is ordinary Rythme: read it, change it, it is yours.

| Command | Writes | Adds to `app.ry` |
|---|---|---|
| `facile add page about` | `pages/about.ry`, `tests/about_test.ry` | `use pages/about`, `on_get("/about" about.show)` |
| `facile add model Post title:string body:text` | `models/post.ry` | `use models/post`, `post.posts` in `models([...])`; `nuage("data")` when the application has no database yet |
| `facile add api Post title:string` | the model, and `tests/posts_api_test.ry` | also `resource("/api/posts" post.posts)` |
| `facile add island counter` | `client/counter.ry`, `tests/counter_test.ry` | `use client/counter`, a page at `/counter` that shows it |
| `facile add auth` | `tests/accounts_test.ry` | `auth.accounts()` (and `nuage("data")` when there is no database yet) |
| `facile add admin Post Comment` | nothing | the models in `admin_panel({models: [...]})` |
| `facile add migration add_slug` | `migrations/0001_add_slug.ry` | `migrations("migrations")` |
| `facile add test checkout` | `tests/checkout_test.ry` | nothing |
| `facile deploy heroku` (`make:deploy`) | the files of a deployment: see [the command](/en/docs/cli#deploying) | nothing |

`add model` also takes `--api` (the same as `add api`) and `--admin` (the model goes in the [admin panel](/en/docs/admin)). `facile make` (or `facile help make`) lists the generators.

Run them in the folder of the application. They follow three rules:

- **A generator never overwrites a file.** Generating the same model twice is an error, and nothing is written.
- **What it writes is formatted** as `rythme fmt` formats it; an `app.ry` that was formatted stays so, one that was not keeps its layout.
- **The application is loaded afterwards**, as `facile check` loads it: the lines are only kept when it still loads, and has the new route.

## Models and fields

```sh
facile make:api Post title:string body:text published:bool "views:int?" slug:string:unique --admin
```

writes `models/post.ry`:

```rythme
## The posts: a table of the database (`posts`), also sent and received as JSON.
posts = model("posts" {
  title: field(:text {required: true max: 255})
  body: field(:text {required: true})
  published: field(:bool {default: false})
  views: :int
  slug: field(:text {required: true unique: true max: 255})
})
```

adds these lines to `app.ry`:

```rythme
use models/post

app("Blog")
  |> nuage("data")
  |> models([post.posts])
  |> resource("/api/posts" post.posts)
  |> admin_panel({models: [post.posts]})
```

and writes a test that creates a row through `POST /api/posts`, lists it, and checks that a row without its required fields is refused.

Fields are `name:kind`, after the `id` and the timestamps every model has:

| Kind | Field |
|---|---|
| `string` | `:text`, 255 characters at most: one line of text |
| `text` | `:text`, of any length |
| `int` (`integer`, `i64`) | `:int` |
| `float` (`number`, `f64`) | `:float` |
| `bool` (`boolean`) | `:bool`, `false` by default |
| `date`, `datetime`, `time` | `:date`, `:datetime`, `:time` |
| `json` | `:json` |
| `uuid` | `:uuid`, made for a new row that gives none |
| `binary` (`bytes`, `blob`) | `:binary`, bytes written in Base64 |
| `belongs_to` | `author:belongs_to` is `author: belongs_to("authors")` |

A field is `required`, unless a `?` follows its kind (quote it in your shell: `"views:int?"`). `:unique` and `:index` add those rules (`slug:string:unique`, `"code:string?:index"`). The rules you add by hand afterwards (`min`, `max`, `email`, `one_of`, `default`) are in [ORM](/en/docs/orm#models).

Names are written in `snake_case` (`BlogPost` and `blog-post` both give `blog_post`), the table and the API path in the plural (`posts`, `categories`, `blog_posts`). A model is found as `post.posts`: the name of its file, then the name of its table. `User` is refused: the users are those of `facile make:auth`, and their model is `auth.users`.

## Pages

`facile make:page pricing` writes a page rendered on the server, routed at `/pricing`, with a test that asks for it:

```rythme
## `GET /pricing`, rendered on the server with its SEO tags.
fn show(req) = page({title: "Pricing" description: "Pricing." theme: true} main([
  h1("Pricing")
  p("Edit pages/pricing.ry.")
]))
```

`pricing_plans` is routed at `/pricing-plans`. See [Views and SEO](/en/docs/views).

## Islands

`facile add island counter` writes `client/counter.ry`, a component computed on the server and then alive in the browser: `init` gives its first state, `update` the state after a message (a click), `view` draws it. The generator shows it on a page of its own, at `/counter`, with a test that asks for it:

```rythme
use client/counter

app("Blog")
  |> on_get("/counter" fn(req) = page({title: "Counter" theme: true} main(island(counter.component {start: 0}))))
```

Put `island(counter.component {start: 0})` in any other page as well. See [WebAssembly islands](/en/docs/islands).

## Migrations

`facile make:migration add_slug` writes the next migration of the folder `migrations/`, and adds `migrations("migrations")` to the application the first time:

```rythme
# migrations/0003_add_slug.ry
fn migrate_add_slug()
  # db.update_where(post.posts |> where(:slug None) {slug: "to-come"})?
  Ok("nothing to change yet")
end

migration(3 "add_slug" migrate_add_slug)
```

Its version follows the migrations the application already has (those of the folder, and those listed in `app.ry`). Write its steps: SQL in a text, a model, a function, a record with a step for each database (see [ORM](/en/docs/orm#migrations)). A file that needs a model uses the file that defines it: `use ../models/post`, then `post.posts`.

> Each file of `migrations/` has its own top-level names: two migrations may define a function of the same name (`fn up()`). A file also sees the top-level names of `app.ry`, and cannot define one of those again: the generator names the function after the migration (`migrate_add_slug`), a name no application has.

## Tests

`facile make:test checkout` writes `tests/checkout_test.ry`, a test that asks the application for its home page, in memory:

```rythme
test "checkout"
  response = client.get("/")
  assert_eq(response.status 200)
end
```

`facile test` runs it. See [Testing](/en/docs/testing).

## Accounts and the admin panel

`facile make:auth` turns on [accounts](/en/docs/authentication): sign-up, login, password resets and two-factor codes, at `/register`, `/login`, `/account`... It also writes a test that logs a user in with `client.login`.

`facile make:admin Post Comment` puts models in the [admin panel](/en/docs/admin), at `/admin`: it adds them to `admin_panel({models: [...]})`, and adds that line when the application has no panel yet. `facile make:admin auth.users` lists the users of the accounts there.

## When app.ry is written another way

The generators add their `use` lines after the other `use` lines (or at the top), and their other lines to **the expression `app.ry` ends with**, as steps of its pipeline:

```rythme
app("Blog")
  |> models([post.posts])                    # the list gets the new models
  |> resource("/api/posts" post.posts)       # a new API goes after the others
  |> on_get("/" home)                        # a new page after the other routes
  |> middleware(mw.shield())
```

A line goes after the last line of its kind, or at the end. This works for an application written on one line, built by a function, or chosen by a `match`. When it does not (the lines would not reach the application, or `app.ry` would no longer load), `app.ry` is left as it was, the files stay, and the command prints the lines to add yourself:

```text
✓ pages/about.ry
✓ tests/about_test.ry
facile: the files are written, but app.ry could not take their lines (it is left as it was). Add them yourself, the `use` lines at the top and the others to the application:
    use pages/about
    |> on_get("/about" about.show)
```

An `app.ry` that already had errors gets the lines without the check, and the command says so.

## Next

- [Testing](/en/docs/testing): what the generated tests use.
- [ORM](/en/docs/orm): models, the rules of their fields, migrations.
- [The facile command](/en/docs/cli): every command.
