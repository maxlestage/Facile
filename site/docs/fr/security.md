# Sécurité

Facile est sûr par défaut là où il le peut, et donne le reste en une ligne : `middleware(app mw.shield())`.

## Ce qui est toujours vrai

- **Pas d'injection SQL** : les valeurs passent toujours en paramètres ; les noms de tables et de champs sont vérifiés à la création du modèle.
- **Pas d'injection HTML** : tout texte d'une vue est échappé ; `raw` est explicite, et `markdown` affiche le HTML comme du texte et refuse les liens `javascript:`.
- **Pas de découpage de réponse** : un en-tête qui contient un retour à la ligne est refusé.
- **Pas de contrebande de requêtes** : une requête avec `Content-Length` et `Transfer-Encoding: chunked` est refusée ; les têtes de plus de 16 Ko (431) et les corps trop gros (413) aussi.
- **Pas de remontée de dossiers** : `assets` et `send_file` refusent `..`.
- **Des clients lents** n'immobilisent rien : une requête doit arriver entière en 30 secondes, une connexion inactive se ferme après 75.
- **Des WebSockets pour vos propres pages** : une poignée de main passe par le bouclier et les middlewares comme toute requête, et une page d'un autre site ne peut pas ouvrir de socket avec les cookies de vos visiteurs (l'`Origin` est vérifiée ; voir [WebSocket](/docs/websocket)). Les messages ont une taille maximale, les sockets silencieux sont fermés.
- **Des cookies sûrs** : `HttpOnly`, `SameSite=Lax`, et `Secure` en production et dès que le serveur parle HTTPS lui-même. Les sessions et les connexions sont signées : un cookie modifié est ignoré.
- **Des erreurs discrètes** en production : le détail reste dans les journaux.

## `mw.shield()`

| Protection | Détail |
|---|---|
| Pare-feu applicatif | injections SQL, XSS, remontée de dossiers, Log4Shell, injections de commandes dans le chemin et la requête (décodés deux fois) |
| Robots | chemins sondés par les scanners (`/.env`, `/.git`, `/wp-admin`, `*.php`...) et outils d'attaque connus |
| En-têtes | Content-Security-Policy, `X-Content-Type-Options`, `X-Frame-Options`, `Referrer-Policy`, `Permissions-Policy`, `Cross-Origin-Opener-Policy`, HSTS en production |
| CSRF | les requêtes qui écrivent, envoyées par un autre site (`Sec-Fetch-Site`, `Origin`), sont refusées |
| Limite de débit | 300 requêtes par minute et par adresse, comptées par tous les workers ensemble |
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
}))
```

| Option | Effet |
|---|---|
| `preset` | `:recommended` (par défaut), `:strict` ou `:api` : voir plus bas |
| `without` | les protections à retirer : `:waf`, `:block_bots`, `:security_headers`, `:csrf`, `:rate_limit`, `:compress`, `:request_id`, et celles des préréglages : `:https`, `:body_limit`, `:content_type`, `:auto_ban`, `:cookies` |
| `rate_limit` | le nombre de requêtes par minute et par adresse |
| `body_limit` | refuse les corps plus gros (`413`) |
| `csp` | la Content-Security-Policy |
| `log` | `true` : écrit une ligne pour chaque requête que le bouclier refuse |

`mw.shield()` sans options ne change pas. Avec `log: true`, chaque refus dit quelle protection a refusé, la requête, le statut et l'adresse du client :

```text
shield: waf refused GET /?q=%3Cscript%3E (403) from 203.0.113.9
shield: rate_limit refused GET / (429) from 203.0.113.9
```

### Préréglages

| Préréglage | Pour | Différences avec le bouclier par défaut |
|---|---|---|
| `mw.shield()` | les sites et les API utilisés par des navigateurs | — |
| `mw.shield({preset: :strict})` | les sites sensibles | redirige `http://` vers `https://` en production ; une adresse refusée 20 fois en une minute (par le bouclier, ou avec `401`, `403`, `429` par vos handlers) est refusée pendant 15 minutes ; 150 requêtes par minute ; des corps de 1 Mio au plus, et seulement du JSON ou des formulaires (`415`) ; le pare-feu lit aussi les en-têtes ; `X-Frame-Options: DENY`, `Referrer-Policy: no-referrer`, `Cross-Origin-Embedder-Policy: require-corp` (les images et scripts d'autres sites doivent le permettre) ; les cookies sont `SameSite=Strict` sauf si `with_cookie` dit autre chose |
| `mw.shield({preset: :api})` | les API JSON utilisées avec des jetons, pas des cookies | pas de vérification CSRF ; des corps JSON seulement (`415`), de 1 Mio au plus ; une Content-Security-Policy qui ne permet rien ; `Cache-Control: no-store` ; `Referrer-Policy: no-referrer` ; `X-Frame-Options: DENY` |

