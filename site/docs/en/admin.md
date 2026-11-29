# Admin panel

`admin_panel(app {models: [...]})` gives your models an admin panel, like Django's admin: a dashboard, lists with search, sorting, filters and pages, and forms to create, change and delete rows. It is made from the fields of the models: there is nothing else to write.

```rythme
tasks = model("tasks" {
  title: field(:text {required: true max: 120})
  done: field(:bool {default: false})
})

app("Tasks")
  |> admin_panel({models: [tasks]})    # http://localhost:3000/admin
```

Start `facile dev`, open `/admin`: the table is created, and the panel lets you in because you are on the machine of the server (see [Who gets in](#who-gets-in)).

## The pages

| Route | Page |
|---|---|
| `GET /admin` | every model, with its number of rows |
| `GET /admin/<table>` | the rows, 25 per page |
| `GET/POST /admin/<table>/new` | creates a row |
| `GET/POST /admin/<table>/:id` | changes a row |
| `GET/POST /admin/<table>/:id/delete` | deletes a row, after a confirmation |

The list reads its address:

| Parameter | Effect |
|---|---|
| `?q=milk` | the rows where a text field contains `milk`, whatever the case (`É` finds `é`); `%` and `_` are characters like the others |
| `?sort=title`, `&dir=desc` | sorted by a field (the headings of the table are these links); by the key without it |
| `?done=true`, `?done=false` | the rows where a boolean field is true, or false: the filters shown above the table, one per boolean field |
| `?page=2` | the next rows; a page after the last one is the last one |

They combine (`?q=milk&done=false&sort=title&dir=desc&page=2`), and the links of the page keep the others when one changes. Rows with the same value keep the order of their keys, an empty field comes before the others and texts are sorted byte by byte: the same list comes out of every [database](/en/docs/orm).

The pages are rendered on the server with Facile's views and the [built-in theme](/en/docs/views), in English or in French: they follow `settings(app {lang: "fr"})`. Each is sent `noindex`, with a Content-Security-Policy of its own (the theme, the pages' few rules by their hash, forms that post to the site; no script at all) and `Cache-Control: no-store`, and is computed for each request: the [cache of pure responses](/en/docs/requests) never keeps one. `facile routes` lists the routes; `api_docs` leaves them out of the API documentation.

`admin_panel` belongs to the application that is served: an application mounted in another one with `mount` does not bring it.

In an application made installable by [`pwa`](/en/docs/views), the pages of the panel always come from the network: the service worker keeps no copy of them.

## The forms

Each field gets the control of its kind and its rules:

| Field | In the form |
|---|---|
| `:text` with a `max` of 255 or less | a line of text, with `minlength` and `maxlength` |
| `:text` without `max`, or with a longer one | a text area: it may hold several lines |
| `field(:text {email: true})` | an e-mail field |
| a field with `one_of: [...]` | a list of its values |
| `:int`, `:float` | a number field, with `min` and `max` |
| `:bool` | a checkbox |
| `:date` | a date field |
| `:datetime` | a text like `2026-10-19T08:30:00Z` |
| `:time` | a time field, to the second |
| `:uuid` | a line of text that takes a UUID; left empty in a new row, a `required` one is made |
| `:binary` | a text area holding the bytes in Base64 |
| `:json` | a text area holding JSON, shown on several lines |
| `belongs_to("projects")` | the list of the projects (their id and their first text field) when `projects` is one of the panel's models and has 200 rows or fewer; a field for the id otherwise (a number, or a line of text when the ids of `projects` are texts or UUIDs) |

A `required` field is required in the browser too. A new row starts with the `default` of its fields; a field left empty is saved empty.

What is sent is checked **by the rules of the fields, as `db.insert` and `db.update` check it**: an invalid form comes back (status `422`) with what was typed, and each message under its field (`is required`, `must be at most 120 characters`, `is already taken`...). Nothing is written until everything is right.

Some fields are not the forms' to change:

- the key `id` and the timestamps `created_at` and `updated_at` are shown, never changed; the form of a **new** row of a model with `{id: :text}` asks for its id, checked like a field (`is required`, `is already taken`), and a UUID is made;
- **a field whose name contains `password`, `secret` or `token`** (`password_hash`, `api_token`, `client_secret`...) is never shown: it is not a column of the lists, cannot be searched, sorted nor filtered, and is not in the forms. Changing a row leaves it as it was. A model that *requires* such a field cannot get new rows from the panel: the form says so, and the row is made by your code.

A row that others belong to (`belongs_to`, with `on_delete: :restrict`) is not deleted: the page says which rows hold it (status `409`). With `:cascade` or `:set_null` they follow it, as they do with `db.delete`.

Forms sent by another site are refused (`403`), the way [`mw.csrf`](/en/docs/security) refuses them, with or without the shield.

## Who gets in

By default:

- **with [accounts](/en/docs/authentication)** (`auth.accounts`), the users whose `admin` is true. Visitors are sent to the login page and come back afterwards (a program that does not ask for a page gets `401`); the other users get `403`;
- **without accounts**, only while you develop (`facile dev`), and only the requests that come from the machine of the server without having been relayed by a proxy. In production (`facile serve`) nobody gets in, and a line says so when the server starts.

`allow` decides otherwise: a function of yours that receives the request and gives `true` or `false`.

```rythme
fn staff(req) = match req.user()
  Some(user) -> user.email.ends_with("@example.com")
  None -> false
end

app("Shop")
  |> auth.accounts()
  |> admin_panel({models: [products orders] allow: staff})
```

With `allow`, the default rule no longer applies: an administrator the function refuses does not get in, and this machine is not let in for being this machine. With accounts, a visitor the function refuses is sent to the login page first; anyone else it refuses gets `403`. A function that gives anything but `true` or `false` stops the request with an error.

## The users

The users of [accounts](/en/docs/authentication) are a model too:

```rythme
app("Shop")
  |> auth.accounts({admins: ["me@example.com"]})
  |> admin_panel({models: [products auth.users]})
```

`/admin/users` lists them, and their form lets an administrator change a name or an address, **make someone an administrator** (the `Admin` box), or delete an account. `auth.users` does not know the columns of the password hash, of the two-factor secret and of the version of the sessions: the panel never shows them, and saving a user leaves the password and the logins as they were.

- An address is kept as the accounts keep it, in lowercase.
- The `Two factor` box can only be unticked here (for a user who lost their phone): turning the codes on needs a secret, which only the user makes, from their account page.
- A user created in the panel has no password: its owner chooses one with the forgotten-password page.

## Options

```rythme
app("Shop") |> admin_panel({
  models: [products orders auth.users]
  path: "/backoffice"
  title: "Back office"
  per_page: 50
  allow: staff
})
```

| Option | Default |
|---|---|
| `models: [products orders]` | none: the models the panel manages, each one whole (a model, not a query made from it with `where` or `limit`). Their tables are created when the server starts, as with `models(app [...])` |
| `path: "/backoffice"` | `/admin` |
| `title: "Back office"` | `Admin`: the title of the pages |
| `per_page: 50` | 25 rows per page of a list, from 1 to 500 |
| `allow: fn(req) ...` | the rule of [Who gets in](#who-gets-in) |

Options are checked when the application is written: an unknown one, or one of the wrong kind, stops `facile check` with what to write instead. `admin_panel` is called once, with all its models.

The names shown are made from yours: the table `blog_posts` is titled `Blog posts`, the field `due_date` is labelled `Due date`, and `project: belongs_to("projects")` is labelled `Project`.

## Next

- [Authentication](/en/docs/authentication): accounts and administrators.
- [ORM](/en/docs/orm): models, the kinds and the rules of their fields.
- [Operations](/en/docs/operations): API documentation, health checks and metrics.
