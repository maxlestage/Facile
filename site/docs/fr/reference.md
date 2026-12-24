# Référence

Toutes les fonctions que Facile ajoute à Rythme, avec ce qu'elles font. Cette page est écrite par `facile reference --lang fr`, à partir du code.

## Application

| Fonction | Effet |
|---|---|
| `app(name)` | Une nouvelle application web, encore sans routes. Le fichier se termine par l'application à servir. |
| `route(app method path handler middlewares)` | L'application avec une route de plus : `route(app :get "/taches/:id" detail)`. Le handler reçoit la requête. En option : des middlewares pour cette route seulement (`[admins_seulement mw.bearer(jeton)]`). |
| `on_get(app path handler middlewares)` | `route(app :get chemin handler)`. En option : des middlewares pour cette route seulement. |
| `on_post(app path handler middlewares)` | `route(app :post chemin handler)`. |
| `on_put(app path handler middlewares)` | `route(app :put chemin handler)`. |
| `on_patch(app path handler middlewares)` | `route(app :patch chemin handler)`. |
| `on_delete(app path handler middlewares)` | `route(app :delete chemin handler)`. |
| `on_head(app path handler middlewares)` | `route(app :head chemin handler)` : sa propre réponse à `HEAD` (sans elle, `HEAD` prend la route `GET`). |
| `on_options(app path handler middlewares)` | `route(app :options chemin handler)`. |
| `on_any(app path handler middlewares)` | `route(app :any chemin handler)` : toutes les méthodes. |
| `middleware(app middleware)` | L'application avec un middleware autour de chaque requête : une fonction `fn(req next)`, ou l'un de `mw`. Il voit les routes, les fichiers statiques d'`assets`, et les chemins sans route (404, 405). Pour une seule route, donnez-le à la route ; pour un groupe, à une application placée sous un préfixe par `mount`. |
| `mount(app prefix other_app)` | Les routes d'une autre application sous un préfixe, avec ses middlewares : `mount(app "/admin" admin)`. |
| `assets(app prefix folder)` | Sert les fichiers d'un dossier : `assets(app "/static" "public")`, avec Brotli ou gzip (un fichier `.br` ou `.gz` à côté est envoyé à sa place), ETag, Last-Modified et en-têtes de cache, et des parties d'un fichier (`Range` : 206) ; un gros fichier est lu sur le disque par morceaux à mesure que le client les prend, jamais gardé en mémoire. Les fichiers et dossiers cachés (un nom qui commence par un point : `.env`, `.git/`) ne sont jamais servis, sauf `.well-known/` ; un fichier HTML reçoit une Content-Security-Policy qui permet les scripts qu'il écrit lui-même. |
| `models(app models)` | Les modèles dont le serveur crée ou complète les tables au démarrage. |
| `resource(app path model actions)` | Une API REST pour un modèle : GET et POST sur le chemin, GET, PUT, PATCH et DELETE sur `chemin/:id`. En option : les actions à garder (`[:list :show]`). |
| `not_found(app handler)` | Le handler des chemins sans route (une page 404). |
| `on_error(app handler)` | Un seul endroit pour toutes les réponses d'erreur : `on_error(app fn(req status message))` est appelé pour les 404 et 405 de Facile, le 413 d'un corps trop gros, `None`, `Err(...)` et `problem(...)` (le 400 de `req.json()?` aussi), et un handler qui échoue (500), avec la requête, le statut et le message ; ce qu'il renvoie est envoyé (avec ce statut quand il n'en dit pas), avec les en-têtes de l'erreur (`Allow`...). Pas pour les refus de `mw` (le bouclier a `error_format`) ni pour les réponses construites à la main (`json(x 404)`). `fn(req message)` n'est appelé que quand un handler échoue, comme avant. |
| `on_start(app function)` | Une fonction appelée une fois au démarrage du serveur (pour remplir une base, par exemple). Quand elle renvoie `Err(...)`, ou échoue, le serveur ne démarre pas, et dit pourquoi. |
| `settings(app settings)` | Des réglages : `{port: 8080}` (`PORT` et `--port` l'emportent), `{workers: 4}`, `{quiet: true}` (ni ligne de démarrage, ni journal des requêtes), `{client_ip: :forwarded}` (où lire l'adresse du client : :direct, :forwarded, :cloudflare, :fly ou le nom d'un en-tête), `{cache: false}`, `{body_limit: 1000000}`, `{lang: "fr"}`, `{theme: true}` (le thème intégré sur chaque page), `{title_template: "%s · Boutique" base_url: "https://boutique.example.com" locale: "fr_FR" twitter: "@boutique" site_name: "Boutique"}` (le SEO de chaque page, voir `page`), `{secret: "..."}` (la clé qui signe les sessions, à la place d'`APP_KEY` ; `{previous_secret: [...]}` pour les clés qu'elle remplace), `{session_ttl: 86400}` (la durée d'une session, en secondes), `{session: {store: :kv ttl: 86400}}` (les sessions, et les connexions d'`auth.accounts`, gardées sur le serveur dans le stockage clé-valeur : le cookie ne contient qu'un id tiré au hasard ; `:cookie`, par défaut, les garde dans leur cookie signé), `{tls: {cert: "cert.pem" key: "key.pem"}}` (HTTPS et HTTP/2 servis par le serveur lui-même, à partir de deux fichiers PEM ; `TLS_CERT` et `TLS_KEY` l'emportent ; en option `http2: false`, `http3: true` (HTTP/3 aussi, sur le port UDP du même numéro, avec un `facile` compilé avec `--features http3`), `redirect: 80` pour un port qui renvoie le HTTP en clair vers HTTPS, `challenges: "/var/www/acme"` pour les fichiers d'un outil de certificats). |
| `database(app url)` | La base de données : `memory://`, `memory://app.facile` (gardée dans un fichier), `sqlite://app.db`, `postgres://...`, `mysql://...`, `redis://...`, `mongodb://...` (Nuage DB : `nuage(app "data")`). `DATABASE_URL` l'emporte s'il est défini. |
| `admin_panel(app options)` | Un panneau d'administration pour les modèles, fait à partir de leurs champs : `GET /admin` (chaque modèle avec son nombre de lignes), `/admin/<table>` (les lignes, avec `?q=` qui cherche dans les textes, `?sort=<champ>&dir=desc`, `?<champ booléen>=true`, `?page=`), `/admin/<table>/new`, `/admin/<table>/:id` et `/admin/<table>/:id/delete`. Les formulaires suivent les sortes et les règles des champs, et sont vérifiés comme le fait `db.insert` ; les champs nommés `password`, `secret` ou `token` ne sont jamais montrés. Qui entre : avec `auth.accounts`, les administrateurs ; sans, seulement cette machine hors production ; ou `allow`. Options : `{models: [taches projets auth.users] path: "/admin" title: "Admin" per_page: 25 allow: fn(req) = ...}`. |

## Exploitation

