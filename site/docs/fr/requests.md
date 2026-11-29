# Requêtes et réponses

## La requête

Un handler reçoit un enregistrement :

| Champ | Valeur |
|---|---|
| `req.method` | `:get`, `:post`, `:put`, `:patch`, `:delete`... |
| `req.path` | le chemin, sans la requête (`/produits/42`) |
| `req.params` | les paramètres du chemin : `req.params.id` |
| `req.query` | les paramètres de l'URL : `?page=2` donne `req.query.page`, un texte |

Et des fonctions pour lire le reste :

```rythme
fn info(req) = {
  agent: req.header("user-agent")        # Some(texte) ou None
  theme: req.cookie("theme")             # Some(texte) ou None
  ip: req.ip()                           # l'adresse du client
}

fn creer(req) = match req.json()          # Ok(valeur) ou Err(message)
  Ok(donnees) -> json(donnees 201)
  Err(e) -> problem(400 e)
end

fn formulaire(req) = do
  champs = req.form()                     # un enregistrement : champs.email
  "Merci, {unwrap_or(get(champs "nom") "inconnu")} !"
end
```

`req.body()` donne le corps en texte. Le JSON est lu directement en valeurs Rythme : les objets deviennent des enregistrements, `null` devient `None`.

`req.session()` est la session du visiteur, un enregistrement gardé dans un cookie signé (ou sur le serveur, avec `settings(app {session: {store: :kv}})`), et `req.user()` l'utilisateur connecté, quand l'application a des comptes : voir [Authentification](/docs/authentication).

`req.ip()` est l'adresse de la connexion. Derrière un proxy, c'est celle du proxy : nommez le proxy avec `settings(app {client_ip: :heroku})` (ou `:forwarded`, `:cloudflare`, `:fly`) et `req.ip()` est celle du visiteur, lue dans l'en-tête que ce proxy pose. Sur Heroku, c'est fait pour vous. Voir [Sécurité](/docs/security).

Comme tout `valeur.nom()` de Rythme, ce sont aussi des fonctions de leur nom : `req.ip()` est `ip(req)`, `req.cookie("theme")` est `cookie(req "theme")`. `facile check` les connaît toutes, dans un texte aussi (`"Bonjour {req.ip()}"`) ; un nom qu'il ne connaît pas après le point est un avertissement (`W005`), avec le nom le plus proche qu'il connaît.

## Ce que renvoie un handler

| Valeur renvoyée | Réponse |
|---|---|
| un texte | `200`, `text/plain` |
| une vue (`div(...)`) | `200`, HTML |
| `page(...)` | un document HTML complet |
| un enregistrement, une liste, un nombre | `200`, JSON |
| `Ok(x)`, `Some(x)` | la réponse de `x` |
| `None` | `404` |
| `Err(:not_found)`, `Err(:forbidden)`... | le statut correspondant, en JSON |
| `Err({status: 422 ...})` | ce statut, et l'enregistrement en JSON |
| `Err("message")` | `400` et `{"error": "message"}` |
| `()` | `204`, sans corps |

Les erreurs sont des valeurs : l'opérateur `?` de Rythme fait remonter un `Err` jusqu'à la réponse.

```rythme
fn terminer(req) = do
  tache = db.update(taches req.params.id {fait: true})?   # Err(:not_found) devient 404
  json(tache)
end
```

## Construire une réponse

```rythme
html("<p>Bonjour</p>")                       # du HTML, ou une vue
json({ok: true} 201)                        # du JSON, avec un statut
"Introuvable" |> status(404)                 # n'importe quelle réponse, autre statut
redirect("/connexion")                       # 303 See Other (301, 302, 307, 308 possibles)
send_file("rapports/mars.pdf")               # un fichier, avec son type
send_file("fichiers/facture-42.pdf" {download: "facture.pdf"})   # enregistré par le navigateur sous ce nom
send_file(req.params.chemin {root: "envois"})  # un chemin venu de la requête, gardé dans un dossier (404 sinon)
no_content()                                 # 204
problem(422 "le titre manque")              # {"error": "le titre manque"} et 422

json(produits)
  |> with_header("cache-control" "public, max-age=60")
  |> with_cookie("vu" "oui" {max_age: 86400 same_site: "lax"})
```

