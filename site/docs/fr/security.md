# Sécurité

Facile est sûr par défaut là où il le peut, et donne le reste en une ligne : `middleware(app mw.shield())`.

## Ce qui est toujours vrai

- **Pas d'injection SQL** : les valeurs passent toujours en paramètres ; les noms de tables et de champs sont vérifiés à la création du modèle.
- **Pas d'injection HTML** : tout texte d'une vue est échappé ; `raw` est explicite, et `markdown` affiche le HTML comme du texte et refuse les liens `javascript:`.
- **Pas de découpage de réponse** : un en-tête qui contient un retour à la ligne est refusé.
- **Pas de contrebande de requêtes** : une requête avec `Content-Length` et `Transfer-Encoding: chunked` est refusée ; les têtes de plus de 16 Ko (431) et les corps trop gros (413) aussi.
- **Pas de remontée de dossiers, pas de fichier caché** : `assets` et `send_file` refusent `..`, et un dossier servi ne donne jamais un fichier ou un dossier dont le nom commence par un point (`.env`, `.git/config`), sauf `.well-known/` (voir [Routes](/docs/routes#fichiers-statiques)).
- **Des clients lents** n'immobilisent rien : une requête doit arriver entière en 30 secondes, une connexion inactive se ferme après 75.
- **Des WebSockets pour vos propres pages** : une poignée de main passe par le bouclier et les middlewares comme toute requête, et une page d'un autre site ne peut pas ouvrir de socket avec les cookies de vos visiteurs (l'`Origin` est vérifiée ; voir [WebSocket](/docs/websocket)). Les messages ont une taille maximale, les sockets silencieux sont fermés.
- **Des cookies sûrs** : `HttpOnly`, `SameSite=Lax`, et `Secure` en production et dès que le serveur parle HTTPS lui-même. Les sessions et les connexions sont signées : un cookie modifié est ignoré.
- **Des erreurs discrètes** en production : le détail reste dans les journaux.

## `mw.shield()`

| Protection | Détail |
|---|---|
| Pare-feu applicatif | injections SQL, XSS, remontée de dossiers, Log4Shell, injections de commandes dans le chemin, la requête (décodés deux fois) et les en-têtes (sauf les secrets : `Authorization`, `Cookie`, `X-Api-Key`) |
| Robots | chemins sondés par les scanners (`/.env`, `/.git`, `/wp-admin`, `*.php`...) et outils d'attaque connus |
| En-têtes | Content-Security-Policy, `X-Content-Type-Options`, `X-Frame-Options`, `Referrer-Policy`, `Permissions-Policy`, `Cross-Origin-Opener-Policy`, HSTS en production |
| CSRF | les requêtes qui écrivent, envoyées par un autre site (`Sec-Fetch-Site`, `Origin`), sont refusées, sauf celles des origines que vous dites fiables |
| Limite de débit | 300 requêtes par minute et par adresse, comptées par tous les workers ensemble ; ou un débit par seconde avec une rafale |
| Compression et identifiants | gzip, `X-Request-Id` |

La Content-Security-Policy par défaut n'autorise que les scripts du site et `wasm-unsafe-eval` (pour les îlots) : pas de script en ligne, pas de script d'un autre domaine. Elle se règle avec `mw.shield({csp: "..."})` (ou `mw.security_headers({csp: "..."})` sans le bouclier).

### Régler le bouclier

```rythme
app("Boutique") |> middleware(mw.shield({
  without: [:block_bots]      # retirer une protection, par son nom
  rate_limit: 600             # requêtes par minute et par adresse
  body_limit: 1000000         # le plus gros corps, en octets
  csp: "default-src 'self'"   # une autre Content-Security-Policy
  log: true                   # une ligne par requête refusée
  error_format: :problem      # les refus en application/problem+json
}))
```

| Option | Effet |
|---|---|
| `preset` | `:recommended` (par défaut), `:strict` ou `:api` : voir plus bas |
| `without` | les protections à retirer : `:waf`, `:block_bots`, `:security_headers`, `:csrf`, `:rate_limit`, `:compress`, `:request_id`, et celles des préréglages : `:https`, `:body_limit`, `:content_type`, `:auto_ban`, `:cookies` |
| `rate_limit` | le nombre de requêtes par minute et par adresse, ou `{per_second: 20 burst: 100}` (voir [plus bas](#un-debit-par-seconde-avec-une-rafale)) |
| `body_limit` | refuse les corps plus gros (`413`) |
| `csp` | la Content-Security-Policy |
| `csrf` | `{trusted_origins: [...] exempt: [...]}` : ce que la vérification inter-sites laisse passer (voir [plus bas](#une-interface-sur-une-autre-origine)) |
| `error_format` | comment répondre aux refus : `:json` (par défaut), `:problem`, `:text` ou `:empty` (voir [plus bas](#ce-que-recoit-une-requete-refusee)) |
| `log` | `true` : écrit une ligne pour chaque requête que le bouclier refuse |
| `on_event` | une fonction appelée à chaque refus (voir [plus bas](#savoir-ce-qui-est-refuse)) |
| `monitor` | `true`, ou une liste de protections : elles observent seulement (voir [plus bas](#essayer-une-protection-sans-refuser)) |

Avec `log: true`, chaque refus dit quelle protection a refusé, la requête, le statut et l'adresse du client :

```text
shield: waf refused GET /?q=%3Cscript%3E (403) from 203.0.113.9
shield: rate_limit refused GET / (429) from 203.0.113.9
```

### Une interface sur une autre origine

Une interface servie depuis une autre origine (`https://app.exemple.fr` qui appelle `https://api.exemple.fr`) a besoin de deux choses : le droit de **lire** les réponses, c'est CORS, et le droit d'**écrire**, c'est la vérification inter-sites. Ce sont deux décisions : une origine permise par `mw.cors` n'est pas pour autant fiable pour écrire.

```rythme
interface = "https://app.exemple.fr"

app("API")
  |> resource("/api/commandes" commandes)
  |> middleware(mw.shield({csrf: {trusted_origins: [interface]}}))
  |> middleware(mw.cors([interface]))
```

- `trusted_origins` liste les origines dont les pages peuvent envoyer des `POST`, `PUT`, `PATCH` et `DELETE` : chacune avec son schéma, sans chemin. Le navigateur écrit lui-même l'`Origin` d'une telle requête ; une page ne peut pas la choisir.
- `exempt` liste des chemins qui ne sont pas vérifiés, avec ce qui est dessous : `{csrf: {exempt: ["/auth/retour"]}}` pour un fournisseur de connexion ou de paiement qui renvoie le visiteur avec un `POST` de formulaire. Les webhooks envoyés par des serveurs n'ont besoin de rien : une requête qui ne vient pas d'un navigateur passe la vérification.
- `mw.cors` répond aux requêtes préalables que les navigateurs envoient avant un `POST` JSON ou une requête avec `Authorization`, et nomme l'origine une fois sur chaque réponse. `mw.cors(origines {credentials: true})` quand l'interface envoie des cookies.
- Sans le bouclier, `mw.csrf({trusted_origins: [...] exempt: [...]})` prend les deux mêmes options.

### Ce que reçoit une requête refusée

Par défaut le bouclier répond comme le reste de Facile, `{"error": "..."}`, et dit à un robot ce qu'il dit à quiconque demande une page qui n'existe pas (`404`). `error_format` change le corps, jamais le statut :

| `error_format` | Corps |
|---|---|
| `:json` (par défaut) | `{"error":"request refused by the firewall"}` |
| `:problem` | `application/problem+json` ([RFC 9457](https://www.rfc-editor.org/rfc/rfc9457)), avec un `code` pour les programmes et le `request_id` que la réponse porte dans `X-Request-Id` |
| `:text` | `403 Forbidden: Request blocked by the web application firewall.` |
| `:empty` | rien : le statut et les en-têtes |

```http
HTTP/1.1 429 Too Many Requests
content-type: application/problem+json
cache-control: no-store
retry-after: 1
x-request-id: 4b1840400b340a19

{"type":"about:blank","title":"Too Many Requests","status":429,"code":"rate_limited","detail":"Too many requests, slow down.","request_id":"4b1840400b340a19"}
```

| Protection | Statut | `code` |
|---|---|---|
| `:waf` | `403` | `waf_blocked` |
| `:csrf` | `403` | `csrf_rejected` |
| `:rate_limit` | `429`, avec `Retry-After` | `rate_limited` |
| `:auto_ban` | `403`, avec `Retry-After` | `banned` |
| `:body_limit` | `413` | `body_too_large` |
| `:content_type` | `415` | `unsupported_media_type` |
| `:block_bots` | `404` | `not_found` dans le corps (on n'en dit pas plus à un robot), `bot_blocked` dans les événements |

Les phrases ne disent rien dont un attaquant pourrait se servir : la règle qui a réagi reste de votre côté. Les en-têtes de sécurité sont aussi sur les refus.

### Savoir ce qui est refusé

```rythme
fn note(evenement) = print("[bouclier] {evenement.guard} {evenement.code} {evenement.method} {evenement.path} depuis {evenement.ip}")

app("Boutique") |> middleware(mw.shield({on_event: note}))
```

`on_event` est appelée pour chaque requête qu'une protection du bouclier refuse (ou refuserait, en mode observation), avant l'envoi de la réponse. Ce qu'elle renvoie n'est pas lu, et une erreur dans cette fonction ne change rien à la réponse. Elle tourne sur le worker qui a reçu la requête : gardez-la courte, et comptez dans le [stockage clé-valeur](/docs/orm#le-stockage-cle-valeur) (`kv.incr("refus:{evenement.code}")`) ce que tous les workers doivent compter ensemble.

| Champ | Valeur |
|---|---|
| `guard` | la protection, comme `without` la nomme : `:waf`, `:block_bots`, `:csrf`, `:rate_limit`, `:auto_ban`, `:body_limit`, `:content_type` |
| `code` | `"waf_blocked"`, `"bot_blocked"`, `"csrf_rejected"`, `"rate_limited"`, `"banned"`, `"body_too_large"`, `"unsupported_media_type"` |
| `status` | le statut répondu (ou qui l'aurait été) |
| `enforced` | `true` quand la requête a été refusée, `false` quand la protection a seulement observé |
| `ip` | l'adresse du client, lue là où `client_ip` le dit |
| `method`, `path` | la requête : `:get`, `"/panier"` |
| `request_id` | `Some(id)`, le `X-Request-Id` de la réponse, ou `None` sans identifiants de requête |

Avec [`metrics(app)`](/docs/operations), les refus sont comptés aussi : `facile_refusals_total{guard="waf",mode="refused"}`, et `mode="monitored"` pour ce qui a seulement été observé.

### Essayer une protection sans refuser

Allumer un pare-feu devant un site qui a déjà des visiteurs est un risque : un faux positif bloque un paiement. En mode observation, une protection signale ce qu'elle **aurait** refusé, et le laisse passer :

```rythme
app("Boutique") |> middleware(mw.shield({monitor: [:waf] log: true}))        # le pare-feu observe, le reste refuse
# app("Boutique") |> middleware(mw.shield({monitor: true on_event: note}))   # rien n'est refusé du tout
```

```text
shield: waf would refuse GET /recherche?q=%3Cscript%3E (403) from 203.0.113.9
```

`monitor: true` vaut pour toutes les protections qui peuvent refuser (`:waf`, `:block_bots`, `:csrf`, `:rate_limit`, `:body_limit`, `:content_type`, `:auto_ban`) ; une liste en nomme quelques-unes. Ce qu'elles trouvent est écrit (`log`), signalé (`on_event`, avec `enforced` à faux) et compté (`metrics`), et la requête continue. Les en-têtes de sécurité, la redirection vers HTTPS et les identifiants de requête ne sont pas concernés. Ce qui est seulement observé ne compte pas pour les bannissements automatiques du bouclier strict, sauf si les bannissements observent eux aussi. Observez une semaine ou deux, lisez ce qui a été trouvé, puis retirez `monitor`.

### Un débit par seconde, avec une rafale

```rythme
app("Boutique") |> middleware(mw.shield({rate_limit: {per_second: 20 burst: 100}}))
```

`rate_limit: 600` compte 600 requêtes dans chaque minute, à partir de la première : simple, mais une adresse peut les envoyer toutes dans la première seconde. `{per_second: 20 burst: 100}` laisse une adresse envoyer 100 requêtes d'un coup (une page et ses images), puis 20 par seconde : après une pause, elle a de nouveau ses 100. `per_minute` marche de même (`{per_minute: 600 burst: 50}`), et `burst` vaut le débit lui-même quand il n'est pas donné. Une requête au-delà de la limite reçoit `429` avec `Retry-After`, et ne compte pas. `mw.rate_limit({per_second: 5 burst: 10})` prend le même enregistrement, pour une route ou un groupe.

### Préréglages

| Préréglage | Pour | Différences avec le bouclier par défaut |
|---|---|---|
| `mw.shield()` | les sites et les API utilisés par des navigateurs | — |
| `mw.shield({preset: :strict})` | les sites sensibles | redirige `http://` vers `https://` en production ; une adresse refusée 20 fois en une minute (par le bouclier, ou avec `401`, `403`, `429` par vos handlers) est refusée pendant 15 minutes ; 150 requêtes par minute ; des corps de 1 Mio au plus, et seulement du JSON ou des formulaires (`415`) ; `X-Frame-Options: DENY`, `Referrer-Policy: no-referrer`, `Cross-Origin-Embedder-Policy: require-corp` (les images et scripts d'autres sites doivent le permettre) ; les cookies sont `SameSite=Strict` sauf si `with_cookie` dit autre chose |
| `mw.shield({preset: :api})` | les API JSON utilisées avec des jetons, pas des cookies | pas de vérification CSRF ; des corps JSON seulement (`415`), de 1 Mio au plus ; une Content-Security-Policy qui ne permet rien ; `Cache-Control: no-store` ; `Referrer-Policy: no-referrer` ; `X-Frame-Options: DENY` |

Les options règlent aussi un préréglage : `mw.shield({preset: :strict without: [:https] rate_limit: 60})`.

## HTTPS

Derrière un proxy ou un CDN, HTTPS est leur affaire : en production les cookies sont `Secure`, le bouclier envoie HSTS (`Strict-Transport-Security`, un an), et `mw.https()` (qui fait partie du bouclier strict) redirige les requêtes dont le proxy dit qu'elles sont arrivées en HTTP en clair (`X-Forwarded-Proto: http`). Rien n'est détecté : la redirection vient de `mw.https()`, que vous ajoutez, les cookies `Secure` du mode production (`facile serve`), et l'adresse du visiteur de `client_ip` ([plus bas](#l-adresse-du-client-derriere-un-proxy)). Un proxy qui n'envoie pas `X-Forwarded-Proto` doit rediriger lui-même vers HTTPS.

Sans proxy, le serveur parle HTTPS lui-même, avec TLS 1.2 et 1.3 et HTTP/2 : `settings(app {tls: {cert: "fullchain.pem" key: "privkey.pem" redirect: 80}})`, ou `TLS_CERT` et `TLS_KEY` (voir [Déployer](/docs/deploy#https-sans-proxy)). Alors :

- les cookies sont `Secure` quel que soit le mode, et une requête arrivée par le HTTPS du serveur n'est jamais redirigée, quoi qu'un client écrive dans `X-Forwarded-Proto` ;
- le port en clair de `redirect` ne répond rien d'autre qu'une redirection vers HTTPS (`308`) et les fichiers de défi d'un outil de certificats : aucune route de l'application n'est joignable en HTTP en clair ;
- la clé privée est lue dans son fichier par le serveur et n'en sort jamais ; un certificat ou une clé inutilisable arrête le serveur au démarrage ;
- HTTP/2 et HTTP/3 ont les limites dont un serveur a besoin (flux, taille des en-têtes, rafales d'abandons, de pings et de réglages ; sur QUIC, une adresse à prouver sous la charge et pas de 0-RTT) : voir [Déployer](/docs/deploy#http-2).

## L'adresse du client derrière un proxy

La limite de débit compte les requêtes **par adresse**, et `req.ip()` la donne à vos handlers. Par défaut, c'est l'adresse de la connexion : rien de ce qu'un client écrit ne peut la changer. Derrière un proxy, toutes les connexions viennent du proxy, et l'adresse du visiteur est dans un en-tête que le proxy pose : dites lequel.

```rythme
app("Boutique") |> settings({client_ip: :forwarded})
```

| `client_ip` | L'adresse est lue dans |
|---|---|
| `:direct` | la connexion (par défaut) |
| `:forwarded` | la dernière adresse de `X-Forwarded-For`, celle que le proxy le plus proche a ajoutée : le proxy de votre hébergeur, un répartiteur de charge, un Nginx |
| `:cloudflare` | `CF-Connecting-IP` |
| `:fly` | `Fly-Client-IP` |
| `"x-real-ip"` | l'en-tête de ce nom, qui porte une adresse |

Derrière un proxy, réglez toujours `client_ip` : Facile ne le devine pas. Sinon tous les visiteurs partagent l'adresse du proxy, et la limite de débit les compte tous ensemble. Quand l'en-tête manque ou ne porte pas d'adresse, c'est l'adresse de la connexion qui sert.

> Ne nommez un proxy que si l'application n'est joignable **que** par lui. Sinon n'importe qui peut envoyer l'en-tête et choisir son adresse. C'est pourquoi `X-Forwarded-For` n'est pas cru par défaut, et pourquoi ses premières adresses, que le client a pu écrire, ne sont jamais lues.

## La Content-Security-Policy

La Content-Security-Policy (CSP) dit au navigateur ce qu'une page peut charger et exécuter : même si un attaquant glisse du HTML dans une page, son script ne s'exécute pas. La politique du bouclier (ou de `mw.security_headers`) est écrite une fois, au chargement de l'application, et part avec chaque réponse. Certaines réponses ont besoin d'un peu plus, et le reçoivent pour elles seules :

| Réponse | Politique |
|---|---|
| Le JSON, le texte, les fichiers, et les pages qui n'écrivent rien en ligne | la politique du middleware, telle quelle |
| Un fichier HTML d'un dossier servi (`assets`) qui écrit lui-même des scripts (`<script>...</script>`) | la même politique, avec l'empreinte SHA-256 de chacun de ses scripts dans `script-src`, calculée une fois pour chaque version du fichier |
| Une `page` qui écrit du code elle-même : `prefetch`, `prerender`, l'enregistrement du service worker de `pwa`, un `<script>` à vous dans `head: [...]` | la même politique, avec l'empreinte SHA-256 de chacun de ces scripts dans `script-src` |
| Une réponse faite avec `with_csp(res "font-src https://fonts.example.com")` | la même politique, avec ces sources dans leurs directives |
| Une réponse qui porte son propre en-tête `Content-Security-Policy` (`with_header`), et la page Swagger UI de `api_docs` | sa propre politique, à la place de celle du middleware |

```rythme
fn accueil(req) = page({title: "Accueil" prefetch: :hover} [h1("Bonjour")])  # ses règles de spéculation sont permises, par leur empreinte
fn donnees(req) = {ok: true}                                                 # la politique écrite une fois

fn cadre(req) = html("<p>Montré dans un cadre</p>") |> with_csp("frame-ancestors https://partenaire.example.com")
fn seule(req) = html("<p>Rien d'autre</p>") |> with_header("content-security-policy" "default-src 'none'")
```

- Une empreinte autorise un morceau de code, à l'octet près : rien d'autre en ligne ne peut s'exécuter, et la politique des autres réponses n'est pas affaiblie.
- Une empreinte n'est jamais ajoutée à une directive qui dit déjà `'unsafe-inline'` : les navigateurs ignoreraient alors `'unsafe-inline'`, et le code est déjà permis.
- Une directive que votre politique n'écrit pas part de son `default-src` (`default-src 'self'` donne `script-src 'self' 'sha256-...'`) ; une politique qui ne restreint pas du tout les scripts reste telle quelle.
- Sans middleware de sécurité, aucune politique n'est envoyée, et rien n'est ajouté.
- Une politique écrite avec `mw.headers({"content-security-policy": "..."})` est traitée de la même façon.

`with_csp` et `page` nomment leurs sources dans un en-tête de la réponse, `x-facile-csp`, que le serveur lit et n'envoie jamais : un middleware écrit en Rythme le voit sur la réponse que `next` renvoie, et peut l'y laisser.

## Authentification

```rythme
admin = app("Admin")
  |> on_get("/" tableau)
  |> middleware(mw.basic_auth("admin" unwrap_or(env("ADMIN_MDP") "")))

api = app("API")
  |> resource("/commandes" commandes)
  |> middleware(mw.bearer(unwrap_or(env("API_JETON") "")))

app("Site")
  |> mount("/admin" admin)
  |> mount("/api" api)
  |> on_get("/stats" stats [mw.basic_auth("admin" unwrap_or(env("ADMIN_MDP") ""))])
```

Tout chemin sous `/admin` demande maintenant le nom et le mot de passe (le navigateur affiche sa boîte), tout chemin sous `/api` le jeton ; `/stats` seul les demande aussi, et le reste du site reste public. Lisez les secrets dans l'environnement (`env("ADMIN_MDP")`, fixé par l'hébergeur ou dans le fichier `.env` pendant le développement) plutôt que de les écrire dans le code.

Les secrets sont comparés en temps constant. Pour plusieurs clients avec chacun sa clé (`mw.api_key`), pour une partie du site réservée à certaines adresses (`mw.ip_filter`) et pour les webhooks signés par leur expéditeur (`mw.signature`), voir [Middlewares](/docs/middlewares#qui-entre-adresses-hotes-cles).

### Sessions et comptes

Pour des personnes plutôt que des programmes, `auth.accounts` donne ses comptes à l'application : les pages pour s'inscrire, se connecter et choisir un nouveau mot de passe, `req.user()` dans les handlers, et deux middlewares, `auth.login_required` et `auth.admin_required`.

```rythme
app("Site")
  |> auth.accounts({admins: ["moi@example.com"]})
  |> on_get("/tableau" tableau [auth.login_required])
  |> mount("/admin" admin |> middleware(auth.admin_required))
```

| | Ce qui le protège |
|---|---|
| Les mots de passe | hachés avec Argon2id (les paramètres de l'OWASP) ; une adresse sans compte met autant de temps à être refusée qu'un mauvais mot de passe |
| Les essais | 5 échecs par compte et par adresse (connexions, demandes de réinitialisation, codes à deux facteurs), puis `429` avec `Retry-After` pendant 15 minutes, comptés par tous les workers ensemble, et par toutes les instances qui partagent la base (les compteurs sont dans son [stockage clé-valeur](/docs/authentication#comment-cela-vous-protege)) |
| Les sessions et les connexions | des cookies signés avec HMAC-SHA256 et `APP_KEY`, `HttpOnly`, `SameSite=Lax`, `Secure` en production et sur le HTTPS du serveur ; changer de mot de passe met fin à toutes les connexions |
| Les liens de réinitialisation | signés, une heure, un seul usage ; la page répond de la même façon que l'adresse ait un compte ou non |
| Les codes à deux facteurs | TOTP (RFC 6238), avec toute application d'authentification ; le secret est chiffré dans la base (XChaCha20-Poly1305), pour la ligne de son utilisateur |
| Les formulaires | ceux qu'envoie un autre site sont refusés, comme le fait `mw.csrf`, avec ou sans le bouclier ; `?next=` ne prend qu'un chemin du site |
| Les pages | `noindex`, aucun script, leur propre Content-Security-Policy |
| La table | `auth.users` ne contient jamais l'empreinte du mot de passe ni le secret à deux facteurs |

Posez `APP_KEY` en production (`openssl rand -base64 48`) : sans elle, une clé est tirée au hasard à chaque démarrage, un avertissement le dit, et les sessions prennent fin quand le serveur redémarre. Tout est dans [Authentification](/docs/authentication).
