# Views and SEO

A view is built with functions named after the HTML elements. The server renders it as finished HTML.

## Elements

```rythme
fn card(product) = article({class: "card"} [
  img({src: product.image alt: product.name loading: "lazy"})
  h2(product.name)
  p({class: ["price" if product.sale then "sale" else ()]} ["{product.price} €"])
  a({href: "/products/{product.id}"} "See")
])
```

- `tag()`, `tag(children)`, `tag(attributes)`, `tag(attributes children)`; a lone text is a child (`h2("Title")`);
- one child needs no list: `div({class: "card"} h3(name))`. A space separates the arguments: in `page({title: "Home"} [h1("Hello")])` the list is the second one, while `xs[0]`, without a space, is an index;
- children are texts, views, numbers, and lists (flattened); `()` and `None` give nothing;
- a `true` attribute is written alone (`disabled`), `false` or `()` is not written, a list of classes is joined, a record `style: {color: "red"}` becomes CSS;
- texts are **always escaped**: `raw("<b>...</b>")` writes HTML as it is (only yours);
- `h("input" {...})` gives any element; the common ones have their function (`div`, `span`, `p`, `a`, `h1`...`h6`, `ul`, `ol`, `li`, `nav`, `header`, `footer`, `main`, `section`, `article`, `aside`, `button`, `img`, `form`, `label`, `table`...).

A view is just a value: a function may return one, a list may hold some, `map` makes them.

## Whole pages

```rythme
fn home(req) = page({
  title: "Shop — home"
  description: "Handmade products."
  lang: "en"
  url: "https://shop.com/"
  image: "https://shop.com/og.png"
  css: ["/static/site.css"]
  js: ["/static/site.js"]
  json_ld: {"@context": "https://schema.org" "@type": "Store" name: "Shop"}
  alternates: {en: "/" fr: "/fr/"}
} [
  header(nav(a({href: "/"} "Home")))
  main([h1("Welcome")])
])
```

