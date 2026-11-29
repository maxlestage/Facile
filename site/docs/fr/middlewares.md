# Middlewares

Un middleware entoure les handlers : il voit la requête avant eux et la réponse après eux. Facile en a de deux sortes, qui se combinent.

## En Rythme : `fn(req next)`

```rythme
## Ajoute un en-tête à toutes les réponses.
fn signature(req next)
  res = next(req)
  with_header(res "x-servi-par" "Facile")
end

## Refuse ceux dont le panier est vide.
fn avec_un_panier(req next) = match get(req.session() "panier")
  Some(_) -> next(req)
  None -> redirect("/boutique")
end

## Donne une information aux handlers.
fn langue(req next) = next({..req langue: unwrap_or(req.cookie("langue") "fr")})

app("Site")
  |> middleware(signature)
  |> middleware(langue)
```

`next(req)` exécute la suite de la chaîne (les middlewares suivants, puis le handler) et renvoie sa réponse sous forme d'enregistrement `{status headers body}`, que le middleware peut lire et changer. Un middleware peut aussi répondre sans appeler `next`.

Les middlewares d'une application s'appliquent à **toutes les requêtes** auxquelles elle répond, dans l'ordre où ils ont été ajoutés : ses routes, les fichiers statiques d'`assets`, et les chemins sans route (les réponses `404` et `405`). Une barrière à vous garde aussi les fichiers. Pour ne protéger qu'une partie du site :

```rythme
admin = app("Admin") |> on_get("/" tableau) |> middleware(auth.admin_required)

app("Site")
  |> auth.accounts()
  |> on_get("/commande" commande [avec_un_panier])   # une route : un dernier argument
  |> mount("/admin" admin)                            # un groupe : une application sous un préfixe
```

Les middlewares d'une route passent après ceux de l'application, dans leur ordre (voir [Routes](/docs/routes)). `auth.login_required` et `auth.admin_required` sont deux middlewares de cette sorte, prêts à servir : ils laissent passer les utilisateurs connectés, et les administrateurs (voir [Authentification](/docs/authentication)).

### Fichiers statiques, `404` et `405`

```rythme
fn membres_seulement(req next) = match get(req.session() "membre")
  Some(_) -> next(req)
  None -> redirect("/connexion")
end

app("Club")
  |> on_get("/" accueil)
  |> assets("/fichiers" "prive")   # /fichiers/rapport.pdf demande aussi un membre
  |> middleware(membres_seulement)
```

| Requête | Ce que `next(req)` donne aux middlewares de l'application |
|---|---|
| une route | la réponse du handler |
| un fichier statique d'`assets` | son statut et ses en-têtes (`content-type`, `etag`, `cache-control`), avec un `body` vide : le contenu n'est pas copié. Renvoyée telle quelle, ou avec des en-têtes en plus, elle envoie le fichier, avec son `304` et son gzip comme d'habitude ; toute autre réponse est envoyée à sa place |
| un chemin sans route, une méthode que le chemin ne prend pas | le `404` ou le `405` que Facile répond (la réponse de `not_found` quand il y en a une) |

- Les middlewares d'un groupe (`middleware(groupe m)`, puis `mount(app "/admin" groupe)`) voient ce qui est sous son préfixe, après ceux de l'application : ses routes, ses fichiers, et les chemins sous `/admin` qui ne sont rien.
- Les fichiers de Facile lui-même (`/_facile/...` : le runtime des îlots, le thème) sont les mêmes pour tout le monde, et ne sont pas donnés à vos middlewares.
- Une application sans middleware écrit en Rythme ne paie rien pour cela : ses fichiers sont servis tout de suite, comme avant.
- Un fichier envoyé à travers un middleware (un fichier statique, ou `send_file`) garde ses octets tels quels : les images et les archives aussi.

## En Rust : `mw`

Les middlewares de `mw` sont écrits en Rust et tournent dans le moteur, avant le cache et avant Rythme. Ils ne coûtent presque rien.