| Fonction | Effet |
|---|---|
| `health(app path)` | Un bilan de santé : `GET /health` (ou le chemin donné) répond 200 avec `{"status": "ok", "database": {"kind": "postgres", "ok": true}, "uptime_seconds": 42, "facile": "..."}`, et 503 quand la base ne répond pas. |
| `metrics(app path options)` | Compte chaque requête (par classe de statut, avec un histogramme des durées) et sert les compteurs au format texte de Prometheus sur `GET /metrics` (ou le chemin donné), à cette machine seulement, ou avec `Authorization: Bearer <jeton>` quand `METRICS_TOKEN` (ou l'option `{token: "..."}`) est défini. |
| `api_docs(app title options)` | Documente l'API : `GET /openapi.json` est un document OpenAPI 3.1 construit à partir des routes (celles de chaque `resource` avec le schéma de son modèle), `GET /docs` le montre avec Swagger UI. Options : `{path: "/openapi.json" docs: "/docs" version: "1.0.0" description: "..."}`. |
| `describe(app method path description)` | Décrit une route pour la documentation de l'API : `describe(app :get "/stats" {summary: "Statistiques" tags: ["stats"]})`. Aussi `description`, `query: {q: "..."}`, `body: modèle`, `returns: modèle`, `responses: {"404": "..."}`, `deprecated: true`, `hidden: true`. |
| `pwa(app options)` | Une application installable qui marche hors ligne : sert le manifeste (`/manifest.webmanifest`) et un service worker (`/sw.js`), et chaque `page` les relie. Options : `{name short_name description theme_color background_color icons: [{src sizes type purpose}] start_url display scope id orientation lang categories offline precache: [...] network_only: [...]}`. |

## Requête

| Fonction | Effet |
|---|---|
| `req.header(name)` | Un en-tête de la requête : `Some(valeur)` ou `None`. Les noms n'ont pas de casse. |
| `req.cookie(name)` | Un cookie de la requête : `Some(valeur)` ou `None`. |
| `req.body()` | Le corps de la requête, en texte. |
| `req.json()` | Le corps lu comme du JSON : `Ok(valeur)` ou `Err(message)`. |
| `req.form()` | Les champs d'un formulaire envoyé par le navigateur, en enregistrement. |
| `req.ip()` | L'adresse du client : celle de la connexion, ou celle que donne un proxy quand `settings(app {client_ip: :forwarded})` le nomme. |
| `req.session()` | La session du visiteur : l'enregistrement écrit par `with_session`, ou `{}`. Lue dans un cookie signé : un cookie modifié, ou expiré, n'est pas une session. |
| `req.user()` | L'utilisateur connecté : `Some({id email name admin two_factor created_at updated_at})`, ou `None` pour un visiteur. Demande `auth.accounts(app)`. |
| `req.bytes()` | Le corps de la requête tel qu'il est arrivé, quoi qu'il contienne : une liste d'octets, des nombres entiers de 0 à 255 (`req.body()` est le même corps lu comme du texte). Aussi `file.bytes()` pour un fichier de `req.multipart()`, et `res.bytes()` pour une réponse dans un test. `bytes("texte")` reste celui de Rythme : les octets d'un texte. |
| `req.multipart(options)` | Un formulaire envoyé avec `enctype="multipart/form-data"` : `Ok({fields files})`, où `fields` est un enregistrement des champs qui ne sont pas des fichiers et `files` la liste des fichiers, chacun `{name filename content_type size}` (`name` est le champ du formulaire, `filename` le nom donné par le navigateur, sans aucun dossier : ne vous y fiez jamais comme chemin). `file.save("uploads/photo.png")` écrit un fichier, `file.bytes()` donne ses octets, `file.body()` son contenu en texte ; un champ `:binary` d'un modèle prend le fichier lui-même, et `binary(file file.content_type)` le renvoie. `Err({status error})` sinon, que `?` répond : 415 quand la requête n'est pas un tel formulaire, 400 quand il est illisible, 413 au-delà d'une limite. Options, sous la limite de corps : `{max_file: 5000000}` (le plus gros fichier, en octets), `{max_files: 20}`, `{max_parts: 100}`, `{max_field: 1048576}` (le plus gros champ qui n'est pas un fichier). |
| `file.save(path)` | Écrit un fichier de `req.multipart()` sous un chemin du dossier de l'application (ses dossiers sont créés) : `Ok(chemin)` ou `Err(message)`. Choisissez le nom vous-même (`"uploads/{uuid()}.png"`) : celui donné par le navigateur est celui du visiteur. (`save(clé valeur options)` reste l'effet des îlots.) |

## Réponses

| Fonction | Effet |
|---|---|
| `html(content status)` | Une réponse HTML, à partir d'un texte ou d'une vue. |
| `json(value status)` | Une réponse JSON : les enregistrements sont des objets, les listes des tableaux. |
| `status(response code)` | La réponse avec un autre statut : `"Introuvable" \|> status(404)`. |
| `redirect(url code)` | Une redirection : 303 See Other (après un formulaire) sauf si donné : 301 (déplacé pour de bon), 302, 307 et 308 (la méthode et le corps sont gardés). |
| `with_header(response name value)` | La réponse avec un en-tête. |
| `with_cookie(response name value options)` | La réponse avec un cookie (HttpOnly, SameSite=Lax, Secure en production et sur le HTTPS du serveur). Options : `{max_age path same_site http_only secure}` ; `{max_age: 0}` le supprime. |
| `send_file(path options)` | Le contenu d'un fichier, avec son type, son `ETag` et son `Last-Modified` : un gros fichier est lu sur le disque par morceaux à mesure que le client les prend, `Range` reçoit une partie (206), `If-Modified-Since` un 304. `{download: "facture.pdf"}` demande au navigateur de l'enregistrer sous ce nom. Pour un chemin qui vient de la requête, nommez le dossier où il doit rester : `send_file(req.params.path {root: "uploads"})` répond 404 à `..` et aux fichiers cachés (`.env`), comme `assets`. |
| `binary(bytes content_type)` | Une réponse dont le corps est des octets, envoyés tels quels : une liste de nombres entiers de 0 à 255 (`binary(req.bytes() "image/png")`), un fichier de `req.multipart()` (`binary(file file.content_type)`), ou le texte en Base64 que garde un champ `:binary` d'un modèle (`binary(photo.image "image/png")`). `application/octet-stream` quand le type n'est pas donné. Pour un fichier du disque, `send_file` le lit par morceaux. |
| `no_content()` | Une réponse vide (204). |
| `problem(status detail)` | Une erreur JSON : `problem(422 "le titre manque")` donne `{"error": "le titre manque"}`. |

## Sessions

| Fonction | Effet |
|---|---|
| `with_session(response session options)` | La réponse avec la session écrite : un enregistrement, relu par `req.session()` aux requêtes suivantes. Par défaut elle est dans son cookie, signé avec `APP_KEY` (le visiteur peut le lire, pas le changer) ; avec `settings(app {session: {store: :kv}})` elle est gardée sur le serveur, dans le stockage clé-valeur, et le cookie ne contient qu'un id tiré au hasard, signé. Le cookie est `HttpOnly`, `SameSite=Lax`, `Secure` en production, et dure 30 jours (`settings(app {session: {ttl: secondes}})`). Option : `{renew: true}`, un nouvel id pour une session gardée sur le serveur (à une connexion : l'id que le visiteur avait avant ne marche plus). |
| `clear_session(response)` | La réponse qui met fin à la session : son cookie est supprimé, et, gardée sur le serveur, son enregistrement aussi. |

## auth

