<div align="center">

# Facile

**Le framework web full-stack du langage [Rythme](https://github.com/maxlestage/Rythme).**

Un serveur aussi rapide que Vitesse, qui parle lui-même HTTPS, HTTP/2 et HTTP/3, des middlewares, un ORM qui parle à toutes vos bases, des comptes, un panneau d'administration, des WebSockets, et un front-end en WebAssembly : le tout écrit en Rythme, du serveur au navigateur.

[English](README.md) · **Français**

</div>

---

## Démarrer

```sh
curl -fsSL https://pub-557c67d3ac8344c8a14acaf22f106562.r2.dev/install.sh | sh   # 1. Rythme
rythme install facile          # 2. Facile (Linux, macOS ; sous Windows, dans WSL)
facile new mon-app --lang fr   # 3. une application : app.ry, ses tests, un README
cd mon-app
facile dev                     # 4. http://localhost:3000, rechargée à chaque changement
```

Modifiez ensuite `app.ry`, toute l'application ; la page se recharge toute seule :

```rythme
fn accueil(req) = page({title: "mon-app" lang: "fr" theme: true} main([
  h1("mon-app")
  p("Modifiez app.ry : cette page se recharge toute seule.")
  p(a({href: "/bonjour/Ada"} "Dire bonjour à Ada"))
]))

fn bonjour(req) = page({title: "Bonjour" lang: "fr" theme: true} main([
  h1("Bonjour, {req.params.nom} !")
  p(a({href: "/"} "Retour à l'accueil"))
]))

app("mon-app")
  |> on_get("/" accueil)
  |> on_get("/bonjour/:nom" bonjour)
  |> middleware(mw.shield())  # en-têtes de sécurité, contrôle CSRF, limite de débit
```

Ajoutez ce qu'il vous faut, une commande pour chaque chose, et déployez :

```sh
facile add page about               # une page sur /about, avec son test
facile add api Post title:string    # une table de la base et son API REST
facile add island counter           # un composant qui vit dans le navigateur
facile test                         # les tests, en mémoire
facile deploy docker                # Dockerfile, .dockerignore, .env.example ; puis `docker build`
```

`facile help` liste ces commandes, `facile help all` toutes. Avec `--lang fr`, `facile new` écrit
ses commentaires et ses textes en français ; sans, en anglais. Le [guide](site/docs/fr/start.md)
avance pas à pas ; la suite de cette page fait le tour de tout ce que fait Facile.

## Une application complète

`facile new mon-app --full` démarre avec davantage : une page, un modèle avec son API REST, un
îlot, et les fichiers d'un déploiement. En voici l'esprit :

```rythme
# app.ry
use client/compteur

taches = model("taches" {
  titre: field(:text {required: true max: 120})
  fait: field(:bool {default: false})
})

fn accueil(req) = page({title: "Mes tâches" lang: "fr" theme: true} [
  h1("Bonjour 👋")
  ul(db.all(taches).map(fn(t) = li(t.titre)))
  island(compteur.component {depart: 0})
])

app("Tâches")
  |> models([taches])
  |> resource("/api/taches" taches)  # GET, POST, PUT, PATCH, DELETE, validés
  |> on_get("/" accueil)
  |> middleware(mw.shield())  # WAF, CSP, CSRF, limite de débit...
```

```rythme
# client/compteur.ry
fn init(props) = {n: props.depart}

fn update(etat message) = match message
  :plus -> {..etat n: etat.n + 1}
  :moins -> {..etat n: etat.n - 1}
end

fn view(etat) = div([
  button({on_click: :moins} "−")
  strong([etat.n])
  button({on_click: :plus} "+")
])

component = {name: "compteur" init update view}
```

```sh
facile dev     # http://localhost:3000
```

C'est une application complète : une page rendue par le serveur avec son SEO, une API REST
enregistrée dans une base de données et validée par les règles des champs, un composant qui vit
dans le navigateur grâce à Rythme compilé en WebAssembly, et un bouclier de sécurité devant
chaque requête.

## Les commandes

| Commande | Effet |
|---|---|
| `facile new NOM` | une application : une page, ses tests, un README (`--full` : une page, un modèle et son API REST, un îlot, les fichiers d'un déploiement) |
| `facile dev` | sert avec rechargement et erreurs détaillées |
| `facile serve` | sert pour la production (`PORT`, `WEB_CONCURRENCY`, `DATABASE_URL` ou `NUAGE_URL`, `TLS_CERT` et `TLS_KEY`) |
| `facile check` | vérifie toute l'application, sans l'exécuter |
| `facile fix` | applique les corrections sûres que trouve `facile check` (réécrit le code d'avant Rythme 3.0) |
| `facile test` | lance les tests écrits en Rythme contre l'application, en mémoire (`--filter NOM`, `--sqlite`) |
| `facile add page about`, `add model`, `add api`, `add island`, `add auth`, `add admin`, `add migration`, `add test` | générateurs : ils écrivent le code et l'ajoutent à `app.ry` (`facile make:page about` dit la même chose) |
| `facile deploy docker`, `deploy github` | écrit les fichiers d'un déploiement : un `Dockerfile` pour n'importe quel hôte Docker, un workflow GitHub Actions qui teste chaque envoi et fusionne les branches vertes |
| `facile routes` | liste les routes, avec ce que fait chacune |
| `facile doctor` | vérifie ce dont le projet a besoin : l'application, la base, `APP_KEY`, le certificat de HTTPS, le port |
| `facile db:migrate`, `db:status`, `db:seed` | exécute les migrations qui ne sont pas encore passées, les liste, exécute les données de départ |
| `facile nuage create`, `nuage list` | crée la base de l'application sur un serveur Nuage DB, liste les applications du serveur |
| `facile reference` | toutes les fonctions de Facile, en Markdown |
| `facile version` | les versions de Facile et de Rythme |

Il n'y a pas de `facile build` : une application ne se compile pas, `facile serve` l'exécute
depuis ses fichiers source. Un fichier `.env` à côté d'`app.ry` donne les réglages pendant le
développement ; l'environnement l'emporte.

## Ce que fait Facile

Une application est une valeur : `app("nom")` en crée une vide, et chaque fonction ci-dessous
prend une application et en renvoie une nouvelle. Chaque partie a sa page dans la
[documentation](#documentation).

### Routes, requêtes et réponses

```rythme
fn fiche(req) = match parse_int(req.params.id)
  Ok(id) -> {id: id nom: "Lampe" onglet: unwrap_or(get(req.query "onglet") "details")}
  Err(_) -> problem(404 "produit inconnu")
end

fn ajouter(req) = match req.json()
  Ok(article) -> json(article 201) |> with_cookie("vu" "oui" {max_age: 86400})
  Err(e) -> problem(400 e)
end

fn envoyer(req)
  photo = req.multipart()?.files[0]
  {nom: photo.filename taille: photo.size gardee: photo.save("envois/{uuid()}.png")}
end

fn admins_seulement(req next) = match req.cookie("role")
  Some("admin") -> next(req)
  _ -> problem(403 "réservé aux administrateurs")
end

bureau = app("Bureau")
  |> on_get("/" fn(req) = "commandes, stock, factures")
  |> middleware(mw.basic_auth("admin" unwrap_or(env("ADMIN_PASSWORD") "secret")))

app("Boutique")
  |> on_get("/" fn(req) = "Bonjour, le web !")
  |> on_get("/produits/:id" fiche)
  |> on_post("/panier" ajouter [mw.rate_limit(30)])  # des middlewares pour une seule route
  |> on_post("/photos" envoyer)
  |> on_get("/chiffres" fn(req) = {visites: 3} [admins_seulement])
  |> mount("/bureau" bureau)     # un groupe, avec ses middlewares
  |> assets("/static" "public")  # des fichiers : Brotli, ETag, Range, en-têtes de cache
  |> not_found(fn(req) = page({title: "Introuvable" status: 404} h1("Rien ici")))
  |> settings({port: 8080 client_ip: :cloudflare})
```

- **Les routes** : `on_get`, `on_post`, `on_put`, `on_patch`, `on_delete`, `on_head`, `on_options`, `on_any`, ou `route(app :get chemin handler)` ; des paramètres (`:id`) et des jokers (`*chemin`) ; `mount` pour un groupe sous un préfixe ; `assets` pour les fichiers statiques (les gros lus sur le disque à mesure qu'ils partent, `Range`, `Last-Modified`) ; `not_found`, `on_error` (un seul format pour toutes les réponses d'erreur) et `on_start` ; `settings` pour le port, les workers, les limites, la langue, l'adresse du client derrière un proxy.
- **La requête** est un enregistrement (`req.method`, `req.path`, `req.params`, `req.query`), avec `req.header(nom)`, `req.cookie(nom)`, `req.body()`, `req.bytes()` (le corps tel qu'il est venu), `req.json()`, `req.form()`, `req.multipart()` (un formulaire avec des fichiers, chacun avec `save`) et `req.ip()`.
- **Un handler renvoie** un texte, une vue, une `page(...)`, un enregistrement ou une liste (envoyés en JSON), `None` (404), `Err(:not_found)` ou `Err({status: 422 ...})` ; ou construit une réponse : `html`, `json`, `binary` (des octets), `status`, `redirect` (303, 301, 302, 307, 308), `send_file` (un téléchargement aussi), `stream` (un corps fait au fil du temps), `no_content`, `problem`, `with_header`, `with_cookie`.
- **En même temps** : une `async fn` tourne sur un autre cœur, et `await_all` en attend plusieurs.

**Le cache de la pureté.** Une fonction Rythme ne change rien hors d'elle : la réponse à un `GET` qui n'a lu que
son chemin et ses paramètres est gardée et redonnée en ~70 ns de CPU, sans rien configurer. Facile
observe ce que lit le handler (en-têtes, cookies, session, base de données, stockage clé-valeur,
horloge, fichiers) et ne garde que ce qui est sûr.

### Middlewares et bouclier

```rythme
fn signature(req next) = next(req) |> with_header("x-served-by" "Facile")

app("API")
  |> middleware(mw.shield({preset: :api rate_limit: 600}))
  |> middleware(mw.cors(["https://mon-front.fr"]))
  |> middleware(mw.logger())
  |> middleware(signature)
  |> on_post("/paiements" fn(req) = {paye: true} [mw.idempotency()])
  |> on_get("/rapport" fn(req) = {lignes: 0} [mw.timeout(10) mw.concurrency(2)])
```

Un middleware est une fonction `fn(req next)` écrite en Rythme, ou l'un de ceux de `mw`, écrits
en Rust et exécutés dans le moteur avant le cache. Les deux entourent toute l'application (ses
routes, ses fichiers statiques, ses `404`), un groupe (`mount`) ou une seule route.

- **`mw.shield()`** réunit toutes les protections : un pare-feu applicatif (`mw.waf`), les robots d'attaque refusés (`mw.block_bots`), les en-têtes de sécurité et une Content-Security-Policy (`mw.security_headers`), la protection CSRF (`mw.csrf`), 300 requêtes par minute et par adresse (`mw.rate_limit`), Brotli ou gzip (`mw.compress`) et les identifiants de requête (`mw.request_id`). `{preset: :strict}` ajoute HTTPS, des bannissements automatiques et des limites plus serrées, `{preset: :api}` est fait pour les API JSON ; `without`, `rate_limit`, `body_limit`, `csp`, `csrf` (origines fiables, chemins exemptés), `error_format` (problem+json), `log`, `on_event` et `monitor` (observer sans refuser) le règlent.
- **Les autres** : `mw.cors`, `mw.basic_auth`, `mw.bearer` et `mw.api_key` (comparés en temps constant), `mw.ip_filter` et `mw.host_filter` (qui entre), `mw.signature` (webhooks signés), `mw.maintenance`, `mw.body_limit`, `mw.decompress` (les corps envoyés compressés), `mw.timeout` et `mw.concurrency` (limites de temps et de requêtes simultanées, `503`), `mw.idempotency` (un `POST` envoyé deux fois avec la même `Idempotency-Key` ne s'exécute qu'une fois), `mw.etag`, `mw.timing`, `mw.logger`, `mw.https`, `mw.headers`, `mw.cache_control`.
- **Sûr par défaut**, avec ou sans le bouclier : requêtes SQL paramétrées, textes échappés, en-têtes vérifiés, contrebande de requêtes refusée, limites de taille et de temps, cookies `HttpOnly`/`SameSite`, une adresse du client prise sur la connexion tant que vous ne nommez pas votre proxy. Les limites de débit sont comptées par tous les workers ensemble.

### Modèles, requêtes et bases de données

```rythme
projets = model("projets" {
  nom: field(:text {required: true unique: true max: 80})
  taches: has_many("taches" :projet)
})

taches = model("taches" {
  titre: field(:text {required: true min: 2 max: 120})
  fait: field(:bool {default: false})
  priorite: field(:int {default: 1 min: 1 max: 5})
  echeance: :date
  vues: field(:int {default: 0})
  projet: belongs_to("projets" {on_delete: :cascade})  # une clé étrangère, tenue vraie
})

fn urgentes(req) = taches
  |> where(:fait false)
  |> where(:priorite ">=" 4)
  |> order_by(:echeance)
  |> include(:projet)
  |> limit(20)
  |> db.all

fn terminer(req) = db.transaction(fn()
  tache = db.update(taches req.params.id {fait: true})?
  kv.incr("terminees:aujourdhui" 1 {ttl: 86400})
  Ok(tache)
end)

fn vue(req) = db.update(taches req.params.id {vues: db.increment()})

fn chiffres(req) = {
  a_faire: db.count(taches |> where(:fait false))
  par_priorite: db.count_by(taches :priorite)
  projets: kv.remember("chiffres:projets" 60 fn() = db.count(projets))
}

app("Projets")
  |> database("sqlite://app.db")  # ou DATABASE_URL : la base est une URL
  |> models([projets taches])
  |> resource("/api/taches" taches)  # une API REST en une ligne
  |> on_get("/urgentes" urgentes)
  |> on_post("/taches/:id/terminer" terminer)
  |> on_post("/taches/:id/vue" vue)
  |> on_get("/chiffres" chiffres)
  |> migrations([migration(1 "index_echeance" [taches {sqlite: "CREATE INDEX taches_echeance ON taches (echeance)"}])])
  |> seed(fn() = db.insert(projets {nom: "Maison"}))
```

- **Des modèles** avec des règles (`required`, `unique`, `min`, `max`, `email`, `one_of`, `default`, `index`, et `unique` ou `index` sur plusieurs champs), des ids qui sont des nombres, des textes ou des uuid, les types `:uuid`, `:binary` et `:time` à côté des autres, et des relations (`belongs_to`, une clé étrangère tenue vraie sur toutes les bases, avec `on_delete` ; `has_many`, aussi à travers un modèle qui les relie : plusieurs à plusieurs) ; leurs tables sont créées, et complétées, au démarrage du serveur, qu'un nouveau champ que les lignes ne peuvent pas remplir arrête.
- **Les requêtes sont des valeurs** : `where` (comparaisons, `:contains`, `:like`, `:in`, `:between`, `:is_null`, `:matches` pour des mots entiers...), `where_not`, `where_any`, `search`, `order_by`, `limit`, `offset`, `include`, `pick` ; `db.to_sql` montre leur SQL.
- **`db`** lit (`all`, `first`, `find`, `count`, `exists`, `sum`, `avg`, `min`, `max`, `count_by`, `paginate`) et écrit (`insert`, `insert_all`, `update`, `save`, `upsert`, `update_where`, `delete`, `delete_where`, avec `db.increment` et `db.decrement` comptés par la base), chaque écriture étant vérifiée par les règles des champs (`validate` vérifie sans écrire) ; `db.transaction` (points de sauvegarde, relancée en cas de conflit), `db.sql` pour le SQL écrit à la main, et `db.open` et `db.on` pour une deuxième base.
- **`resource`** donne à un modèle son API REST : des listes qui filtrent, cherchent, trient et paginent, `201`, `404`, `409` pour une valeur `unique` déjà prise, `422` avec un message par champ.
- **Des migrations versionnées** (`migrations`, `migration` : du SQL, un modèle, une fonction, une étape par base ; une liste ou un fichier chacune) à côté des migrations automatiques, et **des données de départ** (`seed`, exécutées par `facile db:seed`).
- **Un stockage clé-valeur**, `kv` : `get`, `set` (avec un `ttl`, ou `if_absent` pour un verrou), `delete`, `exists`, `incr`, `expire`, `persist`, `ttl`, `keys`, `clear`, `remember` (un cache en un appel).

| URL | Base de données |
|---|---|
| `memory://` (par défaut) | en mémoire, partagée entre les workers |
| `memory://data/app.facile` | en mémoire, gardée dans un fichier (chiffré avec `MEMORY_ENCRYPTION_KEY`) |
| `sqlite://app.db` | SQLite, compilé dans `facile` |
| `postgres://...` | PostgreSQL, en TLS |
| `mysql://...`, `mariadb://...` | MySQL et MariaDB |
| `redis://...`, `rediss://...` | Redis |
| `mongodb://...` | MongoDB, dans un `facile` compilé avec `--features mongodb` |
| `nuage(app "data")`, `NUAGE_URL` | [Nuage DB](https://github.com/maxlestage/Nuage) : un dossier du projet pendant le développement, un serveur en production, avec le même code |

### Pages, SEO et thème intégré

```rythme
guide = unwrap_or(read("docs/guide.md") "# Guide")

fn accueil(req) = page({
  title: "Boutique — accueil"
  description: "Des produits faits main."
  lang: "fr"
  url: "https://boutique.example.com/"
  json_ld: {"@context": "https://schema.org" "@type": "Store" name: "Boutique"}
  theme: true        # un thème clair et sombre, sans rien écrire
  transitions: true  # la page suivante apparaît en fondu
  prefetch: :hover   # et se charge avant le clic
} [
  section({class: "hero"} [h1("Des meubles, simplement") a({class: "button" href: "/guide"} "Lire le guide")])
  div({class: "grid"} ["Chaises" "Tables" "Lampes"].map(fn(nom) = div({class: "card"} h3(nom))))
])

app("Boutique")
  |> on_get("/" accueil)
  |> on_get("/guide" fn(req) = page({title: "Guide" theme: true} markdown(guide)))
  |> pwa({name: "Boutique" theme_color: "#6d4aff"})  # installable, utilisable hors ligne
  |> middleware(mw.shield())
```

- **Les vues** sont des fonctions qui portent le nom des éléments HTML (`div`, `h1`, `a`, `form`, `table`..., `h("une-balise")`), avec `fragment`, `raw`, `render`, `stylesheet`, `script` et `meta` ; les textes sont toujours échappés.
- **`page`** écrit tout le `<head>` : titre, description, URL canonique, Open Graph, Twitter, JSON-LD, hreflang, icône ; `title_template`, `base_url`, `locale`, `twitter` et `site_name` se donnent une fois pour toutes les pages à `settings`, `style` est du CSS écrit dans la page. Un réglage que `page` ne connaît pas est signalé par `facile check`. `theme: true` donne un thème intégré, `transitions`, `prefetch` et `prerender` rendent les changements de page aussi vifs que dans une application.
- **`markdown`** rend la documentation, avec le code Rythme coloré (`highlight`) et un sommaire (`toc`).
- **`template(nom valeurs)`** rend un fichier de `templates/` dans le langage de Jinja (minijinja : héritage, inclusions, macros, boucles, filtres, valeurs échappées).
- **`pwa`** sert un manifeste et un service worker : l'application s'installe, et marche hors ligne.
- **La Content-Security-Policy** du bouclier autorise exactement ce qu'écrit une page, par son empreinte ; `with_csp` ajoute une source pour une réponse.

### Îlots : Rythme dans le navigateur

Un composant est un fichier de `client/` avec `init`, `update` et `view`, comme
`client/compteur.ry` plus haut. `island(composant props)` calcule sa première vue sur le serveur ;
l'interpréteur Rythme, compilé en WebAssembly, l'anime ensuite dans le navigateur, et seule la
partie qui change est réécrite. Le reste de la page n'envoie aucun code.

```rythme
# client/liste.ry
type Message = Chargees(resultat) | Saisi(texte) | Ajouter | Ajoutee(resultat)

fn init(props) = with_effects({taches: [] brouillon: ""} [query("taches" "/api/taches" Chargees)])

fn update(etat message) = match message
  Chargees(Ok(taches)) -> {..etat taches: taches}
  Chargees(Err(_)) -> etat
  Saisi(texte) -> {..etat brouillon: texte}
  Ajouter -> with_effects({..etat brouillon: ""} [mutate(:post "/api/taches" {titre: etat.brouillon} Ajoutee {invalidates: ["taches"]})])
  Ajoutee(_) -> etat
end

fn view(etat) = section([
  form({on_submit: Ajouter} [h("input" {name: "titre" value: etat.brouillon on_input: Saisi}) button("Ajouter")])
  ul(etat.taches.map(fn(tache) = li(tache.titre)))
])

component = {name: "liste" init update view}
```

- **Les effets** : `with_effects(etat [...])` demande au navigateur `fetch_json`, `send_json`, `after`, `save` et `load` (`localStorage`, ou le `sessionStorage` de l'onglet avec `{storage: :session}`), `navigate`, `focus` ; leurs résultats reviennent à `update` comme des messages. `evaluate` exécute un programme Rythme à part.
- **Des enregistrements gardés dans le navigateur** : `browser.save`, `browser.find`, `browser.all` (`where`, `order_by`, `limit`), `browser.watch`, `browser.delete`, `browser.clear`, dans IndexedDB, là hors ligne aussi.
- **Des écrans sans charger de page** : `location(Deplace)` donne l'adresse maintenant et à chaque changement, `navigate(url {reload: false})` la change, comme les liens de l'îlot et le bouton retour.
- **Des données partagées** : tous les îlots qui demandent la même clé à `query` montrent les mêmes données, chargées une seule fois ; `mutate` envoie un changement et recharge les requêtes qu'il nomme, `invalidate`, `set_query` (une mise à jour optimiste) et `drop_query` font le reste. `watch` suit une valeur gardée par `save`, dans tous les îlots et tous les onglets : un panier et son compteur.
- **Un socket et un flux** : `ws_open`, `ws_send`, `ws_close`, et `sse_open` pour les Server-Sent Events ; une connexion qui tombe est rouverte.
- **De la 3D, avec de la physique** : `scene3d({camera lights meshes})` dans une vue est une scène décrite comme des données, dessinée avec WebGL 2 (lumières, ombres, textures) et animée par une physique des corps rigides (masses, gravité, forces, collisions ; `push3d` donne une poussée), avec les moteurs d'[Active](https://github.com/maxlestage/Active). Son module n'est chargé que par les pages qui ont une scène.

### WebSocket et Server-Sent Events

```rythme
fn discussion(evenement)
  nom = evenement.req.params.nom
  match evenement.type
    :open -> [ws.join("salon") ws.broadcast("salon" "* {nom} est là")]
    :message -> [ws.broadcast("salon" "{nom} : {evenement.text}")]
    :close -> [ws.broadcast("salon" "* {nom} est parti")]
  end
end

fn annoncer(req) = {envoye_a: ws.publish("salon" "la boutique ferme dans dix minutes")}

app("Discussion")
  |> on_ws("/discussion/:nom" discussion)
  |> on_post("/annonce" annoncer)
```

Le handler d'un socket reçoit chaque événement (`:open`, `:message`, `:close` ; `event.json()` lit
un message) et renvoie la liste de ce qu'il faut faire : `ws.send`, `ws.send_json`,
`ws.send_binary`, `ws.join`, `ws.leave`, `ws.broadcast`, `ws.close`. Les salons sont partagés
entre les workers ; une route ordinaire leur parle avec `ws.publish` et les compte avec
`ws.count`. La poignée de main passe par le bouclier et les middlewares, seules vos propres pages
peuvent se connecter (`origins`), les messages ont une taille maximale et les sockets silencieux
reçoivent un ping, puis sont fermés.

```rythme
fn commandes(req) = [sse.join("commandes") sse.send("connecté")]

fn payee(req) = {atteints: sse.publish("commandes" {event: "payee" data: req.json()?})}

fn jusqua(n) = if n < 3 then Some(["ligne {n}\n" n + 1]) else None

app("Boutique")
  |> on_sse("/commandes/evenements" commandes)  # EventSource dans le navigateur
  |> on_post("/commandes/payee" payee)
  |> on_get("/export" fn(req) = stream(0 jusqua))
```

`on_sse` garde une connexion ouverte pour les Server-Sent Events : son handler rejoint des salons
et envoie les premiers événements, `sse.publish` atteint tous les clients d'un salon depuis
n'importe quel handler de n'importe quel worker, et des commentaires de maintien sont envoyés pour
lui. `stream(etat etape)` et `sse.stream` font un corps pas à pas, à mesure que le client le
prend : par morceaux en HTTP/1.1, en trames en HTTP/2 et HTTP/3.

### Sessions, comptes et panneau d'administration

```rythme
taches = model("taches" {titre: field(:text {required: true}) fait: field(:bool {default: false})})

fn tableau_de_bord(req)
  utilisateur = unwrap(req.user())
  visites = unwrap_or(get(req.session() "visites") 0) + 1
  page({title: "Tableau de bord" theme: true} h1("Bonjour {utilisateur.name}, visite numéro {visites}"))
    |> with_session({..req.session() visites: visites})
end

app("Tâches")
  |> settings({lang: "fr"})
  |> auth.accounts({name: "Mes tâches" admins: ["moi@example.com"]})
  |> on_get("/tableau-de-bord" tableau_de_bord [auth.login_required])
  |> admin_panel({models: [taches auth.users]})
```

- **Les sessions** : `req.session()` est un enregistrement gardé dans un cookie signé, `with_session` l'écrit, `clear_session` y met fin. La clé est `APP_KEY`. `settings(app {session: {store: :kv}})` la garde plutôt sur le serveur, dans le stockage clé-valeur : le cookie ne tient qu'un id signé, les connexions y sont gardées aussi, et `auth.logout_everywhere(utilisateur)` y met fin partout.
- **Les comptes** : `auth.accounts` ajoute les pages d'inscription, de connexion, de déconnexion, de mot de passe oublié et de codes à deux facteurs, `req.user()`, les middlewares `auth.login_required` et `auth.admin_required`, le modèle `auth.users`, `auth.create_user` et `auth.set_password`. Les mots de passe sont hachés avec Argon2id, les échecs sont comptés (par toutes les instances ensemble), les liens de réinitialisation sont signés et ne servent qu'une fois, les secrets des deux facteurs sont chiffrés dans la base.
- **Le panneau d'administration** : `admin_panel` donne aux modèles un tableau de bord, des listes avec recherche, tri, filtres et pages, et des formulaires vérifiés par les règles de leurs champs. Les administrateurs entrent ; les champs nommés `password`, `secret` ou `token` ne sont jamais montrés.

### Exploitation

```rythme
taches = model("taches" {titre: field(:text {required: true max: 120})})

app("Tâches")
  |> resource("/api/taches" taches)
  |> on_get("/chiffres" fn(req) = {taches: db.count(taches)})
  |> describe(:get "/chiffres" {summary: "Les chiffres" tags: ["chiffres"]})
  |> health()                    # GET /health : 200, ou 503 quand la base ne répond pas
  |> metrics()                   # GET /metrics, pour Prometheus
  |> api_docs("API des tâches")  # GET /openapi.json (OpenAPI 3.1) et GET /docs (Swagger UI)
```

`health`, `metrics` et `api_docs` tiennent chacun en une ligne ; la documentation de l'API est
faite à partir des routes et des modèles, et `describe` documente une route écrite à la main.
`facile routes` montre les mêmes descriptions.

### HTTPS, HTTP/2, HTTP/3 et déploiement

```rythme
app("Boutique")
  |> on_get("/" fn(req) = "Bonjour, en HTTPS")
  |> settings({port: 443 tls: {cert: "/etc/facile/fullchain.pem" key: "/etc/facile/privkey.pem" redirect: 80}})
```

Avec un certificat (le réglage ci-dessus, ou `TLS_CERT` et `TLS_KEY`), le serveur parle HTTPS
lui-même (TLS 1.2 et 1.3), HTTP/2 avec les clients qui le demandent et `wss://`, sur un seul port,
avec les limites dont un serveur a besoin ; `http3: true` ajoute HTTP/3 sur QUIC, sur le port UDP
du même numéro, dans un `facile` compilé avec `--features http3`. Les routes, les middlewares et
le cache ne changent pas ; un certificat renouvelé est relu sur `SIGHUP`, et `facile doctor` lit
les fichiers comme le serveur le ferait. Derrière un proxy ou un CDN, ne donnez pas `tls` et
dites où est l'adresse du visiteur : `settings(app {client_ip: :forwarded})`.

`facile serve` est le serveur de production : un worker par cœur, un arrêt propre sur `SIGTERM` (ce
qui est en train de répondre a 10 secondes), un refus de démarrer sur un port déjà pris, sur deux
routes pour un même chemin, ou sur un `on_start` qui renvoie `Err`. Le `Dockerfile` (un
utilisateur qui n'est pas root) qu'écrit `facile deploy docker` (ou `facile new --full`) fait
tourner l'application telle quelle chez n'importe quel hôte Docker, et le workflow de
`facile deploy github` fusionne les branches dont les tests passent.

### Tests

```rythme
# tests/app_test.ry
test "une tâche est créée, puis listée"
  creee = client.post("/api/taches" {json: {titre: "Lait"}})
  assert_eq(creee.status 201)
  assert_eq(creee.json.titre "Lait")
  assert_eq(len(client.get("/api/taches").json) 1)
end

test "une tâche sans titre est refusée, et la page liste les autres"
  assert_eq(client.post("/api/taches" {json: {fait: true}}).status 422)
  client.post("/api/taches" {json: {titre: "Pain"}})
  assert(client.get("/").body.contains("<li>Pain</li>") "la tâche est sur la page")
end
```

```sh
facile test
```

Ce sont les tests de l'application du haut de cette page. `facile test` lance les tests écrits
en Rythme contre l'application, sans ouvrir de port : chacun part d'une base vide en mémoire, où
l'application a démarré. `client.get`, `client.post`, `client.put`, `client.patch`,
`client.delete` et `client.request` envoient des requêtes (JSON, formulaires, octets, formulaires
avec des fichiers) et gardent les cookies ; `client.login`
connecte un utilisateur sans passer par la page de connexion (`client.logout`, `client.forget`,
`client.cookies`).

## Performances

Le banc d'essai de Vitesse, ses routes réécrites en Rythme (`bench/app.ry`), Facile et Vitesse mesurés à tour de rôle (`bench/ab.sh`, médiane de 7 mesures, 128 connexions, serveur sur 2 cœurs) :

| Scénario | Facile | Vitesse | Écart |
|---|--:|--:|--:|
| `GET /` (texte) | 182 211 | 176 846 | +3,0 % |
| `GET /json` | 185 985 | 184 331 | +0,9 % |
| `GET /json`, 12 en-têtes de navigateur | 165 742 | 172 452 | −3,9 % |
| `GET /users/:id` (paramètre + JSON) | 193 260 | 184 753 | **+4,6 %** |
| `POST /echo` (JSON lu et renvoyé) | 151 567 | 179 761 | −15,7 % |
| `GET /` en pipeline ×16 | 1 834 231 | 1 817 494 | +0,9 % |

Requêtes par seconde. Facile et Vitesse sont au coude-à-coude : depuis novembre 2026, Vitesse a un moteur par thread comme celui de Facile, et les écarts sur quatre scénarios restent dans le bruit de la machine (5 %). Facile passe devant sur `/users/:id` grâce à son cache des réponses pures (la réponse est gardée, le handler ne tourne plus) ; Vitesse passe devant avec la requête d'un navigateur, et nettement sur l'écho JSON, où chaque requête traverse vraiment l'interpréteur Rythme (lire le JSON en valeurs, appeler le handler, écrire le JSON).

Contre actix-web et axum, l'écart est net : de +3 à +26 % face à actix-web, de +71 à +101 % face à axum, et en pipeline 2 fois plus qu'actix-web, 11 fois plus qu'axum. Un thread par cœur, epoll, pipelining, aucun verrou ni allocation sur le chemin d'une requête. Toutes les mesures, avec et sans le cache, en HTTPS et en HTTP/2, et la méthode : [`site/docs/fr/performance.md`](site/docs/fr/performance.md).

## Documentation

La documentation complète est dans [`site/docs/fr`](site/docs/fr) (et sur le site, servi par Facile lui-même, aussi exporté sur [GitHub Pages](https://maxlestage.github.io/Facile/)) :

| | |
|---|---|
| Commencer | [démarrer](site/docs/fr/start.md), [venir de Paquets](site/docs/fr/paquets.md) |
| Le serveur | [routes](site/docs/fr/routes.md), [requêtes et réponses](site/docs/fr/requests.md), [middlewares](site/docs/fr/middlewares.md), [WebSocket](site/docs/fr/websocket.md), [flux et Server-Sent Events](site/docs/fr/streaming.md) |
| Les données | [ORM et bases de données](site/docs/fr/orm.md), [Nuage DB](site/docs/fr/nuage.md) |
| Les pages et le navigateur | [vues et SEO](site/docs/fr/views.md), [îlots WebAssembly](site/docs/fr/islands.md), [la 3D dans un îlot](site/docs/fr/3d.md) |
| Les utilisateurs | [authentification](site/docs/fr/authentication.md), [panneau d'administration](site/docs/fr/admin.md) |
| La production | [sécurité](site/docs/fr/security.md), [exploitation](site/docs/fr/operations.md), [déploiement](site/docs/fr/deploy.md), [performances](site/docs/fr/performance.md) |
| Les outils | [la commande](site/docs/fr/cli.md), [générateurs](site/docs/fr/generators.md), [tests](site/docs/fr/testing.md) |
| Tout | [référence](site/docs/fr/reference.md) : toutes les fonctions, écrite par `facile reference` ; [journal des changements](CHANGELOG.md) (en anglais) |

## Comment c'est fait

| Dossier | Contenu |
|---|---|
| [`crates/facile`](crates/facile) | le serveur et la commande `facile` : le moteur ([`server`](crates/facile/src/server/mod.rs), avec [WebSocket](crates/facile/src/server/ws.rs), [HTTPS](crates/facile/src/server/tls.rs), [HTTP/2](crates/facile/src/server/h2.rs) et [HTTP/3](crates/facile/src/server/h3.rs)), le runtime qui exécute les applications Rythme, les fonctions ajoutées à Rythme ([`host`](crates/facile/src/host)), les middlewares natifs, l'ORM ([`orm`](crates/facile/src/orm)) |
| [`crates/facile-client`](crates/facile-client) | le côté navigateur : l'interpréteur Rythme et le runtime des composants, compilés en WebAssembly ([`facile.js`](crates/facile/assets/facile.js) applique les vues au DOM) |
| [`crates/facile-core`](crates/facile-core) | ce que les deux partagent : vues, JSON, Markdown, composants, effets, la description d'une scène 3D |
| [`crates/facile-scene`](crates/facile-scene) | la 3D des îlots : une scène et sa physique (celles d'[Active](https://github.com/maxlestage/Active)) gardées au pas d'une description, compilées dans un module WebAssembly à part, chargé seulement par les pages qui ont un `scene3d`. Un workspace à part : construire ou installer `facile` n'en a pas besoin |
| [`site`](site) | le site de Facile, écrit en Rythme : animations 3D en WebGL écrites à la main, un `scene3d` avec de la physique, documentation en Markdown |
| [`examples/taches`](examples/taches) | une liste de tâches : ORM, API REST, deux îlots, des tests |
| [`bench`](bench) | le banc d'essai, les routes de celui de Vitesse écrites en Rythme |

Chaque worker charge sa propre copie de l'application (les valeurs de Rythme appartiennent au
thread qui les a créées) : aucune requête n'attend un autre thread. Le WebAssembly est construit
par [`scripts/build-wasm.sh`](scripts/build-wasm.sh) et embarqué dans le binaire (le module 3D
demande `wasm-bindgen-cli` à la version de `Cargo.lock` : `cargo install wasm-bindgen-cli --version 0.2.130 --locked`).

## Développer Facile

```sh
cargo test                                   # moteur, ORM (mémoire, SQLite, Nuage DB dans un dossier), applications de test
FACILE_TEST_POSTGRES=postgres://... cargo test --test orm    # aussi sur PostgreSQL
FACILE_TEST_MYSQL=mysql://... FACILE_TEST_REDIS=redis://localhost/5 cargo test --test orm   # MySQL ou MariaDB, Redis
FACILE_TEST_MONGODB=mongodb://localhost/facile_test cargo test --features mongodb --test orm --test store --test accounts --test admin
FACILE_TEST_NUAGE=http://localhost:8080 NUAGE_TOKEN=jeton-dev cargo test --test orm --test store   # un serveur Nuage DB
cargo test --manifest-path crates/facile-scene/Cargo.toml    # la 3D des îlots : sa scène et sa physique, sans navigateur
cargo test --features http3 --test http3 --test http3_stop   # HTTP/3, compilé seulement sur demande
scripts/build-wasm.sh                        # après un changement du côté navigateur
facile dev site                              # le site, http://localhost:3000
```

Les tests de navigateur tournent dans Chromium avec Playwright, chacun contre l'application que nomment ses premières lignes :

```sh
node tests/browser/site.cjs http://localhost:3000            # le site : des captures en largeur d'ordinateur et de téléphone, ses îlots au travail
node tests/browser/pages.cjs http://localhost:3301           # le thème, les transitions, le préchargement, la PWA (crates/facile/tests/apps/operations)
node tests/browser/islands.cjs http://localhost:3300         # les îlots (examples/taches)
node tests/browser/chat.cjs http://localhost:3302            # deux pages qui discutent par un WebSocket (crates/facile/tests/apps/chat)
node tests/browser/shared.cjs http://localhost:3303          # des îlots qui partagent leurs données (crates/facile/tests/apps/islands, tout juste lancée)
node tests/browser/scene.cjs http://localhost:3303           # des scènes 3D : les pixels du canvas, un corps qui tombe (la même application)
node tests/browser/https.cjs https://localhost:3443          # HTTP/2 et wss:// sur le HTTPS du serveur (crates/facile/tests/apps/https)
node tests/browser/cors.cjs http://localhost:3304 http://127.0.0.1:3305   # une API appelée depuis une autre origine : requêtes préalables, origines fiables (crates/facile/tests/apps/cors, deux fois)
node tests/browser/statics.cjs http://localhost:3316         # un fichier HTML statique derrière le bouclier, les fichiers cachés (crates/facile/tests/apps/statics)
node tests/browser/bodies.cjs http://localhost:3318          # un fichier envoyé par un formulaire, des Server-Sent Events dans un îlot (crates/facile/tests/apps/bodies)
node tests/browser/client.cjs http://localhost:3305          # des écrans sans charger de page, IndexedDB, sessionStorage (crates/facile/tests/apps/browser)
node tests/browser/new.cjs http://localhost:3316             # l'application de `facile new --full` : rien dans la console
```

## Licence

Facile est propriétaire : © 2026 Maxime Nathan Lestage, tous droits réservés.
Utiliser les versions officielles est gratuit, et les applications que
vous écrivez sont à vous. Copier, modifier ou redistribuer Facile demande un accord
écrit : voir la [licence](LICENSE).

Conçu et développé par Maxime Nathan Lestage.