`page` writes the whole `<head>`: title, description, canonical URL, Open Graph, Twitter card, JSON-LD, `hreflang`, icon, stylesheets. It adds Facile's base stylesheet (`base_css: false` to do without) and the islands' script when the page holds some. Also useful: `icon: "/favicon.svg"` (Facile's without it), `noindex: true` and `nofollow: true` to keep a page out of search engines (or `robots: "..."` written by hand), `theme_color`, `manifest`, `head: [...]`, `body_class`, `status`.

A setting `page` does not know stops the page with the nearest one: `` `twiter` is not a setting of `page`: did you mean `twitter`? `` (a mistake in a handler is said by the response, in development; in a page made when the application loads, by `facile check`).

### Search engines and social networks

```rythme
fn article(req) = page({
  title: "Our oak chair"
  description: "Solid oak, made to last fifty years."
  url: "/blog/oak-chair"
  image: "/images/oak-chair.jpg"
  type: "article"
  alternates: {en: "/blog/oak-chair" fr: "/fr/blog/chaise-en-chene"}
} [h1("Our oak chair")])

app("Acme")
  |> on_get("/blog/oak-chair" article)
  |> settings({title_template: "%s · Acme" base_url: "https://acme.example" site_name: "Acme" locale: "en_US" twitter: "@acme"})
```

| Setting | Writes |
|---|---|
| `title` | `<title>`, `og:title`, `twitter:title` |
| `description` | `<meta name="description">`, `og:description`, `twitter:description` |
| `url` (or `canonical`) | `<link rel="canonical">`, `og:url` |
| `image` | `og:image`, `twitter:image`, and a large Twitter card |
| `type` | `og:type` (`"website"` without it; `"article"`, `"product"`...) |
| `site_name` | `og:site_name` |
| `locale` | `og:locale` (`"en_US"`, `"fr_FR"`) |
| `twitter` | `twitter:site`: the account of the site (`"@acme"`; the `@` is added when missing) |
| `title_template` | the `<title>`, with `%s` replaced by the page's title: `"%s · Acme"` gives `Our oak chair · Acme`; Open Graph and Twitter keep the title alone. `title_template: false` leaves one page without it |
| `base_url` | the address of the site: the canonical URL, the image and the addresses of `alternates` that are paths become absolute (`https://acme.example/blog/oak-chair`); a whole address stays as it is |
| `alternates`, `json_ld`, `noindex`, `nofollow`, `robots` | `hreflang`, structured data, `<meta name="robots">` |

`title_template`, `base_url`, `site_name`, `locale` and `twitter` given to `settings(app {...})` are those of every page; a page that gives one says otherwise for itself. A wrong value (a template without `%s`, a `base_url` that is not an `http://` or `https://` address) is said when it is written.

### CSS in the page: `style`

```rythme
fn home(req) = page({title: "Acme" theme: true style: ":root \{ --accent: #e11d48; --radius: 6px }"} [h1("Acme")])
```

`style:` (a text, or a list of texts) is written in a `<style>` of the head, after the stylesheets, for a few rules of one page; a site-wide stylesheet is better served as a file (`css: ["/static/site.css"]`), kept by browsers from one page to the next. In a text of Rythme a brace is written `\{`. The CSS cannot hold `</style`.

## The built-in theme

```rythme
fn home(req) = page({title: "Acme" description: "Furniture made simple." theme: true} [
  section({class: "hero"} [
    h1("Furniture, made simple")
    p("Oak, steel and a little bit of Rythme.")
    div({class: "row" style: {"justify-content": "center"}} [
      a({class: "button" href: "/shop"} ["Visit the shop"])
      a({class: "button ghost" href: "/about"} ["About us"])
    ])
  ])
  div({class: "grid"} [
    div({class: "card"} [h3("Chairs") p({class: "muted"} "From 49 €")])
    div({class: "card"} [h3("Tables") p({class: "muted"} "From 199 €")])
    div({class: "card"} [h3("Lamps") p({class: "muted"} "From 29 €")])
  ])
])
```

`theme: true` gives the page a small theme (about 4 kB): readable typography, buttons, forms, tables, and a light or dark mode that follows the visitor's system settings. Plain HTML already looks good, and a few classes cover common layouts:

| Class or element | Look |
|---|---|
| `header`, `nav`, `footer` | a row of items; the header has a bottom border, the footer a top border |
| `.hero` | a large centered introduction, for the top of a home page |
| `.card` | a box with a border and rounded corners |
| `.grid` | a responsive grid: as many columns as fit (at least 15rem each) |
| `.row` | items side by side, wrapping on small screens |
| `.stack` | children spaced vertically |
| `.center` | centered text |
| `.muted` | grey, secondary text |
| `button`, `.button` | a rounded button in the accent colour; `.button` makes a link look like one |
| `.ghost` | a transparent button with a border, for secondary actions |
| `input`, `select`, `textarea`, `label` | full-width fields with a focus ring |
| `table` | full width, with lines between rows |

- `theme: :light` and `theme: :dark` choose the mode for the visitor.
- `settings(app {theme: true})` (or `:light`, `:dark`) turns the theme on for every page of the application; a page leaves it with `theme: false`.
- Any other name (`theme: "sepia"`) is your own: it is written in `<html data-theme="sepia">` for your stylesheets, as before.

The theme is off by default: a page that asks nothing keeps the base stylesheet. It is served as a stylesheet of its own, in place of the base one, under a name that changes with its content (`/_facile/theme.983e097bc8.css`): browsers load it once and keep it for a year. `/_facile/theme.css` gives the same file under a name that does not change.

### Changing the colours

The theme is built on CSS variables. Write yours over them in your own stylesheet, which `page` links after the theme:

```css
/* public/site.css, linked with `css: ["/static/site.css"]` */
:root { --accent: #e11d48; --radius: 6px; }
```

| Variable | Role |
|---|---|
| `--bg`, `--fg` | background and text colours |
| `--muted` | secondary text |
| `--line` | borders |
| `--card` | background of cards, fields and code blocks |
| `--accent`, `--accent-fg` | buttons and links, and the text on buttons |
| `--radius` | corner radius of cards |
| `--font`, `--mono` | the text and code fonts |

The dark mode redefines `--bg`, `--fg`, `--muted`, `--line`, `--card` and `--accent`.

## Faster page changes

Three settings make going from one page of the site to the next feel like an application, without JavaScript to write:

```rythme
fn layout(title content) = page({
  title: title
  transitions: true  # the next page fades in, like an application
  prefetch: :hover   # and is loaded while the pointer rests on its link
} content)
```

- `transitions: true`: the browser fades from one page to the next, and an element with the same `view-transition-name` (CSS) on both pages moves to its new place (the View Transitions API). Nothing happens in browsers without it, nor for visitors who prefer reduced motion.
- `prefetch: :hover`: the page a link leads to is loaded while the pointer rests on it (or the link gets the focus), so it shows at once when clicked. `:press` waits for the press, `:visible` loads the links as soon as they are on screen. Same-site links only; links with `rel="nofollow"` or `download`, or inside an element with `data-no-prefetch`, are left alone.
- `prerender: :hover` (or `:press`, `:visible`): the same, with the next page also run and painted in the background where the browser can (Chrome, Edge). Keep it for pages without side effects when they load.

The pages loaded this way are often already in Facile's cache of pure responses: a prefetch costs the server next to nothing.

## An installable application (PWA)

One line makes the application installable on phones and computers, and usable offline:

```rythme
app("Tasks")
  |> on_get("/" home)
  |> pwa({name: "My tasks" short_name: "Tasks" theme_color: "#6d4aff" background_color: "#0b0b12"})
```

- The server serves the web app manifest at `/manifest.webmanifest` and a service worker at `/sw.js`; every `page` links them, with the theme colour, the home screen title and the Apple touch icon, and registers the worker. A page stays out of it with `pwa: false`.
- Offline: the start page, Facile's stylesheets, the icons, and the islands' runtime with your components when the application has some (with the 3D module when a component draws a [scene](/en/docs/3d)), are downloaded at installation. Pages come from the network first, then from the cache when the network is down (the start page when the page was never visited); the other files come from the cache at once and are refreshed behind. The REST APIs of `resource`, the health check, the metrics, the [admin panel](/en/docs/admin) and the pages of the [accounts](/en/docs/authentication) (`/login`, `/register`, `/account`, the reset link... under their `prefix`) always come from the network: no copy of them is kept.
- A new version of the application (another Facile, another manifest, a stylesheet or a script of the served folders that changed) replaces the old caches.
- Without icons, Facile's are used. Your own (at least a 192×192 and a 512×512 PNG among your static files): `icons: [{src: "/static/icon-192.png" sizes: "192x192"} {src: "/static/icon-512.png" sizes: "512x512"} {src: "/static/icon-maskable.png" sizes: "512x512" purpose: :maskable}]`.
- While you develop, the worker serves the files other than pages from its cache and refreshes them behind: a stylesheet you just changed shows at the second reload (or tick *Update on reload* in the browser's developer tools).
- Browsers only install an application served over HTTPS (or `localhost`). On a phone, open the site, then *Add to Home Screen* (Safari's share menu) or *Install app* (Chrome's menu).

| Option | Effect |
|---|---|
| `name`, `short_name`, `description` | the name (the application's without it), the name under the icon, what it does |
| `theme_color`, `background_color` | the colour of the status bar, and of the screen shown while it starts |
| `icons: [{src sizes type purpose}]` | the icons; a `180x180` PNG, without transparent corners, is the one of the home screen of an iPhone (else the largest); `type` is read from the file's name, `purpose` is `:any` or `:maskable` |
| `start_url` | the page the icon opens (`"/"` without it) |
| `display` | `:standalone` (without it), `:fullscreen`, `"minimal-ui"` or `:browser` |
| `scope`, `id`, `orientation`, `lang`, `dir`, `categories: [...]` | the other fields of the manifest |
| `shortcuts: [{name url short_name description icons}]` | the pages a long press on the icon opens; `name` and `url` are required |
| `screenshots: [{src sizes type form_factor label}]` | the pictures of the installation's window; `src` and `sizes` are required, `form_factor` is `:narrow` (a phone) or `:wide` (a computer) |
| `offline` | the page shown when a page was never visited and the network is down (the start page without it) |
| `precache: [...]` | more addresses to download at installation (your stylesheet, a font); each one must exist: a missing file cancels the installation |
| `network_only: [...]` | more path prefixes that always go to the network |

A site in several languages writes the language in the start page like a parameter of a route, `start_url: "/:lang/"`: each language then has its manifest (`/fr/manifest.webmanifest`), linked by the pages whose `lang` is `fr`, and the installed application opens in the language of the page it was installed from.

## The Content-Security-Policy of a page

With `mw.shield()` or `mw.security_headers()`, every response is sent with a Content-Security-Policy that only lets the site's own scripts run: nothing written in a page, nothing from another site. What `page` writes itself (the speculation rules of `prefetch` and `prerender`, the registration of the service worker) is allowed **by its SHA-256 hash, in the policy of that page only**:

| Allowed | Blocked |
|---|---|
| the files of your own site (`/static/site.js`, images, fonts) | scripts from other sites |
| what `page` writes for its settings, and the `<script>` you write in `head: [...]`, by their hash | any other inline script, even slipped into the page |
| your islands' WebAssembly | inline event handlers such as `onclick="..."` |

Even if an attacker managed to slip some HTML into a page, their script would not run. The other responses keep the policy written once for all of them, and a page that writes nothing inline costs nothing more.

**Styles.** The policy of the shield allows inline styles (`style-src 'self' 'unsafe-inline'`): the `style` attributes a view writes (`div({style: {color: "red"}} ...)`), those the islands change, and the `<style>` of templates and of `raw` HTML work as they are. CSS cannot run code; what an attacker could slip in is escaped text. A stricter policy (`mw.shield({csp: "...; style-src 'self'; style-src-attr 'unsafe-inline'; ..."})`, as Paquets writes it) gets, in each page, the hash of every `<style>` `page` writes itself (`style:`, `transitions`, those of `head: [...]`); `<style>` written elsewhere is then blocked.

A script of your own in the head of a page is allowed the same way (only yours: `raw` is never used for what a visitor wrote):

```rythme
fn home(req) = page({title: "Home" head: [raw("<script>document.documentElement.classList.add('js')</script>")]} [
  h1("Hello")
])
```

To use a file from another site, the simplest is to download it among your static files. If you really need another source, `with_csp` adds it to the policy of one response, directive by directive:

```rythme
fn home(req) = page({title: "Home" css: ["https://fonts.googleapis.com/css2?family=Inter"]} [h1("Hello")])
  |> with_csp("style-src https://fonts.googleapis.com; font-src https://fonts.gstatic.com")
```

More in [Security](/en/docs/security).

## Markdown

```rythme
guide = unwrap_or(read("docs/guide.md") "")

fn guide_page(req) = page({title: "Guide"} markdown(guide))
```

`markdown(text)` renders headings (with anchors), emphasis, code (Rythme code is colored), links, images, lists, quotes and tables. HTML written in the text is shown as text. `toc(text)` gives the headings for a table of contents, `highlight(code)` colors Rythme code.

> A file read at the top level of the application (`guide = read(...)`) is read **once**, at startup: the pages that show it stay pure and use the cache.

## Templates in files

Views are functions of Rythme. Pages already written in Jinja's language, or written by someone who knows it, can stay files: `template(name values)` renders a file of the folder `templates/`, next to `app.ry`, with [minijinja](https://docs.rs/minijinja), the language of Jinja.

```text
app.ry
templates/
  base.html
  tasks.html
  parts/task.html
```

```html
<!-- templates/base.html -->
<!doctype html>
<html lang="en">
<head><title>{% block title %}{{ title }}{% endblock %} · Tasks</title></head>
<body>{% block body %}{% endblock %}</body>
</html>
```

```html
<!-- templates/tasks.html -->
{% extends "base.html" %}
{% block body %}
<h1>{{ title }} ({{ tasks|length }})</h1>
<ul>
{% for task in tasks %}  <li>{% include "parts/task.html" %}</li>
{% endfor %}</ul>
{% endblock %}
```

```html
<!-- templates/parts/task.html -->
{{ loop.index }}. {{ task.title }}{% if task.done %} ✓{% endif %}
```

```rythme
tasks = model("tasks" {title: :text done: field(:bool {default: false})})

fn list(req) = template("tasks.html" {title: "Tasks" tasks: db.all(tasks)})

app("Tasks") |> models([tasks]) |> on_get("/tasks" list)
```

- **The language** is Jinja's: `{{ value }}`, `{% for %}` (with `loop.index`, `loop.first`...), `{% if %}`, `{% set %}`, filters (`upper`, `length`, `join`, `default`, `replace`...), `{% extends %}` and `{% block %}`, `{% include %}`, `{% macro %}` and `{% import %}`. The names are those of the files, from `templates/`: `"parts/task.html"`.
- **The values** are a record: texts, numbers, `true` and `false` (written `True` and `False`, as in Jinja), lists, records (`task.title`), `Some(x)` is `x`, `None` is none (`{% if note is none %}`). A view given is written as HTML: `template("card.html" {badge: strong("admin")})`.
- **Escaped.** In the files whose name ends with `.html`, `.htm` or `.xml`, every value is escaped (`<`, `>`, `&`, quotes, `/`): `"<script>"` is shown, never run. `{{ html|safe }}` writes HTML you trust as it is. The other files (`.txt`) are written as they are.
- **The result is a view.** A handler that returns it answers HTML (`text/html`); a page can hold it, and then gives it its `<head>`, its SEO and its Content-Security-Policy: `page({title: "Tasks"} [template("parts/list.html" {tasks: rows})])`. A whole document written by a template and returned by a handler gets the policy of the shield as it is: keep its scripts in files of `assets`.
- **Read once.** Every file of `templates/`, subfolders included, is read and compiled when the application loads; the workers share them. A mistake of the language stops `facile check`, `facile serve` and `facile dev` with the file and the line (`templates/base.html, line 2: syntax error: ...`). A mistake while a page is made (the field of an undefined value, a name that is no file) answers `500` with the file and the line. `facile dev` starts again when a file of `templates/` changes, is added or is removed.
- **Kept like any page.** Rendering reads no file: a page made from a template is kept by the [cache of pure responses](/en/docs/requests) when its values come from the path and the query only, and computed for each request when they come from the request, the session, the database or the clock, like any response.

As in Jinja, the last line break of a file is not written; a file that is not UTF-8 text (an image kept there) is left aside. minijinja is in `facile` by default (the feature `templates`, about 1.4 MB of the binary); a `facile` built with `--no-default-features` without it reads no folder, and `template` says how to install it.