| Fonction | Effet |
|---|---|
| `auth.accounts(app options)` | Des comptes pour l'application : les pages `/register`, `/login`, `/logout`, `/forgot-password`, `/reset-password`, `/account` et `/two-factor`, dans le thème intégré, en anglais ou en français (`settings(app {lang})`), et la table `users`. Les mots de passe sont hachés avec Argon2id, les échecs sont comptés (5, puis 15 minutes), les liens de réinitialisation sont signés et ne servent qu'une fois, les codes à deux facteurs marchent avec toute application d'authentification. Options : `{prefix: "/auth" home: "/dashboard" name: "Mon appli" url: "https://example.com" secret previous_secret registration: false two_factor: false admins: ["moi@example.com"] session_ttl: 2592000 throttle: {attempts: 5 minutes: 15} mailer: fn(lien) hasher: :fast_for_tests}`. |
| `auth.login_required` | Un middleware qui laisse passer les utilisateurs connectés : les visiteurs sont envoyés à la page de connexion et reviennent ensuite ; les clients qui ne demandent pas une page (`Accept: application/json`) reçoivent `401`. Pour une route (`on_get(app "/dashboard" tableau [auth.login_required])`), un groupe (`mount`) ou toute l'application (`middleware(app auth.login_required)` : les pages de connexion restent ouvertes). |
| `auth.admin_required` | Un middleware qui laisse passer les administrateurs (`admin` est vrai sur leur ligne) : `403` pour les autres utilisateurs, la page de connexion pour les visiteurs. |
| `auth.users` | Le modèle des utilisateurs, à interroger comme tout modèle (`auth.users \|> where(:admin true) \|> db.all`) ou à lister dans une API (`resource(app "/api/users" auth.users [:list :show])`) : `{id email name admin two_factor created_at updated_at}`. Il ne contient jamais le mot de passe ni le secret à deux facteurs. |
| `auth.login(credentials)` | Connecte un utilisateur depuis un handler, pour une API : `auth.login({email password code})` donne `Ok(réponse)`, l'utilisateur en JSON avec le cookie de sa connexion, ou `Err({status error reason})`, où `reason` vaut `credentials`, `code_required`, `code`, `too_many` (avec `retry_after`, en secondes) ou `other_site`. Les échecs sont comptés avec ceux de la page de connexion. |
| `auth.logout()` | Déconnecte l'utilisateur de la requête depuis un handler, pour une API : `Ok(réponse)`, une réponse vide qui reprend le cookie de la connexion, ou `Err({status: 403 ...})` pour une requête d'un autre site. |
| `auth.create_user(user)` | Crée un utilisateur depuis le code, avec les règles de la page d'inscription : `auth.create_user({email: "ada@example.com" name: "Ada" password: "..." admin: true})` donne `Ok(utilisateur)`, ou `Err({status: 422 error fields})`. |
| `auth.set_password(id password)` | Donne un nouveau mot de passe à un utilisateur (son identifiant, ou son enregistrement) : `Ok(utilisateur)` ou `Err(...)`. Ses sessions et ses liens de réinitialisation prennent fin. |
| `auth.logout_everywhere(user)` | Déconnecte un utilisateur (son enregistrement, ou son identifiant) partout : toutes ses connexions, sur tous ses appareils, prennent fin à leur prochaine requête ; son mot de passe reste. `Ok(utilisateur)`, ou `Err({status: 404 ...})` sans un tel utilisateur. Avec `settings(app {session: {store: :kv}})` les connexions gardées sur le serveur sont aussi supprimées. |

## Middlewares

| Fonction | Effet |
|---|---|
| `next(req)` | Exécute la suite de la chaîne (les middlewares suivants, puis le handler) et renvoie sa réponse `{status headers body}`. |

## mw

