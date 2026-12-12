# Venir de Paquets

Facile fait ce que fait [Paquets](https://github.com/maxlestage/Paquets), avec l'application écrite en Rythme plutôt qu'en Rust : une valeur construite par des fonctions (`app("Boutique") |> on_get("/" accueil)`), là où Paquets a des méthodes sur `App`. Cette page donne les noms de l'un dans l'autre, puis les différences qui restent, une ligne chacune.

## Les noms

| Paquets | Facile |
|---|---|
| `App::new()`, `app.run().await` | `app("Boutique")`, la dernière ligne d'`app.ry` ; `facile serve` la lance |
| `app.get(chemin, handler)`, `.post`, `.put`, `.patch`, `.delete`, `.head`, `.options`, `.all`, `.route(methode, ...)` | `on_get(app chemin handler)`, `on_post`, `on_put`, `on_patch`, `on_delete`, `on_head`, `on_options`, `on_any`, `route(app :get chemin handler)` |
| `Router::new()`, `app.mount(prefixe, router)` | une application sous un préfixe : `mount(app "/admin" admin)` |
| `app.middleware(m)` ; `handler.with(m)` pour une route | `middleware(app m)` ; `on_get(app chemin handler [m])` |
| `req.param("id")`, `req.param_as::<i64>("id")` | `req.params.id`, `parse_int(req.params.id)?` (`400` quand ce n'est pas un nombre) |
| `req.query("q")`, `req.query_as::<T>()` | `get(req.query "q")` : un enregistrement de textes |
| `req.header(nom)`, `req.cookie(nom)` | `req.header(nom)`, `req.cookie(nom)` : `Some(texte)` ou `None` |
| `req.json::<T>()`, `req.form::<T>()`, `req.text()`, `req.bytes()` | `req.json()` (`Ok(valeur)` ou `Err(message)`), `req.form()` (un enregistrement de textes), `req.body()`, `req.bytes()` (une liste d'octets) |
| `req.multipart()` | `req.multipart()` : `Ok({fields files})`, chaque fichier avec `save(chemin)`, `bytes()` et `body()` |
| `ClientIp`, `ClientIpSource::heroku()` | `req.ip()`, `settings(app {client_ip: :heroku})` |
| `req.state::<T>()`, `app.state(valeur)` | une valeur en haut d'`app.ry` (elle ne change jamais), ou le stockage clé-valeur `kv` (partagé par les workers) |
| `req.db()` | `db.all(requete)`, `db.insert(modele enregistrement)`... partout où le code s'exécute |
| `res::status(s).json(v)`, `(StatusCode, corps)` | `json(v s)`, `"texte" \|> status(s)` |
| `Redirect::to(url)`, `see_other`, `temporary`, `permanent` | `redirect(url 302)`, `redirect(url)` (303), `redirect(url 307)`, `redirect(url 301)` |
| `res::file(chemin)`, `res::download(chemin, nom)` | `send_file(chemin)`, `send_file(chemin {download: nom})` |
| `.header(nom, valeur)`, `.cookie(...)`, `.clear_cookie(nom)` | `with_header(res nom valeur)`, `with_cookie(res nom valeur options)`, `with_cookie(res nom "" {max_age: 0})` |
| `Error::not_found(msg)`, `Error::forbidden(msg)`, `Error::new(statut, msg)` | `Err(:not_found)`, `Err(:forbidden)`, `problem(statut msg)` |
| `app.on_error(\|err\| ...)` | `on_error(app fn(req statut message))` : il reçoit aussi la requête |
| `app.fallback(handler)` | `not_found(app handler)` |
| `app.static_dir(prefixe, dossier)` | `assets(app prefixe dossier)` |
| `Page::new(titre).description(...).body(...)` | `page({title description} contenu)` : un seul enregistrement de réglages |
| `.stylesheet(href)`, `.style(css)`, `.plain()` | `css: [href]`, `style: css`, `theme: false` (par défaut) et `base_css: false` |
| `Seo::new().canonical().image().og_type().site_name().title_template().base_url().locale().twitter()` | les réglages de `page` : `url`, `image`, `type`, `site_name`, `title_template`, `base_url`, `locale`, `twitter` ; pour toutes les pages, `settings(app {...})` |
| `paquets::THEME` | `/_facile/theme.css`, ou `theme: true` |
| `req.render(nom, contexte)` | `template(nom valeurs)` |
| `island("compteur", props, compteur)` | `island(compteur.component props)`, le composant écrit en Rythme dans `client/compteur.ry` |
| `#[derive(Model)]`, `app.model::<T>()` | `taches = model("taches" {...})`, `app |> models([taches])` |
| `app.api::<T>(chemin)` | `resource(app chemin modele)` |
| `app.database(url)`, `app.nuage(...)` | `database(app url)`, `nuage(app "data")` |
| `app.migrate(...)`, `app.seed(...)`, `app.on_start(hook)` | `migrations(app [...])`, `seed(app fonction)`, `on_start(app fonction)` |
| `app.security(paquets::shield(...))` | `middleware(app mw.shield({...}))` |
| `middleware::timeout(d)`, `concurrency_limit(n)`, `compress()`, `decompress()` | `mw.timeout(secondes)`, `mw.concurrency(n)`, `mw.compress()` (Brotli ou gzip), `mw.decompress()` |
| Les corps en flux et les Server-Sent Events de Vitesse | `stream(etat etape)`, `on_sse(app chemin handler)`, `sse.publish(salon evenement)`, `sse.stream(etat etape)` |
| `app.port(n)`, `app.workers(n)`, `app.quiet()`, `app.body_limit(n)` | `settings(app {port: n workers: n quiet: true body_limit: n})` |
| `app.pwa(...)`, `app.health()`, `app.metrics()`, `app.api_docs(...)`, `.doc(Operation::new(...))` | `pwa(app {...})`, `health(app)`, `metrics(app)`, `api_docs(app titre)`, `describe(app methode chemin {...})` |
| `app.auth(Auth::new())`, `login_required`, `req.user()` | `auth.accounts(app {...})`, `auth.login_required`, `req.user()` |
| `app.admin(Admin::new())` | `admin_panel(app {...})` |
| `req.session()`, des sessions dans un stockage | `req.session()`, `with_session(res enregistrement)` ; sur le serveur avec `settings(app {session: {store: :kv}})` |
| `app.ws(chemin, handler)` | `on_ws(app chemin handler)` |
| `app.test().await`, `client.get(uri).await` | `facile test`, et dans `tests/*_test.ry` : `client.get(chemin)` |
| `paquets new`, `dev`, `routes`, `make:*`, `db:migrate`, `db:seed`, `nuage create` | `facile new` (une page ; `--full` pour davantage), `dev`, `routes`, `make:*` (ou `add`), `db:migrate`, `db:seed`, `nuage create` (et `check`, `test`, `db:status`, `deploy`, `reference`) |

## Ce qui n'est pas pareil par défaut

- **Le bouclier ne se met pas tout seul** : `middleware(app mw.shield())` l'active (`facile new` l'écrit, dans chaque application) ; sans lui, aucun en-tête de sécurité n'est envoyé.
- **Pas de journal des requêtes** sans `middleware(app mw.logger())` ; `settings(app {quiet: true})` fait taire aussi la ligne de démarrage.
- **Pas de thème** sans `theme: true` (ou `settings(app {theme: true})`) : une page reçoit la feuille de style de base de Facile.
- **`public/` n'est pas servi tout seul** : `assets(app "/static" "public")` le sert (`facile new --full` l'écrit, sous `/static`).
- **Le plus gros corps fait 8 Mio** (Paquets : 2 Mio) : `settings(app {body_limit: 2097152})`.
- **La limite de débit du bouclier est de 300 requêtes par minute et par adresse** (Paquets : 20 par seconde, par rafales de 100) : `mw.shield({rate_limit: {per_second: 20 burst: 100}})` donne celle de Paquets.
- **`redirect(url)` est un `303`** (le `Redirect::to` de Paquets est un `302`).
- **Les cookies sont `Secure` en production** (`facile serve`) et sur le HTTPS du serveur lui-même, pas sous `facile dev` en HTTP simple.
- **`DATABASE_URL` l'emporte sur `database(app ...)`** (dans Paquets, le code l'emporte) ; `NUAGE_URL` l'emporte sur les deux.
- **Un nouveau dépôt est sur la branche `main`** (Paquets : `master`) ; sa CI fusionne les branches vertes dans la branche par défaut.
- **Les métriques s'appellent `facile_...`** (`facile_requests_total`), pas `paquets_...`.
- **Les sessions sont un cookie signé par défaut**, de 3,8 ko au plus, lisible par le visiteur ; `settings(app {session: {store: :kv}})` les garde sur le serveur.
- **La langue** : les textes de Facile sont en anglais sauf si `settings(app {lang})`, `--lang` ou la locale de l'environnement disent autre chose (voir [Routes](/docs/routes#la-langue)).

