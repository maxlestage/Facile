# Authentication

Sessions and accounts are built in. A **session** keeps a few values for a visitor, in a signed cookie or on the server. **Accounts** add, in one line, the pages to sign up, log in, log out, choose a new password and turn on two-factor codes, and tell your handlers who is logged in.

```rythme
fn dashboard(req)
  user = unwrap(req.user())
  page({title: "Dashboard" theme: true} h1("Hello {user.name}"))
end

app("Tasks")
  |> auth.accounts({name: "My tasks" admins: ["me@example.com"]})
  |> on_get("/dashboard" dashboard [auth.login_required])
```

That is all: `/register`, `/login` and the others exist, `/dashboard` sends visitors to the login page and brings them back, and `req.user()` is the user.

## Sessions

`req.session()` is the record kept for the visitor, or `{}`; `with_session(response record)` writes it; `clear_session(response)` ends it.

```rythme
fn add_to_cart(req)
  session = req.session()
  cart = unwrap_or(get(session "cart") []) + [req.params.id]
  redirect("/cart") |> with_session({..session cart: cart})
end

fn cart(req) = json(unwrap_or(get(req.session() "cart") []))

fn empty_cart(req) = redirect("/cart") |> clear_session()
```

`with_session` replaces the whole record: write `{..session cart: cart}` to keep what was there.

The session travels in a cookie, `facile_session`, which holds the record itself, as JSON, **signed** with HMAC-SHA256: the visitor can read it, not change it. A cookie that was changed, has expired, or was signed with another key is no session: `req.session()` gives `{}`. Nothing is kept on the server, so every worker, and every server of several, reads the same session.

| | |
|---|---|
| The cookie | `HttpOnly`, `SameSite=Lax` (`Strict` under `mw.shield({preset: :strict})`), `Secure` in production, `Path=/` |
| Its lifetime | 30 days, written in the cookie and signed with it: `settings(app {session_ttl: 86400})` for a day |
| What it holds | what JSON holds: records, lists, texts, numbers, `true` and `false`, `None`. A symbol comes back as a text |
| Its size | 3,800 bytes at most, signature included (browsers refuse larger cookies): keep ids in it, and the rest in the database |
| Its secrecy | none: it is signed, not encrypted. Never put a secret in it |

A response that reads the session, or writes it, is computed for each request: it is never kept by the [cache of pure responses](/en/docs/requests).

### Sessions kept on the server

```rythme
app("Shop") |> settings({session: {store: :kv ttl: 86400}})
```