| Fonction | Effet |
|---|---|
| `mw.security_headers(options)` | Les en-têtes de sécurité : Content-Security-Policy (WebAssembly permis), HSTS, X-Content-Type-Options, X-Frame-Options, Referrer-Policy, Permissions-Policy, Cross-Origin-Opener-Policy. Options : `{csp: "..."}`. |
| `mw.cors(origins options)` | CORS : les origines autorisées à appeler l'API (`"*"` pour toutes), et les réponses aux requêtes préalables. |
| `mw.rate_limit(limit)` | Au plus ce nombre de requêtes par minute et par adresse ; ensuite 429 avec Retry-After. Ou un débit avec une rafale : `mw.rate_limit({per_second: 20 burst: 100})` laisse une adresse envoyer 100 requêtes d'un coup, puis 20 par seconde (`per_minute` aussi ; `burst` vaut le débit quand il n'est pas donné). |
| `mw.logger()` | Une ligne par requête sur la sortie standard : méthode, chemin, statut, durée. |
| `mw.compress()` | Brotli ou gzip pour les textes, le JSON, le SVG et le WebAssembly de 1 ko ou plus, comme le navigateur les préfère (`Accept-Encoding` et ses qualités ; Brotli à égalité) ; calculé une fois pour les réponses en cache. Les images, les archives et les corps faits au fil du temps passent tels quels. |
| `mw.timeout(seconds)` | Une requête qui prend plus que ce nombre de secondes reçoit 503 : son handler est arrêté à son prochain appel à la base, au stockage clé-valeur ou à la requête, et un calcul sans tels appels est arrêté par un budget d'appels (en quelques fois la limite) ; une réponse qui arrive en retard est remplacée par le 503. Pas interrompu : une fonction de Rythme qui attend (`sleep`, `http_get`), et les tâches sur d'autres cœurs. Pour une route, un groupe (`mount`) ou toute l'application ; la plus courte s'applique. |
| `mw.concurrency(limit)` | Au plus ce nombre de requêtes en cours à la fois, comptées par tous les workers : les autres reçoivent 503 avec `Retry-After: 1` tout de suite. Pour une route coûteuse (`on_get(app "/rapport" rapport [mw.concurrency(2)])`), pour que les workers restent libres pour les autres ; un groupe ou toute l'application aussi. |
| `mw.decompress(options)` | Lit décompressés les corps envoyés compressés (`Content-Encoding: gzip`, `deflate` ou `br`), pour toutes les requêtes de l'application, avant les autres middlewares : `req.body()` et `req.json()` voient ce qui a été envoyé. Jamais plus que la limite de corps une fois décompressé (`{max: 10000000}` pour une autre) : au-delà, 413, sans décompresser le reste ; 400 quand le corps n'est pas ce que dit son codage, 415 pour un autre codage. |
| `mw.request_id()` | Un `X-Request-Id` sur chaque réponse (celui reçu, ou un nouveau). |
| `mw.timing()` | Un en-tête `Server-Timing` : le temps passé sur la requête, affiché par les outils des navigateurs. |
| `mw.basic_auth(user password)` | L'authentification HTTP Basic (comparée en temps constant). Pour une partie du site : donnez-la à une route, ou à une application placée sous un préfixe par `mount`. |
| `mw.bearer(token)` | Exige `Authorization: Bearer <jeton>` (comparé en temps constant). Pour une partie du site : donnez-le à une route, ou à une application placée sous un préfixe par `mount`. |
| `mw.body_limit(bytes)` | Refuse les corps plus grands que cela (413). |
| `mw.headers(headers)` | Des en-têtes ajoutés à chaque réponse : `mw.headers({"x-powered-by": "Facile"})`. |
| `mw.cache_control(value)` | Un en-tête `Cache-Control` sur chaque réponse. |
| `mw.https()` | Derrière un proxy, redirige `http://` vers `https://` en production. Un serveur qui parle HTTPS lui-même (`settings(app {tls: ...})`) redirige depuis son port en clair : `{tls: {... redirect: 80}}`. |
| `mw.waf(options)` | Un pare-feu applicatif : refuse les injections SQL, le XSS, la remontée de dossiers, Log4Shell et les injections de commandes dans les chemins, les requêtes et les en-têtes (403). `{headers: false}` ne lit que le chemin et la requête. |
| `mw.block_bots()` | Refuse les robots d'attaque et les chemins qu'ils sondent (`/.env`, `/wp-admin`...). |
| `mw.csrf(options)` | Refuse les requêtes POST, PUT, PATCH et DELETE envoyées par un autre site (Origin et Sec-Fetch-Site vérifiés). Options : `{trusted_origins: ["https://app.example.com"]}` (d'autres origines autorisées à écrire : une interface servie ailleurs ; la permettre dans `mw.cors` ne la rend pas fiable ici), `{exempt: ["/auth/callback"]}` (des chemins qui ne sont pas vérifiés, avec ce qui est dessous). |
| `mw.idempotency(options)` | Un POST ou PATCH portant un en-tête `Idempotency-Key` ne s'exécute qu'une fois : renvoyé, il reçoit la première réponse, marquée `Idempotent-Replayed: true`. Gardée 24 heures (`{ttl: secondes}`), partagée par les workers ; avec `{store: :kv}`, gardée dans le stockage clé-valeur de l'application et partagée par tous les serveurs qui partagent sa base. La même clé avec une autre requête : 422 ; pendant que la première s'exécute : 409. |
| `mw.ip_filter(options)` | Admet des adresses ou les refuse : `mw.ip_filter({allow: ["203.0.113.7" "10.0.0.0/8" :private] deny: ["198.51.100.0/24"]})`. Des adresses et des réseaux (CIDR), IPv4 et IPv6 ; `:private` désigne les réseaux privés et cette machine. `deny` l'emporte toujours ; avec `allow`, seules ses adresses entrent ; les autres reçoivent 403. L'adresse est celle que lit `settings(app {client_ip})`. Pour une partie du site : une route, ou un groupe sous `mount`. |
| `mw.host_filter(hosts)` | Ne répond qu'aux requêtes adressées à ces noms : `mw.host_filter(["example.com" "*.example.com" :localhost])` (`*.example.com` désigne tous les noms sous `example.com`, pas `example.com` lui-même ; `:localhost` désigne `localhost`, `127.0.0.1` et `[::1]` ; les ports sont ignorés). Un autre `Host` reçoit 421, son absence 400 : un `Host` forgé n'atteint jamais les liens que l'application écrit. |
| `mw.api_key(keys options)` | Exige l'une de ces clés dans l'en-tête `X-Api-Key` (comparée en temps constant ; 401 sinon) : `mw.api_key([cle_d_ada cle_de_grace])`. Options : `{header: "x-partner-key"}` (un autre en-tête), `{query: "api_key"}` (la clé peut aussi venir dans l'adresse, `?api_key=...`). Pour une partie du site : une route, ou un groupe sous `mount`. |
| `mw.maintenance(options)` | Répond 503 avec `Retry-After` à chaque requête pendant la maintenance du site : quand la variable d'environnement `MAINTENANCE` est définie (à autre chose que `0`, `false`, `off` ou `no`) au démarrage, ou avec `{on: true}`. Options : `{retry_after: 600}` (secondes ; 300 par défaut), `{message: "De retour à 18 h."}`, `{allow: ["203.0.113.7" :private]}` (des adresses encore admises), `{exempt: ["/health"]}` (des chemins encore servis). Les navigateurs reçoivent une page, les programmes du JSON. |
| `mw.etag()` | Un `ETag` sur les réponses `GET` et `HEAD` des handlers (200, jusqu'à 4 Mio), et `304` sans le corps quand le navigateur a déjà cette version (`If-None-Match`). Calculé une fois pour les réponses en cache. Les fichiers statiques ont déjà le leur. |
| `mw.signature(secret options)` | Vérifie que le corps d'une requête a été signé par qui partage le secret (webhooks) : un HMAC-SHA256 comparé en temps constant, 401 sinon. `{provider: :github}`, `:stripe`, `:slack` ou `:shopify` lisent la signature comme chacun l'envoie, avec son heure quand elle en a une (5 minutes au plus, `{tolerance: secondes}`). Pour un autre expéditeur : `{header: "x-signature"}`, avec `prefix: "sha256="`, `encoding: :base64` (:hex par défaut) et `timestamp: "x-timestamp"` (un en-tête portant l'heure en secondes ; c'est alors `<heure>.<corps>` qui est signé). Donnez-le à la route qui reçoit le webhook. |
| `mw.shield(options)` | Toutes les protections d'un coup : WAF, robots, en-têtes de sécurité, CSRF, 300 requêtes par minute, compression, identifiants de requête. Options : `{preset: :strict}` (HTTPS, bannissements automatiques, limites et en-têtes plus stricts) ou `{preset: :api}` (JSON seulement, sans CSRF), `{without: [:block_bots]}`, `{rate_limit: 600}` ou `{rate_limit: {per_second: 20 burst: 100}}`, `{body_limit: 1000000}`, `{csp: "..."}`, `{csrf: {trusted_origins: ["https://app.example.com"] exempt: ["/auth/callback"]}}`, `{error_format: :problem}` (les refus en application/problem+json avec `code` et `request_id` ; :json par défaut, :text, :empty), `{log: true}` (une ligne par requête refusée), `{on_event: fn(event)}` (appelée à chaque refus : `{guard code status enforced ip method path request_id}`), `{monitor: true}` ou `{monitor: [:waf]}` (celles-ci observent seulement : ce qu'elles refuseraient est compté et signalé, et passe). |
| `hmac_sha256(secret text)` | Le HMAC-SHA256 d'un texte avec un secret, en 64 chiffres hexadécimaux : la signature que vérifie `mw.signature`, pour signer ce que vous envoyez à un autre serveur. |

## WebSocket

| Fonction | Effet |
|---|---|
| `on_ws(app path handler options)` | L'application avec une route WebSocket : `on_ws(app "/chat/:nom" chat)`. Le handler reçoit chaque événement d'un socket, `{type id req rooms text binary data code reason json}` où `type` vaut `:open`, `:message` ou `:close`, et renvoie la liste de ce qu'il faut faire, construite avec `ws` (`[ws.send("bonjour")]`, ou `[]`). En option : `{origins: ["https://chat.example.com"]}` (les sites dont les pages peuvent se connecter : l'adresse de l'application elle-même par défaut, `:any` pour tous), `{max_message: 65536}` (en octets, 1 Mio par défaut), `{idle: 90}` (un socket silencieux pendant ce nombre de secondes est fermé), `{ping: 30}` (un socket silencieux reçoit un ping à cet intervalle ; 0 pour jamais), `{max_connections: 10000}`, `{protocols: ["chat.v1"]}`, `{middlewares: [auth.login_required]}`. |
| `event.json()` | Le texte d'un message lu comme du JSON : `Ok(valeur)` ou `Err(message)`. |
| `ws.send(message)` | Une action pour le handler d'un socket : envoie un message au socket de l'événement. Un texte part tel quel, toute autre valeur en JSON. |
| `ws.send_json(value)` | Une action : envoie une valeur en JSON au socket de l'événement (un texte aussi : `"salut"` part avec ses guillemets). |
| `ws.send_binary(bytes)` | Une action : envoie un message binaire, une liste d'octets (`bytes("texte")`, `[137 80 78 71]`). |
| `ws.join(room)` | Une action : met le socket de l'événement dans un salon. Il reçoit alors ce qui y est diffusé ou publié, sur n'importe quel worker. Un socket quitte ses salons quand il se ferme. |
| `ws.leave(room)` | Une action : sort le socket de l'événement d'un salon. |
| `ws.broadcast(room message options)` | Une action : envoie un message à tous les sockets d'un salon, l'émetteur aussi s'il y est. En option : `{except: event.id}` (tous sauf ce socket), `{binary: true}` (le message est une liste d'octets). |
| `ws.close(code reason)` | Une action : ferme le socket de l'événement, avec un code (1000 par défaut ; les vôtres vont de 3000 à 4999) et une courte raison. Ce qui la suit dans la liste n'est pas envoyé. |
| `ws.publish(room message options)` | Envoie un message à tous les sockets d'un salon, tout de suite, depuis n'importe quel handler (une route ordinaire après un `POST`, `on_start`, une tâche) : `ws.publish("commandes" {id: 42 etat: "payee"})`. Renvoie le nombre de sockets du salon. Même message et mêmes options que `ws.broadcast`. |
| `ws.count(room)` | Le nombre de sockets d'un salon, sur tous les workers. |

## Flux et Server-Sent Events

| Fonction | Effet |
|---|---|
| `on_sse(app path handler options)` | L'application avec une route de Server-Sent Events (`EventSource` dans le navigateur) : `on_sse(app "/events" direct)`. Le handler reçoit la requête et renvoie ce qu'il faut faire quand un client se connecte, construit avec `sse` (`[sse.join("commandes") sse.send("bonjour")]`), ou une réponse qui refuse (`Err(:forbidden)`). La connexion reste alors ouverte : `sse.publish(salon événement)` atteint son client. Options : `{keep_alive: 15}` (secondes entre les commentaires qui gardent ouverte une connexion silencieuse ; 0 pour aucun), `{retry: 5000}` (ce qu'attend le navigateur avant de se reconnecter, en millisecondes), `{max_connections: 10000}` (sur tous les workers ; au-delà, 503), `{middlewares: [auth.login_required]}`. |
| `stream(state step options)` | Une réponse dont le corps est fait au fil du temps par une fonction : `step(état)` donne `Some([morceau état_suivant])`, ou `None` à la fin ; un morceau est un texte ou des octets. Le worker l'appelle quand le client a pris ce qui précédait ; `{every: 1000}` : pas plus souvent que chaque seconde. `{content_type: "application/x-ndjson"}` (du texte quand il n'est pas donné). La requête est terminée quand elle tourne : mettez dans l'état ce dont elle a besoin. |
| `sse.send(event)` | Une action pour le handler de `on_sse` : envoie un événement au client qui se connecte. Un texte est sa donnée ; un enregistrement dit `{event data id retry comment}` (une `data` qui n'est pas un texte part en JSON) ; toute autre valeur est sa donnée, en JSON. |
| `sse.join(room)` | Une action pour le handler de `on_sse` : met le client dans un salon. Il reçoit alors ce qui y est publié, depuis n'importe quel worker. Il quitte ses salons quand il s'en va. |
| `sse.publish(room event)` | Envoie un événement à chaque client d'un salon, tout de suite, depuis n'importe quel handler (une route après un `POST`, `on_start`, une tâche) : `sse.publish("commandes" {event: "paid" data: {id: 42} id: "42"})`. Renvoie combien de clients l'ont reçu. |
| `sse.count(room)` | Combien de clients a un salon, sur tous les workers. |
| `sse.stream(state step options)` | Une réponse de Server-Sent Events faite par une fonction : `step(état)` donne `Some([événement état_suivant])`, ou `None` à la fin. Le worker l'appelle quand le client a pris l'événement d'avant ; `{every: 1000}` : pas plus souvent que chaque seconde ; `{keep_alive: 15}` comme pour `on_sse`. La requête est terminée quand elle tourne : mettez dans l'état ce dont elle a besoin. |

## Pages et vues

| Fonction | Effet |
|---|---|
| `page(settings content...)` | Une page HTML entière. Réglages : `{title description lang url image icon css: [...] js: [...] style head: [...] json_ld theme_color alternates noindex nofollow robots status}` ; pour les moteurs de recherche et les réseaux sociaux, `type` (celui d'Open Graph, `"website"` sans lui), `site_name`, `locale` (`"fr_FR"`), `twitter` (`"@boutique"`), `title_template` (`"%s · Boutique"` : le `<title>`, `%s` étant celui de la page) et `base_url` (`"https://boutique.example.com"` : l'URL canonique, l'image et les autres langues rendues absolues), chacun donné aussi une fois pour toutes les pages par `settings(app {...})` ; `style: "..."` est du CSS écrit dans la page, permis par son empreinte ; le thème intégré (`theme: true`, `:light`, `:dark`), les changements de page animés (`transitions: true`), les pages suivantes chargées avant le clic (`prefetch` et `prerender` : `:hover`, `:press`, `:visible`). Un autre réglage est une erreur, dite avec le plus proche. |
| `with_csp(response sources)` | La réponse avec des sources ajoutées à sa Content-Security-Policy, pour elle seule : `with_csp(res "script-src https://cdn.example.com")`. |
| `island(component props)` | Un composant calculé sur le serveur puis animé dans le navigateur par WebAssembly : `island(compteur.component {depart: 0})`. |
| `stylesheet(href)` | Un `<link rel="stylesheet">`. |
| `script(src)` | Un `<script type="module">` chargé depuis un fichier. |
| `meta(attributes)` | Un élément `<meta>` : `meta({name: "author" content: "Ada"})`. |
| `template(name values)` | Un fichier du dossier `templates/` de l'application, rendu avec minijinja (le langage de Jinja : `{{ title }}`, `{% for %}`, `{% if %}`, des filtres, `{% extends "base.html" %}` et `{% block %}`, `{% include %}`, des macros), avec un enregistrement de valeurs : `template("taches.html" {title: "Tâches" taches: db.all(taches)})`. Les valeurs sont échappées dans les fichiers `.html`, `.htm` et `.xml` (`\|safe` pour du HTML de confiance ; une vue donnée est écrite en HTML). Le résultat est une vue : un handler la renvoie en HTML, une page la contient. Les fichiers sont lus au chargement de l'application, et une erreur l'arrête avec le fichier et la ligne ; `facile dev` les recharge quand ils changent. |
| `h(tag attributes children)` | N'importe quel élément HTML : `h("input" {name: "q"})`, `h("mon-widget" "texte")`. |
| `raw(html)` | Du HTML écrit tel quel, sans échappement (seulement pour du HTML de confiance). |
| `fragment(children ...)` | Plusieurs enfants sans élément autour. |
| `render(view)` | Le HTML d'une vue, en texte. |
| `markdown(text)` | Du Markdown en vue : titres avec ancres, emphase, code (Rythme coloré), liens, listes, citations, tableaux. Le HTML du texte est affiché comme du texte. |
| `toc(text)` | Les titres d'un texte Markdown : `[{level title anchor}]`, pour une table des matières. |
| `highlight(code)` | Du code Rythme, coloré (`<span class="tok-keyword">`...). |

## Îlots : effets

| Fonction | Effet |
|---|---|
| `with_effects(state effects)` | Ce que renvoie `init` ou `update` pour demander des effets au navigateur avec le nouvel état : `with_effects(s [after(1000 :tic)])`. |
| `fetch_json(url to_message)` | Va chercher du JSON ; son résultat arrive à `update` comme `to_message(Ok(valeur))` ou `to_message(Err(message))`. |
| `send_json(method url body to_message)` | Envoie du JSON (`:post`, `:put`, `:patch`, `:delete`) ; la réponse arrive à `update` comme pour `fetch_json`. |
| `after(milliseconds message)` | Donne le message à `update` après ce nombre de millisecondes. |
| `save(key value options)` | Garde une valeur dans le navigateur (localStorage), en JSON. `{storage: :session}` la garde plutôt dans le sessionStorage de l'onglet : partie quand l'onglet se ferme, et pas vue des autres onglets. |
| `load(key to_message options)` | Lit une valeur gardée par `save` : `to_message(Some(valeur))` ou `to_message(None)`. `{storage: :session}` lit le sessionStorage de l'onglet. |
| `navigate(url options)` | Va sur une autre page. `{reload: false}` change l'adresse sans charger de page : les îlots qui suivent `location` reçoivent la nouvelle (une adresse du site seulement ; un autre site est toujours chargé). `{replace: true}` prend la place de l'adresse actuelle dans l'historique au lieu d'en ajouter une. |
| `location(to_message)` | Suit l'adresse de la page : `to_message({path query hash url})` maintenant, puis à chaque changement fait sans recharger : `navigate(url {reload: false})`, les boutons précédent et suivant, et les liens de l'îlot vers le même site, qui changent alors l'adresse sans charger de page (sauf ceux qui ont `target`, `download` ou `rel: "external"`). `query` est un enregistrement de textes : `get(loc.query "tab")`. |
| `focus(selector)` | Met le focus sur un élément de la page (`"#nom"`). |
| `ws_open(url to_message)` | Ouvre le WebSocket de l'îlot (`"/chat/ada"`, ou une adresse `wss://` entière). Chaque événement arrive à `update` comme `to_message({type text code reason})`, où `type` vaut `:open`, `:message` ou `:close`. Une connexion qui tombe est rouverte, en attendant plus longtemps à chaque fois (1 s, 2 s, 4 s... jusqu'à 30 s). Un îlot a un socket : en ouvrir un autre ferme le premier. |
| `ws_send(message)` | Envoie un message sur le socket de l'îlot : un texte tel quel, toute autre valeur en JSON. Ce qui est envoyé avant l'ouverture du socket part à son ouverture. |
| `sse_open(url to_message options)` | Écoute des Server-Sent Events (une route de `on_sse`, ou `sse.stream`) : chaque événement arrive à `update` comme `to_message({type event data id})`, où `type` vaut `:open`, `:message` ou `:error` (la connexion est tombée ; le navigateur se reconnecte de lui-même, en envoyant l'`id` du dernier événement). Les événements sans nom arrivent ; ceux qui en ont un, quand ils sont nommés : `{events: ["paid"]}`. Un îlot écoute une adresse : en ouvrir une autre ferme la première. |
| `sse_close()` | Arrête d'écouter les événements de l'îlot, pour de bon. |
| `ws_close()` | Ferme le socket de l'îlot, pour de bon : il n'est pas rouvert. |
| `query(key url to_message options)` | Des données partagées, gardées dans la page sous une clé : tous les îlots qui demandent `"tasks"` montrent les mêmes données, cherchées une seule fois. `to_message(Ok(valeur))` arrive tout de suite quand la page a déjà les données, puis à chaque fois qu'elles changent (cherchées à nouveau, `mutate`, `invalidate`, `set_query`) ; `to_message(Err(message))` quand la requête échoue. Des données déjà là sont cherchées à nouveau derrière, sauf si elles ont moins de `{stale: secondes}`. |
| `mutate(method url body to_message options)` | Envoie un changement en JSON, comme `send_json` ; une fois réussi, les requêtes dont la clé commence par l'une de `{invalidates: ["tasks"]}` sont cherchées à nouveau, et tous les îlots qui les montrent reçoivent les données fraîches. |
| `invalidate(keys)` | Cherche à nouveau les requêtes dont la clé commence par cette clé (ou l'une d'une liste) : `invalidate("tasks")` recharge `"tasks"`, `"tasks/7"`... |
| `set_query(key value)` | Remplace tout de suite les données d'une requête, dans tous les îlots qui les montrent, sans requête : une mise à jour optimiste, avant `mutate`. |
| `drop_query(key)` | L'îlot cesse de montrer les données d'une clé : il n'est plus prévenu quand elles changent, et la clé n'est plus cherchée à nouveau pour lui. Pour un îlot qui passe d'une clé à une autre (une page d'une liste, un filtre) : `[drop_query("tasks?page=1") query("tasks?page=2" url Loaded)]`. |
| `watch(key to_message options)` | Suit une valeur gardée par `save` : `to_message(Some(valeur))` ou `to_message(None)` maintenant, puis à chaque fois qu'un îlot de la page, ou un autre onglet, enregistre cette clé. Un état partagé par plusieurs îlots (un panier et son compteur). `{storage: :session}` suit le sessionStorage de l'onglet (les autres onglets ne le partagent pas). |
| `push3d(id impulse)` | Donne une poussée à un corps du `scene3d` de l'îlot : `push3d("ball" [0 5 0])` (une impulsion, en N·s : une masse de 1 kg part à 5 m/s). |
| `evaluate(code)` | Exécute un programme Rythme à part : `{ok output errors}`. Il s'arrête après quelques millions d'appels. |

## Îlots : des enregistrements dans le navigateur

| Fonction | Effet |
|---|---|
| `browser.save(collection record to_message)` | Un effet : garde un enregistrement dans une collection du navigateur (IndexedDB), avec un `id` donné par le navigateur quand il n'en a pas (1, 2, 3... dans chaque collection) ; un enregistrement avec un `id` remplace celui qui l'a. En option : `to_message(Ok(enregistrement avec son id))` ou `to_message(Err(message))`. |
| `browser.find(collection id to_message)` | Un effet : l'enregistrement d'une collection du navigateur qui a cet id : `to_message(Some(enregistrement))` ou `to_message(None)`. |
| `browser.all(collection to_message options)` | Un effet : les enregistrements d'une collection du navigateur, `to_message(Ok(liste))` ou `to_message(Err(message))`. Options : `{where: {done: false}}` (les enregistrements qui ont ces valeurs), `order_by: :title` ou `order_by: [:due :desc]`, `limit: 20`, `offset: 40`. |
| `browser.watch(collection to_message options)` | Un effet : comme `browser.all`, puis à nouveau chaque fois que la collection change, dans cette page ou dans un autre onglet du site. Un par collection et par îlot : redemander remplace les options. |
| `browser.delete(collection id to_message)` | Un effet : supprime l'enregistrement de cet id d'une collection du navigateur. En option : `to_message(Ok(true))` s'il était là, `Ok(false)` sinon. |
| `browser.clear(collection to_message)` | Un effet : supprime tous les enregistrements d'une collection du navigateur. En option : `to_message(Ok(combien il y en avait))`. |

## Îlots : 3D

| Fonction | Effet |
|---|---|
| `scene3d(scene)` | De la 3D dans la vue d'un îlot : un `<canvas>` dessiné avec WebGL 2. `{camera: {position look_at fov} lights: [{type: :directional position intensity shadow}] meshes: [{id geometry: {type: :box size} material: {color roughness metalness} position rotation scale body: {mass restitution friction velocity force}}] background gravity controls: :orbit paused}`. Les maillages qui ont un `body` tombent, se heurtent et se poussent (`push3d`). `on_frame: F` donne `F({time dt bodies})` avant chaque image (ou toutes les `every` millisecondes), avec la place des corps nommés par `report` ; `on_pointer`, `on_key` et `on_collision` donnent ce qui se passe sur le canvas. `class`, `id`, `style` et `label` vont au canvas. |

## Modèles et requêtes

| Fonction | Effet |
|---|---|
| `model(table fields options)` | Un modèle : une table et ses champs. `model("taches" {titre: :text fait: field(:bool {default: false})})`. Options : `{timestamps: false}`, `{id: :uuid}` ou `{id: :text}` (la sorte de `id`, un entier fait par la base sans cela), `{unique: [[:membre :equipe]]}` et `{index: [[:equipe :role]]}` (des champs uniques, ou indexés, ensemble). Un modèle est aussi la requête de toutes ses lignes. |
| `field(kind options)` | Un champ avec des règles : `field(:text {required: true min: 3 max: 120 unique: true email: true one_of: [...] default: "x" index: true})`. Sortes : :text, :int, :float, :bool, :date, :datetime, :time, :json, :uuid, :binary. `column: "e_mail"` le garde sous un autre nom de colonne ; `fulltext: true` prépare un texte pour `:matches`. |
| `belongs_to(table options)` | Une relation vers une ligne d'une autre table : `projet: belongs_to("projets")` enregistre `projet_id` ; `include(q :projet)` ajoute la ligne. La ligne doit exister (409 sinon), et `on_delete` dit ce que fait sa suppression : `:restrict` (par défaut : refusée tant que des lignes lui appartiennent), `:cascade`, `:set_null`, ou `:ignore` (rien n'est vérifié). |
| `has_many(table field)` | Les lignes d'une autre table qui renvoient à celle-ci : `taches: has_many("taches" :projet)` ; `include(q :taches)` les ajoute. À travers une table entre les deux (plusieurs à plusieurs) : `etiquettes: has_many("etiquettes" {through: "articles_etiquettes"})`. |
| `where(query field operator value)` | Garde les lignes où le champ a la valeur (`where(q :fait false)`), ou le compare : `where(q :prix "<" 10)`, `:contains`, `:starts_with`, `:ends_with` (sans la casse), `:like` et `:ilike` (`%` un texte quelconque, `_` un caractère), `:matches` (chaque mot de la valeur, en mot entier), `:in`, `:not_in`, `:between [10 20]`, `:is_null`, `:not_null`. |
| `where_not(query field operator value)` | Garde les lignes pour lesquelles la condition est fausse : `where_not(q :statut "fermee")`, `where_not(q :prix :between [10 20])`. Avec une liste de conditions, les lignes qui ne les remplissent pas toutes. Une ligne dont le champ est vide n'est pas gardée (comme en SQL) : ajoutez `where_any` avec `:is_null` pour la garder. |
| `where_any(query conditions)` | Garde les lignes qui remplissent l'une des conditions : `where_any(q [[:ville "Paris"] [:ville "Lyon"]])`. Une condition peut être une liste de conditions à remplir toutes (`[[:a 1] [:b 2]]`), ou le contraire d'une condition (`[:not [:a 1]]`). |
| `search(query fields text)` | Les lignes où l'un des champs contient le texte (sans tenir compte de la casse). |
| `order_by(query field direction)` | Trie les lignes selon un champ, :asc (par défaut) ou :desc ; plusieurs appels trient selon plusieurs champs. |
| `limit(query n)` | Au plus n lignes. |
| `offset(query n)` | Saute les n premières lignes. |
| `include(query relation)` | Ajoute une relation à chaque ligne (`belongs_to` ou `has_many`), en une requête de plus, pas une par ligne (deux pour un `has_many` à travers une autre table). |
| `pick(query fields)` | Seulement ces champs dans les enregistrements. |

## db

| Fonction | Effet |
|---|---|
| `db.all(query)` | Les lignes d'une requête, en liste d'enregistrements. |
| `db.first(query)` | La première ligne : `Some(enregistrement)` ou `None`. |
| `db.find(model id)` | La ligne de cet id : `Some(enregistrement)` ou `None`. |
| `db.count(query)` | Le nombre de lignes. |
| `db.exists(query)` | Si la requête a des lignes. |
| `db.sum(query field)` | La somme d'un champ : `Some(n)`, ou `None` sans lignes. |
| `db.avg(query field)` | La moyenne d'un champ : `Some(x)` ou `None`. |
| `db.min(query field)` | La plus petite valeur : `Some(x)` ou `None`. |
| `db.max(query field)` | La plus grande valeur : `Some(x)` ou `None`. |
| `db.count_by(query field)` | Combien de lignes pour chaque valeur d'un champ, en Dict. |
| `db.insert(model record)` | Ajoute une ligne, vérifiée par les règles des champs : `Ok(enregistrement avec son id)` ou `Err({status: 422 error fields})` (statut 409 quand une valeur unique est déjà prise). |
| `db.insert_all(model records)` | Ajoute plusieurs lignes, toutes ou aucune : `Ok(enregistrements)` ou la première `Err`. |
| `db.update(model id changes)` | Change les champs donnés d'une ligne : `Ok(enregistrement)`, `Err(:not_found)` ou `Err({status: 422 ...})` (409 pour une valeur unique déjà prise). |
| `db.save(model record)` | Insère un enregistrement sans id, met à jour un enregistrement qui en a un. |
| `db.upsert(model record options)` | Insère l'enregistrement, ou change la ligne qui est déjà là : celle qui a son `id`, ou sa valeur d'un champ unique (`{on: :slug}`) ou de champs uniques ensemble (`{on: [:membre :equipe]}`). `Ok(enregistrement)` ou l'`Err` de `db.insert`. |
| `db.increment(by)` | Dans les changements de `db.update` et `db.update_where` : ajoute un nombre (1 sans rien) à ce que contient le champ, en une seule étape de la base : `db.update_where(q {vues: db.increment(1)})`. Un champ vide compte pour 0. |
| `db.decrement(by)` | `db.increment` de l'opposé : `db.update(comptes id {solde: db.decrement(50)})`. |
| `db.update_where(query changes)` | Change toutes les lignes d'une requête : `Ok(nombre de lignes)`. |
| `db.delete(model id)` | Supprime une ligne : si elle existait. Les lignes qui lui appartiennent suivent leur `on_delete` ; quand l'une d'elles la retient (`:restrict`), `Err({status: 409 error})` et rien n'est supprimé. |
| `db.delete_where(query)` | Supprime les lignes d'une requête : combien (ou `Err({status: 409 error})`, et rien de supprimé, quand des lignes d'un autre modèle en retiennent une). |
| `db.paginate(query page per_page)` | Une page de lignes : `{items page per_page total pages}` (20 par page sauf indication). |
| `db.transaction(function)` | Exécute la fonction dans une transaction : gardée si elle renvoie autre chose que `Err(...)`, annulée sinon. Quand la base signale un conflit avec une autre transaction (un interblocage, un échec de sérialisation), la fonction est exécutée de nouveau, cinq fois en tout. |
| `db.sql(sql parameters)` | Du SQL écrit à la main (SQLite, PostgreSQL, MySQL, Nuage DB), avec `?` pour les paramètres : `Ok(enregistrements)` pour une instruction qui lit, `Ok(nombre de lignes changées)` pour une qui écrit, ou `Err(message)`. |
| `db.open(url options)` | Une autre base, en plus de celle de l'application, à lire ou à copier avec `db.on` : `ancienne = db.open("sqlite://ancienne.db")`. Options : `{models: [...]}` y fait leurs tables, `{branch: "preview"}` et `{token: ...}` sont pour un serveur Nuage DB. |
| `db.on(database function)` | Exécute la fonction avec une autre base (ouverte par `db.open`) à la place de celle de l'application : tout ce que `db` y fait est fait là-bas. Son résultat : `lignes = db.on(ancienne fn() = db.all(taches))`. |
| `db.reset_branch(name)` | Sur un serveur Nuage DB : une branche oublie ce qui y a été écrit et contient de nouveau ce que contient sa base d'origine. `Ok(true)`, `Ok(false)` sans une telle branche, `Err(message)` sur une autre base. |
| `db.delete_branch(name)` | Sur un serveur Nuage DB : supprime une branche. `Ok(true)`, `Ok(false)` sans une telle branche, `Err(message)` sur une autre base. |
| `db.to_sql(query database)` | Le SQL que `db.all` envoie pour une requête, et ses paramètres : `{sql params}`. Dans le SQL de la base utilisée, ou de celle qui est nommée (`:sqlite`, `:postgres`, `:mysql`, `:nuage`). |
| `db.validate(model record)` | Vérifie un enregistrement selon les règles des champs, sans l'écrire. |

