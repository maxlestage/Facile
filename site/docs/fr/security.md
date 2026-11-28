# Sécurité

Facile est sûr par défaut là où il le peut, et donne le reste en une ligne : `middleware(app mw.shield())`.

## Ce qui est toujours vrai

- **Pas d'injection SQL** : les valeurs passent toujours en paramètres ; les noms de tables et de champs sont vérifiés à la création du modèle.
- **Pas d'injection HTML** : tout texte d'une vue est échappé ; `raw` est explicite, et `markdown` affiche le HTML comme du texte et refuse les liens `javascript:`.
- **Pas de découpage de réponse** : un en-tête qui contient un retour à la ligne est refusé.
- **Pas de contrebande de requêtes** : une requête avec `Content-Length` et `Transfer-Encoding: chunked` est refusée ; les têtes de plus de 16 Ko (431) et les corps trop gros (413) aussi.
- **Pas de remontée de dossiers** : `assets` et `send_file` refusent `..`.
- **Des clients lents** n'immobilisent rien : une requête doit arriver entière en 30 secondes, une connexion inactive se ferme après 75.
- **Des cookies sûrs** : `HttpOnly`, `SameSite=Lax`, et `Secure` en production.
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

Les secrets sont comparés en temps constant. Pour des sessions, un middleware Rythme lit un cookie et ajoute l'utilisateur à la requête (voir [Middlewares](/docs/middlewares)).