`with_cookie` pose `HttpOnly` et `SameSite=Lax` par défaut, et `Secure` en production et sur le HTTPS du serveur ; `with_cookie(res "session" "" {max_age: 0})` supprime un cookie. Un en-tête ne peut pas contenir de retour à la ligne : Facile le refuse.

| Réponse | S'écrit |
|---|---|
| du texte, avec un statut | `"en attente" \|> status(202)` |
| du JSON | un enregistrement ou une liste, ou `json(valeur 201)` |
| du HTML | une vue, `page(...)`, ou `html(texte)` |
| seulement un statut | `no_content()`, `"" \|> status(202)` |
| une erreur | `problem(422 "le titre manque")`, `Err(:forbidden)` |
| une redirection | `redirect(url)`, `redirect(url 301)` |
| un fichier | `send_file(chemin)` |
| un téléchargement | `send_file(chemin {download: "nom.pdf"})` |
| un en-tête, un cookie | `with_header(res nom valeur)`, `with_cookie(res nom valeur options)` |
| une session | `with_session(res {panier: [1 2]})`, `clear_session(res)` (voir [Authentification](/docs/authentication)) |

| Redirection | Statut | Quand |
|---|---|---|
| `redirect(url)` | `303 See Other` | après un formulaire |
| `redirect(url 302)` | `302 Found` | une redirection temporaire |
| `redirect(url 307)` | `307 Temporary Redirect` | temporaire, la méthode et le corps sont gardés |
| `redirect(url 301)` | `301 Moved Permanently` | une page déplacée pour de bon |
| `redirect(url 308)` | `308 Permanent Redirect` | pour de bon, la méthode et le corps sont gardés |

Chaque code a sa forme : le `Redirect::to` de Paquets est `redirect(url 302)`, `Redirect::see_other` est `redirect(url)`, `Redirect::temporary` est `redirect(url 307)` et `Redirect::permanent` est `redirect(url 301)`. Un autre code est une erreur qui dit lesquels existent (`une redirection est 301, 302, 303, 307 ou 308`).

## Le cache de la pureté

Rythme est **purement fonctionnel** : une fonction donne toujours le même résultat pour les mêmes arguments. Facile s'en sert : quand une réponse à un `GET` n'a lu que son chemin et sa requête — ni en-tête, ni cookie, ni base de données, ni horloge, ni fichier — elle est gardée et redonnée telle quelle aux requêtes suivantes, en quelques dizaines de nanosecondes.

Rien à déclarer : Facile observe ce que le handler lit. Dès qu'il appelle `req.header`, `req.session`, `req.user`, `db.all`, `now()`, `random()`, `uuid()`, `read` (un fichier ou une adresse web, comme en REBOL), `read_file`, `http_get`..., sa réponse n'est pas gardée. Pour s'en passer complètement :

```rythme
app("Site") |> settings({cache: false})
```

## En même temps : `async fn` et `await`

Un handler qui a besoin de plusieurs choses lentes (services web, requêtes) peut toutes les lancer d'un coup et les attendre ensemble : chaque `async fn` tourne sur un autre cœur, donc la réponse prend à peu près le temps de la plus lente, pas leur somme.

```rythme
async fn meteo(ville) = http_get("https://wttr.in/{ville}?format=3")

fn accueil(req) = do
  [paris lyon] = await_all([meteo("Paris") meteo("Lyon")])
  {paris: paris lyon: lyon}
end
```

Une tâche reçoit des copies de ses arguments et peut utiliser les fonctions de Facile et la base de données, comme le handler. Une réponse qui a attendu une tâche n'est jamais gardée par le cache de la pureté : Facile ne peut pas voir ce que la tâche a lu.
