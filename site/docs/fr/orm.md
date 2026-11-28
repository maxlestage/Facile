# ORM et bases de données

L'ORM de Facile décrit les données avec des **modèles**, les cherche avec des **requêtes** qui sont des valeurs, et les lit ou les écrit avec `db`. Le même code tourne sur chacune des bases ci-dessous, choisie par une URL.

| URL | Base | Dans `facile` |
|---|---|---|
| `memory://` (par défaut) | en mémoire, partagée par les workers, vidée quand le serveur s'arrête | toujours |
| `memory://data/app.facile` | en mémoire, gardée dans un fichier et relue au démarrage | toujours |
| `sqlite://app.db` | SQLite, dans un fichier : rien à installer | oui |
| `postgres://user:mdp@hote/base` | PostgreSQL, en TLS (Heroku Postgres, Supabase...) | oui |
| `mysql://user:mdp@hote/base`, `mariadb://...` | MySQL et MariaDB | oui |
| `redis://hote:6379`, `rediss://...` | Redis | oui |
| `mongodb://hote/base`, `mongodb+srv://...` | MongoDB | avec la fonctionnalité `mongodb` |

L'URL vient de la variable `DATABASE_URL`, ou de `database(app "sqlite://app.db")`. Si l'URL est fausse ou si le serveur ne répond pas, l'application ne démarre pas, et dit pourquoi. Voir [Choisir la base](#choisir-la-base) pour savoir laquelle prendre, et ce que chacune demande.

## Modèles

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
  etiquettes: :json
  courriel: field(:text {email: true})
  statut: field(:text {one_of: ["ouverte" "fermee"] default: "ouverte"})
  projet: belongs_to("projets")
})

app("Projets") |> models([projets taches])
```

Chaque table a un `id` (entier, généré par la base) et, sauf `model(... {timestamps: false})`, `created_at` et `updated_at`.

| Sorte | Valeur Rythme |
|---|---|
| `:text`, `:int`, `:float`, `:bool` | Text, Int, Float, Bool |
| `:date` | un texte `2026-10-19` |
| `:datetime` | un texte `2026-10-19T08:30:00Z` |
| `:json` | n'importe quelle valeur (liste, enregistrement...) |

Les règles de `field` : `required`, `unique`, `default`, `min` et `max` (valeur pour un nombre, longueur pour un texte), `email`, `one_of`, `index`. Un champ vide (`None`) vaut `None` à la lecture.

**Les tables se créent seules** : au démarrage, `facile` crée les tables des modèles de `models(...)` et ajoute les colonnes qui leur manquent. Les noms de tables et de champs sont vérifiés (minuscules, chiffres, `_`) : ils ne peuvent pas servir d'injection SQL, et toutes les valeurs passent en paramètres.

## Requêtes

Un modèle est aussi la requête de toutes ses lignes. Chaque fonction en renvoie une nouvelle :

```rythme
urgentes = taches
  |> where(:fait false)                         # égal
  |> where(:priorite ">=" 4)                   # =, !=, <, <=, >, >=
  |> where(:titre :contains "lait")            # :contains, :starts_with, :ends_with (sans casse)
  |> where(:statut :in ["ouverte"])            # :in, :not_in
  |> where(:echeance None)                      # IS NULL
  |> order_by(:echeance)                         # :asc par défaut, ou :desc
  |> order_by(:priorite :desc)
  |> limit(20)
  |> offset(40)