Les options règlent aussi un préréglage : `mw.shield({preset: :strict without: [:https] rate_limit: 60})`.

## HTTPS

Derrière le routeur de Heroku, un proxy ou un CDN, HTTPS est leur affaire : en production les cookies sont `Secure`, le bouclier envoie HSTS (`Strict-Transport-Security`, un an), et `mw.https()` (qui fait partie du bouclier strict) redirige les requêtes dont le proxy dit qu'elles sont arrivées en HTTP en clair (`X-Forwarded-Proto: http`).

Sans proxy, le serveur parle HTTPS lui-même, avec TLS 1.2 et 1.3 et HTTP/2 : `settings(app {tls: {cert: "fullchain.pem" key: "privkey.pem" redirect: 80}})`, ou `TLS_CERT` et `TLS_KEY` (voir [Déployer](/docs/deploy#https-sans-proxy)). Alors :

- les cookies sont `Secure` quel que soit le mode, et une requête arrivée par le HTTPS du serveur n'est jamais redirigée, quoi qu'un client écrive dans `X-Forwarded-Proto` ;
- le port en clair de `redirect` ne répond rien d'autre qu'une redirection vers HTTPS (`308`) et les fichiers de défi d'un outil de certificats : aucune route de l'application n'est joignable en HTTP en clair ;
- la clé privée est lue dans son fichier par le serveur et n'en sort jamais ; un certificat ou une clé inutilisable arrête le serveur au démarrage ;
- HTTP/2 et HTTP/3 ont les limites dont un serveur a besoin (flux, taille des en-têtes, rafales d'abandons, de pings et de réglages ; sur QUIC, une adresse à prouver sous la charge et pas de 0-RTT) : voir [Déployer](/docs/deploy#http-2).

## L'adresse du client derrière un proxy

La limite de débit compte les requêtes **par adresse**, et `req.ip()` la donne à vos handlers. Par défaut, c'est l'adresse de la connexion : rien de ce qu'un client écrit ne peut la changer. Derrière un proxy, toutes les connexions viennent du proxy, et l'adresse du visiteur est dans un en-tête que le proxy pose : dites lequel.

```rythme
app("Boutique") |> settings({client_ip: :heroku})
```

| `client_ip` | L'adresse est lue dans |
|---|---|
| `:direct` | la connexion (par défaut) |
| `:forwarded`, `:heroku` | la dernière adresse de `X-Forwarded-For`, celle que le proxy le plus proche a ajoutée : Heroku, Render, un répartiteur AWS, un Nginx |
| `:cloudflare` | `CF-Connecting-IP` |
| `:fly` | `Fly-Client-IP` |
| `"x-real-ip"` | l'en-tête de ce nom, qui porte une adresse |

Sur **Heroku**, il n'y a rien à écrire : Facile voit qu'il y tourne (la variable `DYNO`) et lit l'adresse que le routeur ajoute. Ailleurs derrière un proxy, réglez `client_ip` : sinon tous les visiteurs partagent l'adresse du proxy, et la limite de débit les compte tous ensemble. Quand l'en-tête manque ou ne porte pas d'adresse, c'est l'adresse de la connexion qui sert.

> Ne nommez un proxy que si l'application n'est joignable **que** par lui. Sinon n'importe qui peut envoyer l'en-tête et choisir son adresse. C'est pourquoi `X-Forwarded-For` n'est pas cru par défaut, et pourquoi ses premières adresses, que le client a pu écrire, ne sont jamais lues.

## La Content-Security-Policy

La Content-Security-Policy (CSP) dit au navigateur ce qu'une page peut charger et exécuter : même si un attaquant glisse du HTML dans une page, son script ne s'exécute pas. La politique du bouclier (ou de `mw.security_headers`) est écrite une fois, au chargement de l'application, et part avec chaque réponse. Certaines réponses ont besoin d'un peu plus, et le reçoivent pour elles seules :

| Réponse | Politique |
|---|---|
| Le JSON, le texte, les fichiers, et les pages qui n'écrivent rien en ligne | la politique du middleware, telle quelle |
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

Les secrets sont comparés en temps constant.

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
