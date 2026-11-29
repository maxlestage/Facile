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

Les middlewares d'une application s'appliquent à **toutes ses routes**, dans l'ordre où ils ont été ajoutés. Pour ne protéger qu'une partie du site :

```rythme
admin = app("Admin") |> on_get("/" tableau) |> middleware(auth.admin_required)

app("Site")
  |> auth.accounts()
  |> on_get("/commande" commande [avec_un_panier])   # une route : un dernier argument
  |> mount("/admin" admin)                            # un groupe : une application sous un préfixe
```

Les middlewares d'une route passent après ceux de l'application, dans leur ordre (voir [Routes](/docs/routes)). `auth.login_required` et `auth.admin_required` sont deux middlewares de cette sorte, prêts à servir : ils laissent passer les utilisateurs connectés, et les administrateurs (voir [Authentification](/docs/authentication)).

## En Rust : `mw`

Les middlewares de `mw` sont écrits en Rust et tournent dans le moteur, avant le cache et avant Rythme. Ils ne coûtent presque rien.

| Middleware | Effet |
|---|---|
| `mw.shield()` | tout ce qui suit d'un coup : WAF, robots, en-têtes de sécurité, CSRF, 300 requêtes/min, gzip, identifiants ; `mw.shield({preset: :strict})`, `{preset: :api}` et ses autres options sont dans [Sécurité](/docs/security) |
| `mw.security_headers()` | CSP (WebAssembly permis), HSTS en production, `X-Frame-Options`, `nosniff`, `Referrer-Policy`, `Permissions-Policy` |
| `mw.waf()` | refuse injections SQL, XSS, remontée de dossiers, Log4Shell, injections de commandes (403) |
| `mw.block_bots()` | refuse les robots d'attaque et les chemins qu'ils sondent (`/.env`, `/wp-admin`...) |
| `mw.csrf()` | refuse les POST, PUT, PATCH, DELETE envoyés par un autre site |
| `mw.cors(["https://a.fr"])` | CORS et requêtes préalables (`"*"` pour tous) |
| `mw.rate_limit(120)` | au plus 120 requêtes par minute et par adresse, puis 429 et `Retry-After` |
| `mw.basic_auth(user mdp)` | authentification HTTP Basic, comparée en temps constant |
| `mw.bearer(jeton)` | exige `Authorization: Bearer <jeton>` |
| `mw.body_limit(1000000)` | refuse les corps trop gros (413) |
| `mw.idempotency()` | un `POST` ou `PATCH` envoyé deux fois avec la même `Idempotency-Key` ne s'exécute qu'une fois |
| `mw.compress()` | gzip des textes, JSON, SVG et WebAssembly (calculé une fois pour les réponses en cache) |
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

Comme ceux de Rythme, ils peuvent être donnés à une route (`on_post(app "/commandes" creer [mw.bearer(jeton)])`) ou à un groupe (`mount`) ; `mw.logger()`, `mw.compress()`, `mw.request_id()`, `mw.timing()` et `mw.shield()` valent pour toute l'application. Une limite (`mw.rate_limit`, celle du bouclier) est comptée par tous les workers ensemble.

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

## L'ordre

Pour chaque requête, Facile fait dans cet ordre :

1. les middlewares de `mw` qui peuvent refuser (WAF, robots, limite, authentification, CSRF, CORS), ceux de l'application, du groupe et de la route ; `mw.idempotency` passe en dernier d'entre eux ;
2. le cache des réponses pures ;
3. les fichiers statiques ;
4. le routeur, puis **vos middlewares Rythme** (ceux de l'application, du groupe, de la route), puis le handler ;
5. les en-têtes de `mw` (sécurité, CORS, identifiants), la compression, le journal.

Une réponse n'est gardée par le cache que si rien de ce qu'elle a lu ne peut changer : un middleware Rythme qui lit un en-tête, un cookie, la session ou l'utilisateur fait calculer sa route à chaque requête, et les middlewares de `mw` passent avant le cache : une page gardée demande toujours son mot de passe au visiteur suivant.
