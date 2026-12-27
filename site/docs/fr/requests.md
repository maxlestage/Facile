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

`req.ip()` est l'adresse de la connexion. Derrière un proxy, c'est celle du proxy : nommez le proxy avec `settings(app {client_ip: :forwarded})` (ou `:cloudflare`, `:fly`) et `req.ip()` est celle du visiteur, lue dans l'en-tête que ce proxy pose. Voir [Sécurité](/docs/security).

Comme tout `valeur.nom()` de Rythme, ce sont aussi des fonctions de leur nom : `req.ip()` est `ip(req)`, `req.cookie("theme")` est `cookie(req "theme")`. `facile check` les connaît toutes, dans un texte aussi (`"Bonjour {req.ip()}"`) ; un nom qu'il ne connaît pas après le point est un avertissement (`W005`), avec le nom le plus proche qu'il connaît.

## Octets et fichiers

`req.body()` est le corps lu comme du texte. `req.bytes()` est le corps tel qu'il est arrivé, quoi qu'il contienne (une image, un PDF, un webhook signé) : une liste d'octets, des nombres entiers de 0 à 255, la même valeur que donne `bytes("texte")` de Rythme et que prend `ws.send_binary` des WebSockets. `binary(octets type)` renvoie des octets tels quels :

```rythme
fn vignette(req) = binary(req.bytes() "image/png")
```

Un formulaire qui porte des fichiers est envoyé par le navigateur avec `enctype="multipart/form-data"`. `req.multipart()` le lit : `Ok({fields files})`, où `fields` est un enregistrement des champs qui ne sont pas des fichiers (comme les donne `req.form()`) et `files` la liste des fichiers.

| Champ d'un fichier | Valeur |
|---|---|
| `file.name` | le nom du champ du formulaire (`<input type="file" name="photo">`) |
| `file.filename` | le nom donné par le navigateur, sans aucun dossier (`plage.png`) : celui du visiteur, jamais un chemin auquel se fier |
| `file.content_type` | son type de média, tel que le navigateur l'a dit (`image/png`), ou deviné d'après son nom |
| `file.size` | sa taille, en octets |
| `file.save(chemin)` | l'écrit sous un chemin du dossier de l'application (ses dossiers sont créés) : `Ok(chemin)` ou `Err(message)` |
| `file.bytes()` | ses octets ; `file.body()` son contenu en texte |

```rythme
fn page_envoi(req) = page({title: "Une photo"} [
  form({method: "post" action: "/photos" enctype: "multipart/form-data"} [
    h("input" {type: "text" name: "legende"})
    h("input" {type: "file" name: "photo" accept: "image/*"})
    button("Envoyer")
  ])
])

fn ajouter_photo(req)
  formulaire = req.multipart({max_file: 5000000 max_files: 1})?
  match formulaire.files
    [photo] -> do
      # Un nom à nous : celui du navigateur est celui du visiteur.
      chemin = photo.save("uploads/{uuid()}.png")?
      send_file(chemin) |> with_header("content-type" photo.content_type)
    end
    _ -> problem(422 "choisissez une photo")
  end
end

app("Photos")
  |> on_get("/photos/nouvelle" page_envoi)
  |> on_post("/photos" ajouter_photo)
```