au_choix = taches |> where_any([[:priorite 5] [:fait true]])       # l'une ou l'autre
trouvees = taches |> search([:titre :courriel] "ada")                # un texte dans l'un des champs
legeres = taches |> pick([:id :titre])                                # seulement ces champs
```

### Conditions

`where(requête champ valeur)` garde les lignes où le champ a la valeur ; `where(requête champ opérateur valeur)` le compare. Plusieurs `where` doivent tous être remplis.

| Condition | Écrire |
|---|---|
| égal, différent | `where(q :fait false)`, `where(q :statut "!=" "fermee")` (aussi `:eq`, `:ne`) |
| comparaisons | `"<"`, `"<="`, `">"`, `">="` (aussi `:lt`, `:le`, `:gt`, `:ge`) : `where(q :priorite ">=" 3)` |
| entre deux valeurs, toutes deux comprises | `where(q :prix :between [10 20])` |
| dans une liste, hors d'une liste | `where(q :statut :in ["ouverte" "en_retard"])`, `:not_in` |
| vide, non vide | `where(q :echeance None)` ou `:is_null` ; `where(q :echeance "!=" None)` ou `:not_null` |
| un texte dedans, au début, à la fin (sans la casse) | `:contains`, `:starts_with`, `:ends_with` |
| un motif | `where(q :titre :like "Fact_re %")` : `%` est un texte quelconque, `_` un caractère ; `:ilike` ignore la casse |
| l'une de plusieurs conditions | `where_any(q [[:priorite 5] [:fait true]])` |
| le contraire d'une condition | `where_not(q :statut "fermee")`, `where_not(q :prix :between [10 20])` |

Dans un motif, écrivez `\%` et `\_` pour les caractères eux-mêmes (dans un texte Rythme, où `\` s'écrit deux fois : `"100\\%"`). `:contains`, `:starts_with` et `:ends_with` prennent leur texte tel quel : un `%` y est un `%`.

Les conditions se combinent. Dans `where_any`, une condition peut être une liste de conditions à remplir toutes, ou `[:not condition]` :

```rythme
# (priorité au-dessus de 2 et dans ce projet) ou faite
taches |> where_any([[[:priorite ">" 2] [:projet_id 7]] [:fait true]])

# pas en retard, ou sans échéance
taches |> where_any([[:not [:echeance "<" "2026-11-01"]] [:echeance :is_null]])

# pas (ouverte et urgente)
taches |> where_not([[:statut "ouverte"] [:priorite 5]])
```

Un champ vide n'est ni égal à une valeur ni différent d'elle, comme en SQL : `where(q :poids "!=" 1.5)` et `where_not(q :poids 1.5)` ne gardent pas les lignes sans poids. Ajoutez-les avec `where_any(q [[:poids "!=" 1.5] [:poids :is_null]])`.

## Lire

```rythme
db.all(q)                   # la liste des enregistrements
db.first(q)                 # Some(enregistrement) ou None
db.find(taches 42)         # Some(enregistrement) ou None
db.count(q)                 # un Int
db.exists(q)                # un Bool
db.sum(q :priorite)        # Some(n), ou None sans lignes ; aussi db.avg, db.min, db.max
db.count_by(q :statut)     # un Dict : valeur -> nombre de lignes
db.paginate(q 2 20)       # {items, page, per_page, total, pages}
```

## Relations

```rythme
avec_projet = taches |> include(:projet) |> db.all       # chaque tâche a son champ `projet` : Some(...) ou None
avec_taches = projets |> include(:taches) |> db.all      # chaque projet a la liste de ses tâches
```

`belongs_to("projets")` enregistre `projet_id` ; `has_many("taches" :projet)` lit les tâches dont `projet_id` est l'id du projet. `include` fait **une requête de plus**, pas une par ligne.

## Écrire

```rythme
match db.insert(taches {titre: "Lait" projet: maison})
  Ok(tache) -> json(tache 201)                          # avec son id et ses dates
  Err(e) -> json(e e.status)                            # {status: 422, error, fields: {titre: "..."}}
end

db.insert_all(taches [{titre: "A"} {titre: "B"}])      # toutes ou aucune
db.update(taches 42 {fait: true})                      # Ok(enregistrement), Err(:not_found), Err({status: 422...})
db.save(taches tache)                                   # insère sans id, met à jour avec un id
db.update_where(taches |> where(:fait true) {statut: "fermee"})   # Ok(nombre)
db.delete(taches 42)                                    # true si elle existait
db.delete_where(taches |> where(:statut "fermee"))      # le nombre de lignes
db.validate(taches {titre: "x"})                        # vérifie sans écrire
```

Chaque écriture est vérifiée par les règles des champs : un enregistrement qu'elles refusent donne `Err({status: 422 ...})`, un champ inconnu aussi ; une valeur `unique` qu'une autre ligne a déjà donne `Err({status: 409 ...})`, avec le champ dans `fields` tout de même.

## Transactions

```rythme
fn virement(req) = db.transaction do
  db.update(comptes 1 {solde: 50})?
  db.update(comptes 2 {solde: 150})?
  Ok("fait")
