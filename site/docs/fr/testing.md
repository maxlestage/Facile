# Tests

Les tests font partie de Rythme : `test "nom" ... end`, avec `assert` et `assert_eq`. `facile test` les lance **contre votre application** : les requêtes lui arrivent directement, à travers le bouclier, les middlewares et vos handlers, sans ouvrir de port, et chaque test part d'une base de données vide, en mémoire.

```rythme
# tests/taches_test.ry

test "une tâche est créée, puis listée"
  creee = client.post("/api/taches" {json: {titre: "Lait"}})
  assert_eq(creee.status 201)
  assert_eq(creee.json.titre "Lait")
  assert_eq(len(client.get("/api/taches").json) 1)
end

test "la page d'accueil liste les tâches"
  reponse = client.get("/")
  assert_eq(reponse.status 200)
  assert(reponse.body.contains("<h1>Mes tâches</h1>") "le titre de la page")
end
```

```sh
facile test
# tests/taches_test.ry
#   ✓ une tâche est créée, puis listée
#   ✓ la page d'accueil liste les tâches
# 1 fichier(s), 2 test(s) : 2 réussi(s), 0 échoué(s) (12 ms)
```

`facile new` écrit un premier fichier de tests, `tests/app_test.ry`, et `facile add test checkout` un autre (voir [Générateurs](/docs/generators)).

## Lancer les tests