## Statuts et formats

- **Un champ qui enfreint une règle donne `422`** avec `fields` (Paquets : `400`).
- **Un champ que le modèle n'a pas est refusé avec `422`** (Paquets l'ignore).
- **Un id qui n'en est pas un, dans une `resource`, donne `404`** (`GET /api/taches/abc` ; Paquets : `400`).
- **Les robots d'attaque et les chemins qu'ils sondent reçoivent `404`** (Paquets : `403`).
- **Les refus sont `{"error": "..."}`** sans `code` ni `request_id` ; `mw.shield({error_format: :problem})` écrit le problem+json de Paquets.
- **Une tête de requête de plus de 16 ko donne `431`** (Paquets : `400`).
- **Un handler qui échoue répond `{"error":"internal error"}`** en production.

## Ce qui marche autrement

- **La politique du bouclier permet les styles en ligne** (`'unsafe-inline'`), envoie `X-Frame-Options: SAMEORIGIN`, et HSTS en production seulement.
- **Une vue ne se fond pas dans le SEO de sa page** : construisez l'enregistrement des réglages dans une fonction de mise en page.
- **Les formulaires et les paramètres d'adresse sont des enregistrements de textes** : pas de `400` typé, convertissez avec `parse_int(...)?` ou vérifiez avec `db.validate`.
- **`with_header` remplace un en-tête du même nom** (sauf `set-cookie`) ; Paquets a aussi `append_header`.
- **Les fichiers nommés dans l'application sont lus depuis son dossier**, d'où que `facile` ait été lancé (Paquets : le dossier courant).
- **Les réponses de `mw.idempotency` sont gardées dans la mémoire d'un serveur** ; `{store: :kv}` les partage par la base.
- **Les messages WebSocket font 1 Mio au plus par défaut** (Paquets : 16 Mio) : `on_ws(app chemin handler {max_message: ...})`.
- **Les îlots partagent un seul runtime WebAssembly**, l'interpréteur de Rythme, d'environ 1,5 Mo compressé avec Brotli, chargé une fois (un compteur de Paquets pèse environ 37 ko : ses îlots sont compilés depuis Rust).
- **Les migrations sont numérotées** (`migrations/0001_add_slug.ry` ; Paquets : l'heure UTC).
- **`facile doctor` vérifie le projet** (l'application, la base, `APP_KEY`, le certificat, le port), pas les outils installés.
- **`facile dev` recharge les pages** en demandant au serveur environ toutes les 0,7 s, pas par des Server-Sent Events.

## Corps, fichiers et limites

- **Un formulaire avec des fichiers est lu en entier**, sous la limite des corps (8 Mio), puis `req.multipart()` donne ses champs et ses fichiers (Paquets lit un champ à la fois) : relevez `body_limit` pour de plus gros fichiers ; `req.multipart({max_file max_files max_parts max_field})` fixe des limites plus basses pour un formulaire.
- **Une seule plage par requête** : `Range: bytes=0-9` reçoit un `206`, une requête de plusieurs plages reçoit le fichier entier (`200`).
- **`mw.timeout` arrête un handler à son prochain appel** à la base, au stockage clé-valeur ou à la requête (un calcul sans de tels appels, par un budget d'appels), puis répond `503` ; une fonction de Rythme qui attend (`sleep`, `http_get`) et les tâches des autres cœurs ne sont pas interrompues.
- **`mw.concurrency` compte les requêtes qui atteignent un handler** : les fichiers statiques, les sockets, les flux d'événements et ce que le bouclier refuse ne sont pas comptés.

## Ce qui est affaire de compilation

- **Il n'y a pas de `facile build`** : une application n'est pas compilée, `facile serve` exécute ses fichiers source.
- **HTTP/3** demande un `facile` compilé avec `--features http3`, **MongoDB** un compilé avec `--features mongodb` ; SQLite, PostgreSQL, MySQL, Nuage DB dans un dossier et les modèles sont des fonctionnalités de la compilation par défaut, HTTPS et HTTP/2 viennent avec elles.