end
```

Tout ce que la fonction écrit est gardé, sauf si elle renvoie `Err(...)` ou s'arrête sur une erreur : alors **rien** n'est gardé. Une transaction dans une autre devient un point de sauvegarde.

**Recommencée en cas de conflit.** Quand deux transactions se gênent, la base en arrête une : un interblocage (PostgreSQL, MySQL), un échec de sérialisation (PostgreSQL), une base où une autre connexion a écrit entre-temps (SQLite), des tables qu'un autre client a changées pendant la transaction (Redis). `db.transaction` annule alors tout et exécute de nouveau la fonction, jusqu'à cinq fois en tout, avec une courte attente entre deux. La fonction peut donc s'exécuter plus d'une fois : gardez-y ce qui appartient à la transaction (les lectures et les écritures de la base), pas ce qui ne doit arriver qu'une fois (l'envoi d'un e-mail). Après cinq conflits de suite, la requête s'arrête sur une erreur et rien n'est écrit.

## SQL écrit à la main

```rythme
db.sql("SELECT statut, COUNT(*) AS n FROM taches WHERE priorite >= ? AND fait = ? GROUP BY statut" [3 false])
# Ok([{statut: "ouverte", n: 4}, ...]) ou Err(message)
```

Les `?` sont des paramètres (Facile les écrit `$1`, `$2`... pour PostgreSQL). `db.sql` est fait pour les bases SQL (SQLite, PostgreSQL, MySQL) ; avec les autres il donne `Err(message)`. Mettez une virgule entre le texte et la liste : une liste juste après un texte en prendrait un caractère.

## Une API REST en une ligne

```rythme
app("API") |> resource("/api/taches" taches)
```

| Requête | Effet |
|---|---|
| `GET /api/taches` | la liste ; `?fait=false` filtre, `?q=lait` cherche, `?order=-id` trie, `?limit=10&offset=20`, ou `?page=2&per_page=10` ; le nombre de lignes avant `limit` et `offset` est dans l'en-tête `X-Total-Count` |
| `POST /api/taches` | crée (JSON ou formulaire) : `201` et la ligne |
| `GET /api/taches/:id` | une ligne |
| `PUT /api/taches/:id` | remplace tous les champs |
| `PATCH /api/taches/:id` | change les champs donnés |
| `DELETE /api/taches/:id` | `204` |

| Quand | Statut | Corps |
|---|---|---|
| le corps n'est pas un objet JSON (ni un formulaire) | `400` | `{"error": "le corps doit être un objet JSON"}` |
| aucune ligne n'a cet `id` | `404` | `{"error": "not found"}` |
| une valeur `unique` est déjà prise | `409` | `{"status": 409, "error": "courriel est déjà pris", "fields": {"courriel": "est déjà pris"}}` |
| les règles des champs refusent la ligne | `422` | `{"status": 422, "error": "...", "fields": {"titre": "est obligatoire"}}` |
| la méthode n'a pas d'action (`resource(app chemin modele [:list :show])`) | `405` | avec l'en-tête `Allow` |

`resource(app chemin modele [:list :show])` ne garde que certaines actions. Les middlewares de l'application s'appliquent aussi à ces routes ; pour garder une API, montez-la : `mount(app "/api" api)` avec `middleware(api mw.bearer(jeton))`.

## Choisir la base

| Prenez | Quand |
|---|---|
| `memory://` | vous développez ou testez : rien à installer, vidée à chaque démarrage |
| `memory://data/app.facile` | une petite application sur une machine qui a un disque : la vitesse de la mémoire, et les données gardées |
| `sqlite://app.db` | une machine qui a un disque, plus de données que la mémoire n'en tient à l'aise, du SQL à la main |
| `postgres://...` | la production, plusieurs machines, une base gérée (le choix par défaut) |
| `mysql://...`, `mariadb://...` | votre hébergeur ou votre entreprise fait tourner MySQL ou MariaDB |
| `redis://...` | des sessions, des caches, des files, des tables de taille modeste qui doivent être rapides |
| `mongodb://...` | vos données vivent déjà dans MongoDB |