Ce qui ne convient pas est refusé avant que le handler n'aille plus loin, avec `?` : `415` quand la requête n'est pas un tel formulaire, `400` quand il est illisible (pas de délimiteur, une partie coupée ou sans nom), `413` au-delà d'une limite. Les limites sont des options, sous la limite de corps de l'application (8 Mio par défaut, `settings(app {body_limit: 20000000})` pour l'élever) : `{max_file: 5000000}` (le plus gros fichier, en octets ; la limite de corps quand elle n'est pas donnée), `{max_files: 20}`, `{max_parts: 100}` et `{max_field: 1048576}` (le plus gros champ qui n'est pas un fichier). Un fichier est lu là où il est dans le corps de sa requête : `save` le copie une fois, et n'est possible que pendant que cette requête est traitée. `file.bytes()` fait une liste de nombres, un par octet : pour un gros fichier, préférez `save`. Pour garder les octets dans la base, un champ de sorte `:binary` les prend, le fichier lui-même aussi : `db.insert(photos {legende: formulaire.fields.legende image: photo})` ; `binary(ligne.image "image/png")` les renvoie. `binary(photo photo.content_type)` renvoie un fichier du formulaire tel qu'il est arrivé.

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
binary(req.bytes() "image/png")              # des octets, tels quels
no_content()                                 # 204
problem(422 "le titre manque")              # {"error": "le titre manque"} et 422

json(produits)
  |> with_header("cache-control" "public, max-age=60")
  |> with_cookie("vu" "oui" {max_age: 86400 same_site: "lax"})
```

`send_file` lit un gros fichier par morceaux à mesure que le client les prend, répond aux requêtes `Range` (`206`) et à `If-Modified-Since` (`304`), et donne son `Last-Modified`, son `ETag` et `Accept-Ranges` (voir [Fichiers statiques](/docs/routes#fichiers-statiques)).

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
| des octets | `binary(octets "image/png")` |
| un corps fait au fil du temps | `stream(état pas)`, `sse.stream(état pas)`, une route de `on_sse` (voir [Flux et Server-Sent Events](/docs/streaming)) |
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

## Un programme dans un autre langage

`ask` envoie une valeur à un programme dans n'importe quel langage et lit sa réponse, les deux en JSON ; `run` lance un programme et donne ce qu'il écrit. Le programme démarre dans le dossier de l'application :

```rythme
fn moyenne(req)
  nombres = req.json()?
  ask("moyenne.py" nombres {seconds: 5})
end
```

```python
# moyenne.py
import json, sys
nombres = json.load(sys.stdin)
print(json.dumps(sum(nombres) / len(nombres)))
```

Aucun shell ne lit la commande : ce qu'envoie un visiteur ne peut rien lancer d'autre. Donnez `seconds` : le worker attend le programme, et sans limite un programme qui ne finit jamais le retient.

## Le cache de la pureté

Une fonction Rythme **ne change rien hors d'elle** : pour les mêmes arguments, elle donne le même résultat tant qu'elle ne lit rien du monde. Facile s'en sert : quand une réponse à un `GET` n'a lu que son chemin et sa requête — ni en-tête, ni cookie, ni base de données, ni horloge, ni fichier — elle est gardée et redonnée telle quelle aux requêtes suivantes, en quelques dizaines de nanosecondes.

Rien à déclarer : Facile observe ce que le handler lit. Dès qu'il appelle `req.header`, `req.session`, `req.user`, `db.all`, `now()`, `random()`, `uuid()`, `read` (un fichier ou une adresse web, comme en REBOL), `read_file`, `http_get`, `run`, `ask`..., sa réponse n'est pas gardée. Pour s'en passer complètement :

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

Un service peut être lent, ou ne pas répondre. `await_for(tâche secondes)` attend au plus ce temps, puis arrête la tâche et donne `Err(message)` ; `await_first(tâches)` prend la première réponse et arrête les autres :

```rythme
fn accueil(req) = match await_for(meteo("Paris") 2)
  Ok(Ok(temps)) -> {paris: temps}
  _ -> {paris: "indisponible"}
end
```

Une tâche peut aussi donner ses valeurs une par une, par un canal : `send` en met une, `for ... in` les prend pendant que la tâche travaille, et `close` dit que c'est fini :

```rythme
async fn bulletins(villes sortie) = do
  for ville in villes do send(sortie await(meteo(ville)))
  close(sortie)
end

fn accueil(req) = do
  sortie = channel()
  bulletins(["Paris" "Lyon"] sortie)
  bons = 0
  for bulletin in sortie do if is_ok(bulletin) then bons += 1
  {recus: bons}
end
```

Une tâche reçoit des copies de ses arguments et peut utiliser les fonctions de Facile et la base de données, comme le handler. Une réponse qui a attendu une tâche ou utilisé un canal n'est jamais gardée par le cache de la pureté : Facile ne peut pas voir ce que la tâche a lu.