With `store: :kv`, the record is kept on the server, in the [key-value store](/en/docs/orm#the-key-value-store) of the application, and the cookie `facile_session` holds only a random id of 128 bits, signed. Nothing else changes in the code: `req.session()`, `with_session` and `clear_session` are the same.

| | In the cookie (`:cookie`, the default) | On the server (`:kv`) |
|---|---|---|
| What the visitor holds | the record, signed | a random id, signed |
| Can the visitor read it | yes: never put a secret in it | no |
| Its size | 3,800 bytes at most | 1 MB at most |
| `clear_session` | deletes the cookie | deletes the cookie and the record: a copy of the cookie opens nothing |
| Several servers | read the same session, with the same key | read the same session when they share the database |
| What it costs | nothing on the server | a read of the store for each request that reads the session, a write for each `with_session` |

- **Where the records are**: in the store of the database of the application, under `facile:session:` followed by the id: the memory of the server with `memory://` (shared by its workers, gone when it stops), Redis, a Nuage DB server, or the table `facile_kv` of SQLite, PostgreSQL, MySQL, MongoDB or a Nuage DB folder. Each expires with the session (`ttl`, in seconds, 30 days when not given; `session_ttl` says the same).
- **The id stays** from one `with_session` to the next. At a login, give the visitor a new one: `with_session(res {user: id} {renew: true})` deletes the record of the old id and writes the session under a new one, so that an id known before the login (planted by someone else, say) opens nothing after it.
- **The logins of [`auth.accounts`](#accounts)** are kept there too: see [Logged out everywhere](#logged-out-everywhere).
- Changing `store` ends the sessions written in the other way: visitors start again with `{}`, and log in again.

### The key

Sessions, logins and reset links are signed with one key: the `APP_KEY` environment variable, 32 bytes or more.

```sh
openssl rand -base64 48      # a key
APP_KEY=... facile serve     # or in the `.env` file next to app.ry, or in your host's settings
```

- **Without `APP_KEY`**, a random key is drawn when the server starts, and a line says so, in development and in production: sessions and logins then stop working at each restart, and two-factor secrets can no longer be read. Under `facile dev` the key is kept from one reload to the next, so that changing a file logs nobody out.
- **Every server** of the same application needs the same key.
- **To change it**, give the new one to `APP_KEY` and the old one to `APP_KEY_PREVIOUS` (several old keys: separated by commas) for as long as the old sessions may last: what the old key signed is still read, what is signed now is signed with the new one.
- The key can also be written in the application, read from wherever you keep it: `settings(app {secret: key previous_secret: [old_key]})`. The setting wins over the variable.
- A key shorter than 32 bytes is refused, with a message that says how to make one.

## Accounts

```rythme
app("Tasks") |> auth.accounts()
```

| Route | Page |
|---|---|
| `GET/POST /register` | creates an account (name, e-mail, password twice), then logs in |
| `GET/POST /login` | logs in, then goes to `?next=` (a path of the site only) or to the home page |
| `POST /logout` | logs out |
| `GET/POST /forgot-password` | sends a link to choose a new password |
| `GET/POST /reset-password?token=…` | chooses the new password |
| `GET /account` | the account: two-factor codes, log out |
| `GET/POST /two-factor` | the code asked after the password, once two-factor codes are on |

The pages are rendered on the server with Facile's views and the [built-in theme](/en/docs/views), in English or in French: they follow `settings(app {lang: "fr"})`. Each is sent `noindex`, with a Content-Security-Policy of its own (the theme, the pages' few rules by their hash, forms that post to the site; no script at all) and `Cache-Control: no-store`, and tells the browser to give its address to no other page (`<meta name="referrer" content="no-referrer">`: the address of a reset page holds its link). Fields are checked, and an invalid form comes back (status `422`) with what was typed, except the passwords, and an error under each field. `facile routes` lists the routes; `api_docs` leaves them out of the API documentation.

`auth.accounts` belongs to the application that is served: an application mounted in another one with `mount` does not bring it.

### In handlers

`req.user()` is the user who is logged in, `Some({id email name admin two_factor created_at updated_at})`, or `None` for a visitor:

```rythme
fn hello(req) = match req.user()
  Some(user) -> "Hello {user.name}"
  None -> "Hello stranger"
end
```

The login cookie is checked and the user's row is read once per request, however many times `req.user()` is called. A response that asks for the user is never kept by the cache of pure responses.

### Guarding routes

Two middlewares, for one route, a group or the whole application:

```rythme
back = app("Back office")
  |> on_get("/" stats)
  |> middleware(auth.admin_required)            # a group: every route under /back

app("Tasks")
  |> auth.accounts({admins: ["me@example.com"]})
  |> on_get("/dashboard" dashboard [auth.login_required])    # one route
  |> mount("/back" back)
  # |> middleware(auth.login_required)          # or the whole application
```

| Middleware | A visitor | A user | An administrator |
|---|---|---|---|
| `auth.login_required` | the login page, then back to the page asked; `401` for a program | passes | passes |
| `auth.admin_required` | the same | `403` | passes |

A request that asks for a page (`Accept: text/html`, what browsers send) is redirected to `/login?next=…`; any other (`Accept: application/json`, `curl`) gets `401` and `{"error": "log in first"}`. Around the whole application, the pages where one logs in (`/login`, `/register`, `/forgot-password`, `/reset-password`, `/two-factor`) stay open, and so do Facile's own files (`/_facile/...`: the theme of these pages). Everything else asks for a login, the static files of `assets` and the paths without a route included: give the middleware to a group (`mount`) when part of the site, or its style sheets, must stay public.

### The users

Users are rows of the table `users`, in the [database](/en/docs/orm) of the application. The table is created when the server starts (and completed, if a later version adds a column). `auth.users` is its model: query it like any [model](/en/docs/orm).

```rythme
fn admins(req) = auth.users |> where(:admin true) |> order_by(:email) |> db.all

app("Tasks")
  |> auth.accounts()
  |> on_get("/admins" admins [auth.admin_required])
  |> resource("/api/users" auth.users [:list :show])
```

| Field | |
|---|---|
| `id` | the key |
| `email` | unique, in lowercase: what the user logs in with |
| `name` | shown in the pages |
| `admin` | `true` for an administrator: `auth.admin_required` lets it through |
| `two_factor` | `true` once the user turned two-factor codes on; set it back to `false` for a user who lost their phone |
| `created_at`, `updated_at` | as for every model |

`admin_panel(app {models: [auth.users]})` lists the users in the [admin panel](/en/docs/admin), where an administrator makes someone an administrator.

The table has three more columns, which the model does not know: the hash of the password, the two-factor secret (encrypted) and the version of the sessions. No record, no JSON, no filter (`?password_hash=…`), no sort and no search made from `auth.users` can read them. `db.sql`, which runs the SQL you write, can.

Accounts made by code go through the rules of the sign-up page:

```rythme
fn seed()
  auth.create_user({email: "me@example.com" name: "Me" password: unwrap_or(env("ADMIN_PASSWORD") "change me now") admin: true})
end

app("Tasks") |> auth.accounts({registration: false}) |> on_start(seed)
```

- `auth.login({email password code})` and `auth.logout()` log in and out from a handler, for an API in JSON, with the rules of the login page.
- `auth.create_user({email name password admin})` gives `Ok(user)`, or `Err({status: 422 error fields: {email: "This address already has an account"}})`.
- `auth.set_password(id password)` (or `auth.set_password(user password)`) gives the user a new password: its sessions and reset links end.
- `auth.logout_everywhere(user)` (or its id) logs the user out of every device, its password kept (see [Logged out everywhere](#logged-out-everywhere)).
- The addresses of `admins: [...]` are administrators as soon as they sign up or log in. Another user becomes one when its `admin` is set: `db.update(auth.users id {admin: true})`.
- A row inserted with `db.insert(auth.users {...})` has no password: its owner chooses one with the forgotten-password page.

### Options

```rythme
app("Tasks") |> auth.accounts({
  prefix: "/auth"                 # /auth/login, /auth/register...
  home: "/dashboard"              # after logging in, without ?next=
  name: "My tasks"
  url: env("APP_URL")
  admins: ["me@example.com"]
  mailer: send_reset
})
```

| Option | Default |
|---|---|
| `prefix: "/auth"` | the routes at the root (`/login`) |
| `home: "/dashboard"` | `/`, where users go after logging in without `?next=` |
| `name: "My tasks"` | the application's name: the title of the pages, and the name shown by authenticator apps |
| `url: "https://example.com"` | `APP_URL`, then the `Host` of the request: the address written in e-mailed links |
| `secret: key`, `previous_secret: [old_key]` | `APP_KEY` and `APP_KEY_PREVIOUS` (see [The key](#the-key)) |
| `registration: false` | visitors can sign up |
| `two_factor: false` | users can turn on two-factor codes |
| `admins: ["me@example.com"]` | no administrator |
| `session_ttl: 86400` | 30 days: how long a login lasts, in seconds |
| `throttle: {attempts: 5 minutes: 15}` | 5 failures per account and address, then 15 minutes |
| `mailer: fn(link) ...` | prints the link in the terminal while developing |
| `hasher: :fast_for_tests` | `:argon2id` (see [In tests](#in-tests)) |

Options are checked when the application is written: an unknown one, or one of the wrong kind, stops `facile check` with what to write instead.

### Sending the reset e-mail

`mailer` is a function of yours that receives `{url user}`: the link, valid for one hour and one use, and the user who asked for it.

```rythme
fn send_reset(link)
  http_post("https://mail.example.com/send" to_json({to: link.user.email subject: "Your new password" text: link.url}))
end

app("Tasks") |> auth.accounts({mailer: send_reset url: "https://tasks.example.com"})
```

- Without `mailer`, `facile dev` prints the link in the terminal; in production nothing is sent, and a line on the error output says so.
- Give `url` (or set `APP_URL`) in production: otherwise the link is written with the `Host` header of the request, which anyone can write.
- The forgotten-password page gives the same answer whether the address has an account or not, and when the mailer fails (its error goes to the terminal).

### Two-factor codes

On their account page, a user adds the key shown to an authenticator app (Google Authenticator, 1Password, Bitwarden, any app that knows TOTP, RFC 6238: the key is also a link, `otpauth://…`, that such apps open), then types the code it shows. From then on, each login asks for a code after the password. Turning the codes off takes a code too. An administrator can turn them off for a user who lost their phone: `db.update(auth.users id {two_factor: false})`.

### Logged out everywhere

A lost phone, a shared computer: the account page has a button **Log out of every device**, and `auth.logout_everywhere(user)` does the same from code (an administrator's page, a change of e-mail):

```rythme
fn end_everything(req) = match auth.logout_everywhere(unwrap(req.user()))
  Ok(_) -> redirect("/login")
  Err(e) -> problem(500 e.error)
end

app("Tasks")
  |> auth.accounts()
  |> on_post("/security/everywhere" end_everything [auth.login_required])
```

Every login of the user ends at its next request, on every device: the version of its sessions changes, as with a new password, and its password stays. `Ok(user)`, or `Err({status: 404 ...})` for an id that is no user.

With `settings(app {session: {store: :kv}})`, each login is also kept in the key-value store: the cookie `facile_user` holds a random id, signed, the store holds the user it logs in (under `facile:login:`) and the list of the logins of each user (under `facile:logins:`). Logging out deletes the login, so a copy of its cookie opens nothing; a new password and `auth.logout_everywhere` delete them all.

### How it protects you

- **Passwords** are hashed with Argon2id, with OWASP's parameters (19 MiB of memory, 2 passes), each with its own salt; 8 characters at least, 1,024 bytes at most. An address without an account takes as long to refuse as a wrong password, so response times do not tell which addresses have an account.
- **Guessing**: failed logins and requests for a reset link are counted per account and client address, wrong two-factor codes per account. After 5 failures the next tries are refused for 15 minutes, even right ones: `429`, with `Retry-After`. A success forgets the failures. The address is the one `req.ip()` gives: behind a proxy, set [`client_ip`](/en/docs/security). The counters live in the [key-value store](/en/docs/orm#the-key-value-store) of the application's database (a Nuage DB server's store, Redis, or the table `facile_kv` of an SQL database, of MongoDB or of a Nuage DB folder), under `facile:throttle:` followed by a digest (no address is written there), and each ends with its 15 minutes: several instances behind a load balancer that share the database count together. With `memory://` they are in the memory of the server, shared by its workers, and gone when it stops. A login without a failure before it costs one read of the store; `kv.clear()` forgets the counts with the rest.
- **Logins** are signed cookies (`facile_user`: `HttpOnly`, `SameSite=Lax`, `Secure` in production). They hold the user's id and the version of its sessions, nothing else; with sessions kept on the server, a random id. Changing the password, or `auth.logout_everywhere`, ends every login of the user, on every device.
- **Reset links** are signed, last one hour, and work once: choosing the new password ends the link with the sessions.
- **Two-factor secrets** are encrypted in the database with XChaCha20-Poly1305, with a key derived from `APP_KEY` (not the one that signs) and bound to the user's row: copied to another row, a secret does not open.
- **Forms** sent by another site are refused (`403`), the way [`mw.csrf`](/en/docs/security) refuses them, with or without the shield. `?next=` only takes a path of the site.
- **Installed applications**: with [`pwa`](/en/docs/views), the service worker keeps no copy of the pages of the accounts (every route `auth.accounts` adds, by its exact path): they always come from the network, so the account page of one user is never shown from a cache to the next. Your own pages that show the user are kept like any page, for when the network is down: list them in `pwa(app {network_only: [...]})` to keep them out.
- **Logs**: nothing prints a password, a hash or a secret; in Rust, `Debug` of a user shows `<redacted>` in their place.

Hashing a password is slow on purpose: tens of milliseconds, during which the worker that answers does nothing else. The counts above bound what one address can ask for; put `mw.shield()` (or `mw.rate_limit`) in front of the application too.

### In tests

The tests written in Rythme and run by `facile test` need nothing: passwords are hashed with almost no work there, and `client.login({email: "ada@example.com"})` logs a user in without the login page (see [Testing](/en/docs/testing#cookies-sessions-and-logins)).

For tests that call a server of yours from outside, Argon2id would make each login slow. `hasher: :fast_for_tests` hashes with almost no work:

```rythme
fast = env("TESTS") == Some("1")

app("Tasks") |> auth.accounts({hasher: if fast then :fast_for_tests else :argon2id})
```

```sh
TESTS=1 facile dev     # the server your tests call
```

It is refused in production (`facile serve`): the application does not load, and says why. Hashes made with the real parameters are still checked with it.

## Next

- [Security](/en/docs/security): the shield in front of every request, and the client's address behind a proxy.
- [Middlewares](/en/docs/middlewares): your own, for one route, a group or the application.
- [Admin panel](/en/docs/admin): the users, and your models, managed in the browser by the administrators.
- [ORM](/en/docs/orm): querying `auth.users`.