| Commande | Lance |
|---|---|
| `facile test` | tous les fichiers `.ry` du projet qui ont des tests : ceux de `tests/`, et les tests écrits à côté du code (dans le fichier d'un modèle, par exemple) |
| `facile test mon-app` | les tests de l'application de `mon-app/` |
| `facile test tests/taches_test.ry` | un fichier (ou un dossier), dans le dossier de l'application |
| `facile test --filter tache` | les tests dont le nom contient `tache`, quelle que soit la casse |
| `facile test --sqlite` | les mêmes tests, chacun sur une base SQLite vide en mémoire (voir [La base de données](#la-base-de-donnees)) |
| `facile test --nuage` | les mêmes tests, chacun sur une branche à lui du serveur Nuage DB de `NUAGE_URL` : une copie de ses données (voir [La base de données](#la-base-de-donnees)) |

Un test réussit s'il se termine sans erreur et que sa valeur n'est ni `false`, ni `Err(...)`, ni `None`. Un test qui échoue montre où, avec les deux valeurs :

```text
tests/taches_test.ry
  ✓ une tâche est créée, puis listée
  ✗ la page d'accueil liste les tâches
erreur[E015]: assertion échouée : les valeurs sont différentes
 --> tests/taches_test.ry:12:3
   |
12 |   assert_eq(reponse.status 200)
   |   ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
   |
   = note: obtenu :  404
       attendu : 200

1 fichier(s), 2 test(s) : 1 réussi(s), 1 échoué(s) (14 ms)
```

La commande se termine avec un statut différent de 0 quand un test échoue, quand un fichier de tests a des erreurs, quand un filtre ne trouve aucun test, et quand l'application elle-même ne se charge pas ou ne démarre pas : l'intégration continue peut compter dessus. Quand un handler s'arrête sur une erreur, son message est montré aussi.

Les tests sont ceux de Rythme : tout ce que `rythme test` connaît marche ici, plusieurs vérifications dans un test, `?` sur un `Result`, `check_all` pour les propriétés.

## D'où part un test

Avant **chaque** test :

- la base de données est vidée : une nouvelle, **en mémoire**, quoi que disent `NUAGE_URL`, `DATABASE_URL`, `nuage(app "data")` ou `database(app ...)`. Les données de votre projet (le dossier `data/`, un fichier, un serveur) ne sont jamais ouvertes ;
- l'application est démarrée dessus comme le serveur la démarre : ses [migrations](/docs/orm#migrations) passent, les tables de ses modèles sont créées, puis `on_start` s'exécute. Un test d'une application dont `on_start` ajoute deux lignes part avec ces deux lignes ;
- rien ne reste du test d'avant : aucun cookie, aucune clé dans le [stockage clé-valeur](/docs/orm#le-stockage-cle-valeur), aucune requête comptée par une limite de débit, aucune connexion ratée, aucune réponse gardée.

Les tests passent l'un après l'autre, dans l'ordre de leur fichier. L'application tourne comme avec `facile dev` (erreurs détaillées), sans le journal des requêtes.

## Envoyer des requêtes

| Fonction | Requête |
|---|---|
| `client.get(chemin options)` | `GET` |
| `client.post(chemin options)` | `POST` |
| `client.put(chemin options)` | `PUT` |
| `client.patch(chemin options)` | `PATCH` |
| `client.delete(chemin options)` | `DELETE` |
| `client.request(méthode chemin options)` | n'importe quelle méthode : `client.request(:head "/")`, `client.request(:options "/api/taches")` |

| Option | Effet |
|---|---|
| `json: {titre: "Lait"}` | un corps JSON, avec `content-type: application/json` |
| `form: {email: "ada@example.com"}` | le corps d'un formulaire, encodé ; une liste envoie son nom plusieurs fois |
| `body: "texte"` | un corps brut : un texte, ou des octets (`body: [137 80 78 71]`) envoyés tels quels |
| `multipart: {titre: "Vacances" photo: {filename: "plage.png" content_type: "image/png" body: octets}}` | un formulaire avec des fichiers, comme l'envoie un navigateur : un champ dont la valeur est un enregistrement avec un `filename` est un fichier (`body` est son contenu, un texte ou des octets ; `content_type` est deviné d'après le nom quand il n'est pas donné) ; une liste envoie son nom plusieurs fois |
| `headers: {accept: "text/html" "x-api-key": "secret"}` | des en-têtes ; un en-tête écrit ici remplace celui que posent `json` ou `form` |
| `query: {q: "deux mots" page: 2}` | la requête, encodée, ajoutée au chemin |

```rythme
client.post("/login" {form: {email: "ada@example.com" password: "correct horse battery"}})
client.get("/recherche" {query: {q: "café crème"}})
client.get("/api/taches?fait=true" {headers: {authorization: "Bearer {jeton}"}})
```

Une requête vient de la machine du serveur (`req.ip()` vaut `127.0.0.1`), comme celles de votre navigateur pendant le développement : le [panneau d'administration](/docs/admin) et les [métriques](/docs/operations) lui répondent. Les fonctions de `client` n'existent que dans les tests : une application qui en appelle une ne passe pas `facile check`.

## Lire les réponses

Chaque fonction donne la réponse dans un enregistrement :

| Champ | Valeur |
|---|---|
| `reponse.status` | le statut, un nombre : `assert_eq(reponse.status 404)` |
| `reponse.headers` | un enregistrement, par nom en minuscules : `reponse.headers.location`, `reponse.headers["content-type"]` ; un en-tête envoyé plusieurs fois a ses valeurs séparées par des virgules |
| `reponse.body` | le corps, un texte |
| `reponse.bytes()` | le corps tel qu'il est arrivé, une liste d'octets : ce qui n'est pas du texte (une image, un téléchargement) |
| `reponse.json` | le corps lu comme du JSON quand la réponse est du JSON (les objets sont des enregistrements : `reponse.json.titre`), `None` sinon |

Les redirections ne sont pas suivies : un handler qui renvoie `redirect("/")` donne le statut `303` et `reponse.headers.location`. Un corps fait au fil du temps (`stream`, `sse.stream`) arrive entier, sa fonction appelée jusqu'au bout sans attendre `every` ; une route de `on_sse` donne ce qu'un client reçoit quand il se connecte (voir [Flux et Server-Sent Events](/docs/streaming#dans-les-tests)).

```rythme
test "une mauvaise entrée est refusée"
  assert_eq(client.post("/api/taches" {body: "\{oups"}).status 400)         # pas du JSON
  refusee = client.post("/api/taches" {json: {}})
  assert_eq(refusee.status 422)
  assert_eq(refusee.json.fields.titre "est obligatoire")
  assert_eq(client.get("/api/taches/999").status 404)
  assert_eq(client.post("/").status 405)
end
```

## Cookies, sessions et connexions

Les cookies qu'une réponse pose sont renvoyés par les requêtes suivantes **du même test**, comme le fait un navigateur : une [session](/docs/authentication#les-sessions) dure le temps du test.

```rythme
test "le panier garde ce qu'on y ajoute"
  client.post("/panier/42")
  client.post("/panier/43")
  assert_eq(client.get("/panier").json [42 43])
end
```

Avec des [comptes](/docs/authentication), `client.login` connecte un utilisateur sans passer par la page de connexion :

```rythme
test "le tableau de bord est pour les utilisateurs connectés"
  assert_eq(client.get("/tableau").status 401)
  utilisateur = client.login({email: "ada@example.com" name: "Ada"})
  assert_eq(client.get("/tableau").body "Bonjour Ada")
  client.logout()
  assert_eq(client.get("/tableau").status 401)
end

test "l'arrière-boutique est pour les administrateurs"
  client.login("ada@example.com")
  assert_eq(client.get("/gestion").status 403)
  client.login({email: "chef@example.com" admin: true})
  assert_eq(client.get("/gestion").status 200)
end
```

| Fonction | Effet |
|---|---|
| `client.login({email name password admin})` | l'utilisateur de cette adresse est connecté pour les requêtes suivantes ; il est créé s'il n'existe pas (`admin: true` pour un administrateur). Une adresse seule suffit : `client.login("ada@example.com")`. Donne l'utilisateur, `{id email name admin ...}` |
| `client.login(utilisateur)` | connecte un utilisateur fait par `auth.create_user` |
| `client.logout()` | les requêtes suivantes viennent d'un visiteur ; les autres cookies sont gardés. Avec les sessions gardées sur le serveur (`settings(app {session: {store: :kv}})`), la connexion est supprimée du stockage, comme par la page de déconnexion |
| `client.forget()` | il ne reste aucun cookie : un nouveau visiteur |
| `client.cookies()` | les cookies gardés, par nom : `client.cookies().facile_session` |

Les pages des comptes se testent comme les autres (`client.post("/login" {form: {...}})`, `client.post("/register" ...)`). **Les mots de passe sont hachés presque sans travail sous `facile test`**, sans écrire `hasher: :fast_for_tests` : un test qui inscrit ou connecte quelqu'un n'attend pas Argon2id. Une clé signe les sessions et les connexions des tests : il n'y a pas d'`APP_KEY` à donner. Avec `settings(app {session: {store: :kv}})`, `client.login` garde la connexion dans le stockage clé-valeur du test, comme la page de connexion : `auth.logout_everywhere(utilisateur)` y met fin.

## La base de données

Un test lit et écrit la base avec `db`, comme un handler. Il utilise les fichiers qui définissent les modèles :

```rythme
use ../models/tache

test "les tâches faites ne sont pas listées"
  db.insert(tache.taches {titre: "Ancienne" fait: true})?
  db.insert(tache.taches {titre: "Nouvelle"})?
  listees = client.get("/api/taches?fait=false").json
  assert_eq(listees.map { |t| t.titre }, ["Nouvelle"])
  assert_eq(db.count(tache.taches) 2)
end
```

> Entre parenthèses ou crochets, une liste d'un seul élément écrite juste après un appel, un bloc, un texte ou un nom est lue comme un indice (`noms["Nouvelle"]`), sauf si autre chose y est écrit sans virgule : mettez une virgule avant, comme ci-dessus (`facile check` signale celles qu'il trouve).

La base des tests est la base en mémoire de Facile (`memory://`) : les modèles, les requêtes, les relations, les transactions, le stockage clé-valeur y marchent comme sur les autres. Elle ne lit pas le SQL : une application qui écrit du SQL à la main (`db.sql`, des migrations en SQL) lance ses tests avec

```sh
facile test --sqlite
```

où chaque test part d'une base SQLite vide, en mémoire elle aussi. Pour vérifier une migration sur une autre base, écrivez son étape pour chacune (`{postgres: "..." default: fn() = ...}`, voir [ORM](/docs/orm#migrations)).

Pour tester sur une copie de vraies données, `NUAGE_URL=https://... NUAGE_TOKEN=... facile test --nuage` lance chaque test sur une branche à lui d'un serveur [Nuage DB](/docs/nuage#des-branches-pour-les-apercus) : la branche part de ce que contient la base principale, l'application démarre dessus (ses migrations, ses tables, `on_start`), et la branche est supprimée quand le test se termine. Un test n'y part pas d'une base vide : il compte ce qu'il ajoute (`db.count(taches)` avant et après), pas les lignes qu'il y a.

## Une application construite dans un test

`client.get("/")` interroge l'application du projet, l'`app.ry` pour lequel `facile test` a été lancé. Avec une application en premier, une requête interroge celle-là : de petites applications écrites dans le fichier de tests, pour tester un middleware ou un handler seul.

```rythme
fn avec_jeton(req next) = match req.header("x-token")
  Some("secret") -> next(req)
  _ -> problem(403 "il faut un jeton")
end

gardee = app("Gardée") |> on_get("/" fn(req) = "entré" [avec_jeton])

test "le middleware arrête les requêtes sans le jeton"
  assert_eq(client.get(gardee "/").status 403)
  assert_eq(client.get(gardee "/" {headers: {"x-token": "secret"}}).body "entré")
end
```

Une telle application est démarrée la première fois qu'un test l'interroge (ses tables, ses migrations données en liste, `on_start`), sur la base du test, qui garde ses lignes. `client.login(membres {email: "ada@example.com"})` s'y connecte. Ses réglages (comptes, sessions, panneau d'administration) remplacent ceux de l'application du projet pendant qu'elle répond.

## Tester la sécurité

Le bouclier tourne aussi dans les tests :

```rythme
test "les attaques sont refusées"
  # Une injection SQL dans la requête : refusée par le pare-feu.
  assert_eq(client.get("/" {query: {q: "1' OR '1'='1"}}).status 403)
  # Un outil d'attaque connu : on lui dit qu'il n'y a rien ici.
  assert_eq(client.get("/" {headers: {"user-agent": "sqlmap/1.7"}}).status 404)
  # Une requête qui écrit, envoyée par un autre site : refusée par la vérification CSRF.
  assert_eq(client.post("/api/taches" {json: {titre: "x"} headers: {"sec-fetch-site": "cross-site"}}).status 403)
end
```

La limite de débit compte les requêtes d'un test, toutes de la même adresse : un test qui en envoie plus que la limite reçoit `429`. Le test suivant repart de zéro.

## Ce que les tests ne couvrent pas

- **Les conversations WebSocket** : `client` envoie des requêtes, pas des trames. Une requête simple sur une route WebSocket reçoit `426` ; testez le handler lui-même en l'appelant avec un événement (voir [WebSocket](/docs/websocket#tester)).
- **Le réseau** : aucun port n'est ouvert. Ce que seul le moteur fait (lire une requête sur une connexion, les délais, TLS, HTTP/2 et HTTP/3) n'y est pas.
- **Le navigateur** : un îlot se teste par son HTML (`reponse.body`), et sa fonction `update` en l'appelant ; rien n'exécute de JavaScript ni de WebAssembly.
- **Plusieurs workers** : les tests tournent sur un seul thread.

## En intégration continue

Le workflow qu'écrit `facile deploy github` (`.github/workflows/ci.yml`) lance `facile check .` puis `facile test .` à chaque envoi. Aucun des deux n'a besoin d'une base ni d'une clé.

## Ensuite

- [Générateurs](/docs/generators) : `make:test`, et les tests qu'écrivent les autres générateurs.
- [Requêtes et réponses](/docs/requests) : ce que les handlers lisent et renvoient.
- [La référence](/docs/reference#client-dans-les-tests) : toutes les fonctions de `client`.