## Nuage DB, migrations et données de départ

| Fonction | Effet |
|---|---|
| `nuage(app folder)` | Nuage DB comme base de données : dans un dossier du projet pendant le développement (`nuage(app "data")` ; `data` sans dossier), sur un serveur Nuage DB quand `NUAGE_URL` et `NUAGE_TOKEN` sont définis, avec le même code. `NUAGE_URL` l'emporte sur `DATABASE_URL`, qui l'emporte sur le dossier. |
| `migrations(app migrations)` | Des migrations versionnées : une liste de `migration(...)`, ou le dossier qui en contient une par fichier (`migrations(app "migrations")`). Chacune s'exécute une fois, dans l'ordre de sa version, dans une transaction, au démarrage du serveur (avant que les tables de `models` soient créées ou complétées) et avec `facile db:migrate` ; la table `facile_migrations` retient celles qui sont passées. |
| `migration(version name steps)` | Une migration : `migration(2 "index_titres" "CREATE INDEX articles_titre ON articles (titre)")`. Une étape est du SQL dans un texte, un modèle (sa table est créée ou complétée), une fonction qui utilise `db` (elle échoue en renvoyant `Err(...)`), un enregistrement avec une étape par base (`{sqlite: "..." postgres: "..." default: "..."}` ; une base sans étape la saute), ou une liste d'étapes. |
| `seed(app function)` | Une fonction qui remplit la base de ses premières lignes : exécutée par `facile db:seed` seulement, jamais au démarrage du serveur (c'est `on_start`). |

## kv

| Fonction | Effet |
|---|---|
| `kv.get(key)` | La valeur gardée sous une clé : `Some(valeur)`, ou `None` s'il n'y en a pas ou qu'elle a expiré. |
| `kv.set(key value options)` | Garde une valeur (un texte, un nombre, une liste, un enregistrement...) sous une clé. Options : `{ttl: 60}` (elle expire après ce nombre de secondes), `{if_absent: true}` (seulement si la clé n'a pas de valeur : un verrou), `{if_present: true}`, `{keep_ttl: true}`. `true` quand la valeur a été écrite. |
| `kv.delete(key)` | Supprime une clé ; `true` si elle existait. |
| `kv.exists(key)` | Si une clé a une valeur. |
| `kv.incr(key by options)` | Ajoute à un compteur (1, ou `by`) en une étape, et donne sa nouvelle valeur. `{ttl: 60}` est l'expiration d'un compteur que cet appel crée : `kv.incr("visites:{ip}" 1 {ttl: 60})` compte par minute. |
| `kv.expire(key seconds)` | Fait expirer une clé après ce nombre de secondes ; `true` si la clé existe. |
| `kv.persist(key)` | Retire l'expiration d'une clé ; `true` si la clé existe. |
| `kv.ttl(key)` | Les secondes qu'il reste à une clé : `Some(secondes)`, ou `None` sans expiration (ou sans la clé). |
| `kv.keys(prefix)` | Les clés qui commencent par un préfixe (toutes, sans préfixe), triées. |
| `kv.clear()` | Supprime toutes les clés ; combien il y en avait. |
| `kv.remember(key seconds function)` | Un cache en un appel : la valeur gardée sous la clé, ou le résultat de la fonction, gardé ce nombre de secondes (`None` : pour de bon). |

## client (dans les tests)

| Fonction | Effet |
|---|---|
| `client.get(path options)` | Dans un test (`facile test`) : envoie `GET chemin` à l'application du projet, sans port, et donne la réponse, `{status headers body json}` (`json` est le corps lu comme du JSON, ou `None`). Options : `{headers: {accept: "text/html"} query: {page: 2}}`. `client.get(app chemin options)` interroge une application construite dans le test. Les cookies qu'une réponse pose sont renvoyés par les requêtes suivantes du test ; les redirections ne sont pas suivies. |
| `client.post(path options)` | Envoie `POST chemin`, avec un corps : `{json: {titre: "Lait"}}`, `{form: {email: "ada@example.com"}}`, `{body: "texte"}` (ou des octets, `{body: [137 80 78 71]}`) ou un formulaire avec des fichiers, `{multipart: {titre: "Bonjour" photo: {filename: "moi.png" content_type: "image/png" body: octets}}}` ; aussi `headers` et `query`. Donne `{status headers body json}` ; `res.bytes()` est son corps tel qu'il est arrivé. Avec une application en premier, interroge celle-là. |
| `client.put(path options)` | Envoie `PUT chemin`, comme `client.post`. |
| `client.patch(path options)` | Envoie `PATCH chemin`, comme `client.post`. |
| `client.delete(path options)` | Envoie `DELETE chemin`, comme `client.post`. |
| `client.request(method path options)` | Envoie une requête de n'importe quelle méthode : `client.request(:head "/")`, `client.request(:options "/api/taches")`. |
| `client.login(user)` | Connecte un utilisateur pour les requêtes suivantes du test, sans passer par la page de connexion : `client.login({email: "ada@example.com"})` crée l'utilisateur s'il n'existe pas (`name`, `password`, et `admin: true` pour un administrateur), et le donne. Demande `auth.accounts`. Avec une application en premier, connecte à celle-là. |
| `client.logout()` | Déconnecte : les requêtes suivantes du test viennent d'un visiteur. Les autres cookies sont gardés. Une connexion gardée sur le serveur (`settings(app {session: {store: :kv}})`) est supprimée du stockage, comme le fait la page de déconnexion. |
| `client.forget()` | Oublie tous les cookies : la requête suivante vient d'un nouveau visiteur. |
| `client.cookies()` | Les cookies que les réponses de ce test ont posés, par nom : `client.cookies().facile_session`. |

## Éléments HTML

Chacun s'appelle `tag()`, `tag(enfants)`, `tag(attributs)` ou `tag(attributs enfants)` ; `h("nom" ...)` donne les autres.

`div`, `span`, `p`, `a`, `h1`, `h2`, `h3`, `h4`, `h5`, `h6`, `ul`, `ol`, `li`, `nav`, `header`, `footer`, `main`, `section`, `article`, `aside`, `button`, `img`, `form`, `label`, `strong`, `em`, `code`, `pre`, `small`, `br`, `hr`, `textarea`, `video`, `audio`, `canvas`, `iframe`, `figure`, `figcaption`, `blockquote`, `mark`, `dl`, `dt`, `dd`, `details`, `summary`, `svg`, `table`, `thead`, `tbody`, `tr`, `th`, `td`, `kbd`, `abbr`, `cite`, `picture`, `address`, `fieldset`, `legend`, `output`, `progress`, `meter`, `dialog`