| Middleware | Effet |
|---|---|
| `mw.shield()` | tout ce qui suit d'un coup : WAF, robots, en-têtes de sécurité, CSRF, 300 requêtes/min, compression, identifiants ; `mw.shield({preset: :strict})`, `{preset: :api}` et ses autres options sont dans [Sécurité](/docs/security) |
| `mw.security_headers()` | CSP (WebAssembly permis), HSTS en production, `X-Frame-Options`, `nosniff`, `Referrer-Policy`, `Permissions-Policy` |
| `mw.waf()` | refuse injections SQL, XSS, remontée de dossiers, Log4Shell, injections de commandes dans le chemin, la requête et les en-têtes (403) ; `mw.waf({headers: false})` laisse les en-têtes tranquilles |
| `mw.block_bots()` | refuse les robots d'attaque et les chemins qu'ils sondent (`/.env`, `/wp-admin`...) |
| `mw.csrf()` | refuse les POST, PUT, PATCH, DELETE envoyés par un autre site ; `{trusted_origins: [...]}` et `{exempt: [...]}` sont dans [Sécurité](/docs/security#une-interface-sur-une-autre-origine) |
| `mw.cors(["https://a.fr"])` | CORS et requêtes préalables (`"*"` pour tous) |
| `mw.rate_limit(120)` | au plus 120 requêtes par minute et par adresse, puis 429 et `Retry-After` ; `mw.rate_limit({per_second: 20 burst: 100})` pour un débit avec une rafale |
| `mw.ip_filter({allow: [...] deny: [...]})` | admet des adresses et des réseaux, ou les refuse (403) |
| `mw.host_filter(["exemple.fr"])` | ne répond qu'aux requêtes adressées à ces noms (421) |
| `mw.basic_auth(user mdp)` | authentification HTTP Basic, comparée en temps constant |
| `mw.bearer(jeton)` | exige `Authorization: Bearer <jeton>` |
| `mw.api_key([cle ...])` | exige l'une de ces clés dans `X-Api-Key`, comparée en temps constant (401) |
| `mw.signature(secret {provider: :github})` | vérifie la signature du corps d'un webhook (401) |
| `mw.body_limit(1000000)` | refuse les corps trop gros (413) |
| `mw.maintenance()` | `503` avec `Retry-After` pour tout le monde tant que `MAINTENANCE` est définie |
| `mw.idempotency()` | un `POST` ou `PATCH` envoyé deux fois avec la même `Idempotency-Key` ne s'exécute qu'une fois |
| `mw.etag()` | un `ETag` sur les réponses des handlers, et `304` quand le navigateur a cette version |
| `mw.compress()` | Brotli ou gzip des textes, JSON, SVG et WebAssembly de 1 ko ou plus, comme le navigateur les préfère (les qualités de `Accept-Encoding` ; Brotli à égalité) ; calculé une fois pour les réponses en cache |
| `mw.timeout(10)` | une requête qui prend plus de 10 s reçoit 503 (voir [Le temps et la concurrence](#le-temps-et-la-concurrence-mwtimeout-mwconcurrency)) |
| `mw.concurrency(4)` | au plus 4 requêtes en cours à la fois, sur tous les workers ; les autres reçoivent 503 et `Retry-After` |
| `mw.decompress()` | les corps de requête envoyés compressés (`Content-Encoding: gzip`, `deflate`, `br`) sont lus décompressés, avant tout le reste ; jamais plus que la limite de corps une fois décompressés (`{max: octets}`) : 413 au-delà, sans décompresser le reste, 400 pour un corps qui n'est pas ce qu'il dit, 415 pour un autre codage |
| `mw.request_id()` | un `X-Request-Id` sur chaque réponse |
| `mw.timing()` | un en-tête `Server-Timing` |
| `mw.logger()` | une ligne par requête : méthode, chemin, statut, durée |
| `mw.https()` | redirige `http://` vers `https://` derrière un proxy (un serveur qui parle HTTPS lui-même redirige depuis son port en clair : `{tls: {... redirect: 80}}`) |
| `mw.headers({...})`, `mw.cache_control("...")` | des en-têtes sur chaque réponse |

```rythme
app("API")
  |> middleware(mw.shield())
  |> middleware(mw.cors(["https://mon-front.fr"]))
  |> middleware(mw.logger())
```

Comme ceux de Rythme, ils peuvent être donnés à une route (`on_post(app "/commandes" creer [mw.bearer(jeton)])`) ou à un groupe (`mount`) ; `mw.logger()`, `mw.compress()`, `mw.request_id()`, `mw.timing()`, `mw.etag()` et `mw.shield()` valent pour toute l'application. Une limite (`mw.rate_limit`, celle du bouclier) est comptée par tous les workers ensemble.

## Qui entre : adresses, hôtes, clés

```rythme
arriere_boutique = app("Arrière-boutique")
  |> on_get("/" tableau)
  |> middleware(mw.ip_filter({allow: [:private "203.0.113.0/24"]}))   # le bureau et le VPN

partenaires = app("Partenaires")
  |> resource("/commandes" commandes)
  |> middleware(mw.api_key([unwrap_or(env("CLE_D_ADA") "") unwrap_or(env("CLE_DE_GRACE") "")]))

app("Boutique")
  |> mount("/arriere-boutique" arriere_boutique)
  |> mount("/partenaires" partenaires)
  |> middleware(mw.ip_filter({deny: ["198.51.100.0/24"]}))            # un réseau qui attaque
  |> middleware(mw.host_filter(["boutique.exemple.fr" "*.boutique.exemple.fr"]))
```

| Middleware | Laisse passer | Refuse avec |
|---|---|---|
| `mw.ip_filter({allow: [...] deny: [...]})` | les adresses qui ne sont pas dans `deny` et, quand `allow` est donné, qui y sont. Des adresses et des réseaux (`"203.0.113.7"`, `"10.0.0.0/8"`, `"2001:db8::/32"`) ; `:private` désigne les réseaux privés et cette machine. `deny` l'emporte toujours | `403` |
| `mw.host_filter([noms])` | les requêtes dont le `Host` est l'un des noms (`"*.exemple.fr"` désigne tous les noms sous `exemple.fr`, pas `exemple.fr` lui-même ; `:localhost` désigne `localhost`, `127.0.0.1` et `[::1]` ; les ports sont ignorés) | `421`, et `400` sans `Host` |
| `mw.api_key(cles options)` | les requêtes qui portent l'une des clés (16 caractères au moins chacune) dans `X-Api-Key` ; `{header: "x-partner-key"}` nomme un autre en-tête, `{query: "api_key"}` lit aussi `?api_key=...` | `401` |

- L'adresse est celle que lit [`client_ip`](/docs/security#l-adresse-du-client-derriere-un-proxy) : derrière un proxy, nommez-le, sinon chaque visiteur a l'adresse du proxy et `allow: [:private]` laisse entrer tout le monde.
- Une liste d'adresses est une seconde barrière, pas une connexion : gardez le mot de passe ou le jeton sur ce qu'elle protège.
- `mw.host_filter` est ce qui empêche un `Host` forgé d'atteindre les liens que l'application écrit (réinitialisations de mot de passe, redirections). Les sondes de santé qui demandent par adresse reçoivent `421` : nommez l'adresse, ou laissez leur route hors du groupe qui porte le filtre.
- Les clés sont comparées en temps constant, chacune en entier : le temps pris ne dit ni laquelle, ni où elle diffère. Une clé dans l'adresse finit dans les journaux et les historiques : préférez l'en-tête.

## Webhooks : `mw.signature`

Un webhook est une adresse publique qui fait quelque chose : marquer une facture comme payée, déployer un commit. Quiconque la trouve peut y poster ; les fournisseurs signent donc ce qu'ils envoient avec un secret qu'ils partagent avec vous. `mw.signature` vérifie cette signature avant que le handler ne s'exécute :

```rythme
app("Boutique")
  |> on_post("/hooks/github" a_la_poussee [mw.signature(unwrap_or(env("GITHUB_SECRET") "") {provider: :github})])
  |> on_post("/hooks/stripe" au_paiement [mw.signature(unwrap_or(env("STRIPE_SECRET") "") {provider: :stripe})])
  |> on_post("/hooks/partenaire" a_la_commande [mw.signature(secret {header: "x-signature" timestamp: "x-timestamp"})])
```

| Options | Signature lue | Ce qui est signé |
|---|---|---|
| `{provider: :github}` | `X-Hub-Signature-256: sha256=<hex>` | le corps |
| `{provider: :stripe}` | `Stripe-Signature: t=<heure>,v1=<hex>` | `<heure>.<corps>` |
| `{provider: :slack}` | `X-Slack-Signature: v0=<hex>`, `X-Slack-Request-Timestamp` | `v0:<heure>:<corps>` |
| `{provider: :shopify}` | `X-Shopify-Hmac-Sha256: <base64>` | le corps |
| `{header: "x-signature"}` | l'en-tête nommé, en hexadécimal ; `prefix: "sha256="` pour ce qui la précède, `encoding: :base64` | le corps |
| `{header: "x-signature" timestamp: "x-timestamp"}` | la même, avec l'heure (en secondes) dans l'autre en-tête | `<heure>.<corps>` |

La signature est un HMAC-SHA256, comparé en temps constant ; une requête qui ne l'a pas, qui en a une autre, ou dont l'heure signée est à plus de 5 minutes (`{tolerance: secondes}`) reçoit `401`, et le handler ne s'exécute pas. Un webhook vient d'un serveur, pas d'un navigateur : la vérification inter-sites du bouclier le laisse passer. Pour signer ce que vous envoyez à d'autres, `hmac_sha256(secret texte)` donne la même signature, en hexadécimal.

## Maintenance : `mw.maintenance()`

```rythme
app("Boutique")
  |> health("/health")
  |> middleware(mw.maintenance({retry_after: 600 exempt: ["/health"] allow: ["203.0.113.7"]}))
```

Tant que la variable d'environnement `MAINTENANCE` est définie (à autre chose que `0`, `false`, `off` ou `no`), chaque requête reçoit `503` avec `Retry-After` (300 secondes quand `retry_after` ne dit rien) et `Cache-Control: no-store` : une page pour les navigateurs, `{"error": ...}` pour les programmes, avec votre `message` quand vous en donnez un. Les chemins d'`exempt` (et ce qui est dessous) sont encore servis, et les adresses d'`allow` entrent encore, pour vérifier le site avant de le rouvrir. La variable est lue au démarrage du serveur : `heroku config:set MAINTENANCE=1` le redémarre en maintenance, `heroku config:unset MAINTENANCE` y met fin. `{on: true}` et `{on: false}` décident à sa place. Éteint, le middleware ne coûte rien : il n'est pas là.

## Le temps et la concurrence : `mw.timeout()`, `mw.concurrency()`

```rythme
app("Rapports")
  |> on_get("/rapport" rapport [mw.timeout(10) mw.concurrency(2)])
  |> middleware(mw.timeout(30))
```

`mw.timeout(secondes)` répond `503` à une requête qui prend plus de temps (`{"error": "the request took longer than 10 s"}`), comme Paquets ; la limite la plus courte qui s'applique l'emporte (celle de la route, de son groupe, de l'application). Un worker fait tourner un handler à la fois et ne peut pas le quitter au milieu : le handler est arrêté là où il peut l'être.

| Arrêté | Pas arrêté |
|---|---|
| à son prochain appel à la base (`db.*`), au stockage clé-valeur (`kv.*`) ou à la requête (`req.*`) une fois en retard : refusé, rien de plus n'est écrit | une fonction de Rythme qui attend (`sleep`, `http_get`, `read` d'une adresse) : le handler reprend quand elle rend la main |
| un calcul qui s'emballe (une boucle sans fin) : par un budget d'appels, en quelques fois la limite | les tâches des `async fn`, sur d'autres cœurs : elles vont à leur fin, leurs résultats sont jetés |
| une réponse qui arrive en retard : remplacée par le `503` | ce qui a été écrit avant la limite reste écrit |

`mw.concurrency(n)` laisse `n` requêtes en cours à la fois, comptées par tous les workers de l'application ; les autres reçoivent `503` avec `Retry-After: 1` tout de suite. Chaque worker répond à une requête à la fois : une limite sous le nombre de workers garde des workers libres pour les autres routes pendant qu'une route coûteuse travaille.

Quand le serveur s'arrête (`SIGTERM`), il finit ce qu'il écrit, termine les flux d'événements, et attend 10 s au plus : un handler qui tourne encore alors ne le retient pas (le processus se termine, et cette requête avec lui).

## Les versions que le navigateur a déjà : `mw.etag()`

```rythme
app("Blog") |> on_get("/billets/:id" billet) |> middleware(mw.etag())
```

Chaque réponse `GET` et `HEAD` d'un handler (statut 200, jusqu'à 4 Mio) reçoit un `ETag` fait de son contenu. Un navigateur qui revient avec lui (`If-None-Match`) reçoit `304` sans le corps : la page est encore calculée, mais pas renvoyée. Pour les réponses que le cache garde, le nom est calculé une fois. Une réponse qui porte son propre `ETag` le garde ; les fichiers statiques ont déjà le leur.

## Une requête envoyée deux fois : `mw.idempotency()`

Un téléphone perd le réseau juste après « Payer », et l'application renvoie le même `POST`. Avec `mw.idempotency()`, une requête qui porte le même en-tête `Idempotency-Key` qu'une précédente ne s'exécute pas de nouveau : elle reçoit la réponse gardée pour la première, marquée `Idempotent-Replayed: true`. À utiliser pour les paiements et les commandes :

```rythme
app("Boutique")
  |> on_post("/paiements" payer [mw.idempotency()])       # cette route
  # |> middleware(mw.idempotency({ttl: 3600}))            # ou tous les POST et PATCH, gardés une heure
```

| Requête | Réponse |
|---|---|
| `POST` ou `PATCH` sans l'en-tête, et les autres méthodes | s'exécute comme d'habitude |
| la première avec une clé | s'exécute ; sa réponse est gardée 24 heures (`{ttl: secondes}`) |
| la même clé, la même requête | la première réponse de nouveau, avec `Idempotent-Replayed: true` |
| la même clé, une autre requête (méthode, chemin, paramètres ou corps) | `422` |
| la même clé pendant que la première requête s'exécute encore | `409` avec `Retry-After: 1` |
| une clé vide, de plus de 255 caractères, ou qui n'est pas de l'ASCII visible | `400` |

Les erreurs du serveur (`5xx`), `408`, `409` et `429` ne sont pas gardées : le nouvel essai s'exécute. Les clés appartiennent aux identifiants du client (`Authorization`, `X-Api-Key`) : un client ne peut pas lire les réponses d'un autre en devinant sa clé. Les réponses vivent dans la mémoire du serveur, partagées par ses workers et bornées (10 000 réponses, 1 Mio chacune, 64 Mio en tout ; les plus anciennes partent d'abord) : elles sont perdues au redémarrage, et chaque serveur, s'il y en a plusieurs, a les siennes.

Avec plusieurs serveurs, gardez les réponses là où tous regardent : `mw.idempotency({store: :kv})` les écrit dans le [stockage clé-valeur](/docs/orm#le-stockage-cle-valeur) de l'application, que partagent les serveurs qui partagent sa base (Redis, PostgreSQL, MySQL, un serveur Nuage DB...). Le nouvel essai qui atteint un autre serveur reçoit la première réponse, et les réponses survivent à un redémarrage. La clé est prise dans le stockage en une seule étape : deux serveurs qui reçoivent la même requête en même temps ne l'exécutent pas tous les deux ; si le stockage ne répond pas, la requête est refusée (`503`) plutôt qu'exécutée deux fois.

## L'ordre

Pour chaque requête, Facile fait dans cet ordre :

1. les middlewares de `mw` qui peuvent refuser (maintenance, WAF, robots, filtres, limite, authentification, signature, CSRF, CORS), ceux de l'application, du groupe et de la route, dans l'ordre où ils ont été ajoutés ; `mw.idempotency` passe en dernier d'entre eux ;
2. le cache des réponses pures ;
3. les fichiers de Facile lui-même (`/_facile/...`) ;
4. **vos middlewares Rythme** (ceux de l'application, du groupe, de la route), autour de ce qui répond : un fichier statique, le handler de la route, ou le `404` et le `405` d'un chemin qui n'en a pas ;
5. les en-têtes de `mw` (sécurité, CORS, identifiants, `ETag`), la compression, le journal.

Une réponse n'est gardée par le cache que si rien de ce qu'elle a lu ne peut changer : un middleware Rythme qui lit un en-tête, un cookie, la session ou l'utilisateur fait calculer sa route à chaque requête, et les middlewares de `mw` passent avant le cache : une page gardée demande toujours son mot de passe au visiteur suivant.