Tout ce que décrit cette page fonctionne sur chacune : modèles, colonnes ajoutées, validation, `unique`, relations, agrégats, pages, transactions avec points de sauvegarde, `resource`. `db.sql` demande une base SQL.

### La base en mémoire gardée dans un fichier

`DATABASE_URL=memory://data/app.facile` garde tout en mémoire, partagé par les workers comme `memory://`, et écrit aussi chaque changement dans le fichier, relu quand le serveur redémarre. Le chemin part du dossier de l'application ; le fichier et son dossier sont créés s'ils manquent.

Le fichier est du texte, un changement par ligne, chacun avec une somme de contrôle. Un changement est ajouté à la fin, en une écriture, quand il est gardé (à la fin de sa transaction) : il survit à un plantage du serveur. Une ligne coupée par un plantage se reconnaît à sa somme et est écartée au démarrage suivant (une copie du fichier est gardée à côté, avec `.damaged`). De temps en temps, et à chaque démarrage, le fichier est réécrit en entier, plus court : dans un fichier voisin, qui prend ensuite sa place d'un coup, si bien que le fichier n'est jamais à moitié écrit.

Il lui faut un disque qui reste (pas celui de Heroku), et un seul processus serveur : deux processus ne doivent pas ouvrir le même fichier.

### MySQL et MariaDB

`mysql://user:motdepasse@hote:3306/base` (ou `mariadb://`, la même chose). Ajoutez `?sslmode=require` pour TLS (`verify_ca` ou `verify_identity` pour vérifier aussi le certificat).

Les tables sont créées en `utf8mb4` avec la collation `utf8mb4_bin` : les textes se comparent et se trient comme dans les autres bases (`"a"` diffère de `"A"`). MySQL ne sait pas indexer un texte de longueur quelconque : un champ `:text` qui est `unique` ou `index` est un `VARCHAR` de son `max` (255 sans `max`), donnez donc un `max` aux longs ; les autres textes n'ont pas de limite.

### Redis

`redis://hote:6379`, `redis://:motdepasse@hote:6379/0`, `rediss://...` pour TLS (ajoutez `#insecure` quand le certificat est celui du serveur lui-même, comme sur Heroku). Chaque ligne est un objet JSON dans un hash, lisible par d'autres programmes (`HGET facile:{taches}:rows 1`) ; `?prefix=boutique` met un autre mot que `facile` devant les clés, pour que plusieurs applications partagent un serveur.

Une ligne demandée par son id est lue seule. Toute autre requête lit les lignes de sa table et Facile l'exécute sur elles, comme `memory://` : bien pour des milliers de lignes, pas pour des millions. Chaque écriture est un script que Redis exécute seul ; une transaction est envoyée entière à sa fin, et refusée (puis recommencée) quand un autre client a changé ses tables entre-temps.

### MongoDB

Le pilote de MongoDB amène un grand arbre de crates : il n'est donc pas dans le `facile` installé par défaut :

```sh
cargo install --git https://github.com/maxlestage/Facile facile --locked --features mongodb
```

Sans lui, une URL `mongodb://` arrête l'application au démarrage en donnant cette commande. Chaque modèle est une collection, chaque ligne un document dont le `_id` est l'`id` de la ligne ; un champ vide n'est pas dans le document, et un champ `:json` est la valeur elle-même. Les filtres, le tri, `limit` et `offset` s'exécutent dans MongoDB. Sur un replica set (MongoDB Atlas), `db.transaction` est une transaction de MongoDB ; sur un serveur seul, qui n'en a pas, ce que la fonction a écrit est défait écriture par écriture quand elle échoue.

