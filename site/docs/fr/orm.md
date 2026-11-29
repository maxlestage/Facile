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
| `nuage(app "data")`, `NUAGE_URL=https://...` | [Nuage DB](/docs/nuage) : un dossier du projet, ou un serveur Nuage DB | oui |

L'URL vient de la variable `DATABASE_URL`, ou de `database(app "sqlite://app.db")` ; `NUAGE_URL` (un serveur Nuage DB, ou un dossier) l'emporte sur les deux. Si l'URL est fausse ou si le serveur ne répond pas, l'application ne démarre pas, et dit pourquoi. Voir [Choisir la base](#choisir-la-base) pour savoir laquelle prendre, et ce que chacune demande.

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

Chaque table a un `id` (entier, généré par la base) et, sauf `model(... {timestamps: false})`, `created_at` et `updated_at`. L'`id` peut être d'une autre sorte : voir [Des id qui ne sont pas des nombres](#des-id-qui-ne-sont-pas-des-nombres).

| Sorte | Valeur Rythme |
|---|---|
| `:text`, `:int`, `:float`, `:bool` | Text, Int, Float, Bool |
| `:date` | un texte `2026-10-19` |
| `:datetime` | un texte `2026-10-19T08:30:00Z` |
| `:time` | un texte `08:30:00` (`"08:30"` est accepté, et gardé avec ses secondes) |
| `:json` | n'importe quelle valeur (liste, enregistrement...) |
| `:uuid` | un texte `550e8400-e29b-41d4-a716-446655440000`, en minuscules ; **fait pour une nouvelle ligne qui n'en donne pas** |
| `:binary` | des octets, en texte Base64 (`"aGVsbG8="`), dans les enregistrements et en JSON ; une liste d'octets (`bytes("hello")`, `req.bytes()`) et un fichier de `req.multipart()` sont acceptés à l'écriture ; `binary(ligne.image "image/png")` les renvoie |

Un champ `:uuid` que vous ne donnez pas en reçoit un nouveau (version 4, aléatoire) : un jeton, un identifiant public. Donné à `None`, un champ facultatif reste vide et un champ `required` est fait ; `field(:uuid {default: None})` n'en fait jamais. `min` et `max` sur un champ `:binary` comptent ses octets. Les trois sont gardés en texte par chaque base, et comparés comme ils sont gardés : un UUID quelle que soit sa casse, une heure avec ou sans ses secondes.

Les règles de `field` : `required`, `unique`, `default`, `min` et `max` (valeur pour un nombre, longueur pour un texte), `email`, `one_of`, `index`, et `fulltext` pour un texte [cherché par mots](#chercher-des-mots). Un champ vide (`None`) vaut `None` à la lecture.

**Plusieurs champs ensemble.** `unique` et `index` sur un champ ne parlent que de ce champ. Les options du modèle prennent des groupes de champs : deux lignes ne peuvent pas avoir les mêmes valeurs pour tous les champs d'un groupe `unique`, alors que chaque champ seul peut se répéter ; un groupe `index` est un seul index sur ses champs, pour les requêtes qui filtrent sur eux ensemble.

```rythme
adhesions = model("adhesions" {
  membre: belongs_to("users")
  equipe: belongs_to("equipes")
  role: field(:text {default: "membre"})
} {unique: [[:membre :equipe]] index: [[:equipe :role]]})
```

Une deuxième ligne avec le même membre et la même équipe reçoit `Err({status: 409 ... fields: {membre_id: "est déjà pris" equipe_id: "est déjà pris"}})`, sur chaque base (un index unique là où la base en a : SQLite, PostgreSQL, MySQL, Nuage DB, MongoDB ; tenu par Facile sur les autres). Un groupe est une liste de champs, nommés par eux-mêmes ou par leur relation (`:membre` pour `membre_id`) ; une ligne où l'un d'eux est vide n'est jamais prise. `db.update_where` ne change pas un champ d'un groupe `unique` : changez ces lignes une à une avec `db.update`.

### Des id qui ne sont pas des nombres

```rythme
pays = model("pays" {nom: field(:text {required: true})} {id: :text})              # un id que vous donnez : "fr"
commandes = model("commandes" {total: :float pays: belongs_to("pays")} {id: :uuid})   # un id que fait Facile
```

| `id` | Une nouvelle ligne | Dans la base |
|---|---|---|
| `:int` (par défaut) | reçoit le nombre suivant, de la base | une clé primaire entière |
| `:uuid` | reçoit un nouvel UUID (version 4), sauf si elle en donne un | une clé primaire texte de 36 caractères |
| `:text` | donne son id (`{id: "fr" nom: "France"}`) : 255 caractères au plus, sur une ligne ; sans lui, `422` sur `id` | une clé primaire texte |

Tout ce qui prend un id prend ceux-là : `db.find(pays "fr")`, `db.update`, `db.delete`, `db.save`, `db.upsert` (qui insère la ligne quand aucune n'a cet id), `where(:id :in [...])`, `include` dans les deux sens, `resource` (`GET /api/pays/fr`, l'id écrit comme les chemins l'écrivent), et le panneau d'administration. Un `belongs_to` vers un tel modèle garde des id de sa sorte (`pays_id` est un texte ci-dessus). Un id qu'une autre ligne a déjà est refusé comme une valeur `unique` (`409`, sur `id`) ; un id ne change plus une fois la ligne écrite. Sans `order_by`, les lignes viennent selon leur id : en textes, octet par octet.

La sorte de `id` se choisit quand la table est faite : la changer pour une table qui a des lignes est une migration à vous.

**Un autre nom de colonne.** `field(:text {column: "e_mail"})` garde le champ dans la colonne `e_mail` : pour une table qui existe déjà, ou un champ que vous renommez sans déplacer ses données. Les enregistrements, les requêtes, `resource` et le panneau d'administration emploient le nom du champ ; seuls `db.sql` et les migrations en SQL voient la colonne.

**Les tables se créent seules** : au démarrage, `facile` crée les tables des modèles de `models(...)` et ajoute les colonnes qui leur manquent. Les noms de tables et de champs sont vérifiés (minuscules, chiffres, `_`) : ils ne peuvent pas servir d'injection SQL, et toutes les valeurs passent en paramètres.

Un nouveau champ doit être de ceux dont les lignes existantes peuvent se passer : facultatif, ou avec un `default`. Un nouveau champ `required` et sans `default`, sur une table qui a des lignes, **arrête le démarrage** avant que rien ne change :

```text
impossible d'ajouter le champ `taches.slug` : les lignes existantes n'auraient pas de valeur pour lui : donnez-lui un `default`, laissez-le facultatif (sans `required: true`), ou remplissez-le dans une migration qui a le modèle pour étape
```

La migration est le moyen d'ajouter un tel champ : elle ajoute la colonne, la remplit, et le démarrage continue (voir [Migrations](#migrations) : `migration(3 "remplir_slug" [taches fn() = ...])`). Une table vide prend n'importe quel champ. Sur Redis et MongoDB, où une table n'a pas de liste de colonnes, Facile retient les champs que chaque table a reçus (dans `facile_columns`), à partir du premier démarrage avec cette version.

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

Les lignes sortent dans le même ordre de chaque base : selon leur `id` sans `order_by` ; avec lui, un champ vide avant les autres et les textes octet par octet (`"Zoe"` avant `"adam"`, `"é"` après `"z"`). Les lignes de même valeur n'ont pas d'ordre à elles : ajoutez `order_by(:id)` après les autres pour leur en donner un. Les comparaisons qui ignorent la casse (`:contains`, `:starts_with`, `:ends_with`, `:ilike`, `search`) l'ignorent aussi pour les lettres accentuées (`É` et `é`).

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
| chaque mot d'une recherche, en mot entier | `where(q :titre :matches "rust orm")` (voir [Chercher des mots](#chercher-des-mots)) |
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

### Chercher des mots

`:contains` cherche un texte n'importe où, à l'intérieur d'un mot aussi. `:matches` cherche des **mots** : les lignes dont le texte contient chaque mot de la recherche, en mot entier, quels que soient la casse et l'ordre.

```rythme
articles |> where(:titre :matches "rust orm") |> db.all    # "An ORM for Rust!", pas "Rusty nails"
```

Un mot est une suite de lettres et de chiffres (`l'été` donne `l` et `été`, `rust-orm_2` donne `rust`, `orm` et `2`) ; une recherche sans aucun mot ne trouve rien, et un champ vide ne correspond jamais. La règle est la même sur chaque base, et `:matches` va avec les autres conditions, dans `where_not` et dans `where_any`, avec `limit`, `db.count`, les agrégats et les écritures. `search` et `:contains` n'ont pas changé.

`memory://` et Redis reconnaissent les mots eux-mêmes. Les autres bases reçoivent la demande des lignes qui contiennent chaque mot, et Facile reconnaît les mots entiers parmi ces lignes : une recherche va aussi vite qu'un `:contains` de ses mots. `field(:text {fulltext: true})` y prépare le champ là où la base le peut :

| Base | `fulltext: true` |
|---|---|
| PostgreSQL | un index des trigrammes du texte (l'extension `pg_trgm`, faite quand le serveur le permet) : les lignes sont trouvées sans lire la table, pour `:matches` et pour `:contains` |
| les autres | accepté, et rien de plus à faire : les lignes sont lues comme pour `:contains` |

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

### Plusieurs à plusieurs

Les articles ont plusieurs étiquettes et les étiquettes plusieurs articles : un troisième modèle les relie, avec un `belongs_to` vers chacun, et `has_many(... {through: ...})` lit à travers lui.

```rythme
articles = model("articles" {titre: :text etiquettes: has_many("etiquettes" {through: "articles_etiquettes"})})
etiquettes = model("etiquettes" {nom: :text articles: has_many("articles" {through: "articles_etiquettes"})})
articles_etiquettes = model("articles_etiquettes" {
  article: belongs_to("articles" {on_delete: :cascade})
  etiquette: belongs_to("etiquettes" {on_delete: :cascade})
} {unique: [[:article :etiquette]] timestamps: false})

articles |> include(:etiquettes) |> db.all                        # chaque article a la liste de ses étiquettes
db.insert(articles_etiquettes {article: bonjour etiquette: actu})   # un lien est une ligne : insérée, supprimée, comptée comme une autre
```

`include` fait **deux requêtes de plus** (les liens, puis les lignes qu'ils nomment), quel que soit le nombre de lignes de départ ; les lignes d'une relation viennent dans l'ordre de leurs liens. Les champs de la table entre les deux sont trouvés par ce à quoi ils renvoient ; nommez-les quand elle renvoie deux fois à la même table : `has_many("users" {through: "abonnements" from: :abonne to: :suivi})`. Avec `on_delete: :cascade` sur les deux, supprimer un article ou une étiquette supprime ses liens et rien d'autre.

### Les références restent vraies

Un `belongs_to` est une clé étrangère que Facile tient lui-même, de la même façon sur chaque base : la ligne qu'il nomme doit exister, et la supprimer fait ce que dit `on_delete` aux lignes qui lui appartiennent.

```rythme
taches = model("taches" {
  titre: :text
  projet: belongs_to("projets")                              # :restrict, par défaut
  liste: belongs_to("listes" {on_delete: :cascade})
  responsable: belongs_to("users" {on_delete: :set_null})
})
```

| `on_delete` | Supprimer la ligne désignée |
|---|---|
| `:restrict` (par défaut) | est refusé tant que des lignes lui appartiennent |
| `:cascade` | supprime aussi les lignes qui lui appartiennent (et ce qui leur appartient, selon leurs propres règles) |
| `:set_null` | les garde, avec une référence vide (pas avec `required: true` : dit quand le modèle est écrit) |
| `:ignore` | ne vérifie rien, ni ici ni quand une ligne est écrite : la référence peut nommer une ligne qui n'existe pas |

| Quand | Ce que vous recevez |
|---|---|
| une ligne est écrite avec une référence vers une ligne qui n'existe pas | `Err({status: 409 error: "..." fields: {projet_id: "ne renvoie à aucune ligne de `projets`"}})` de `db.insert`, `db.update`, `db.save`, `db.update_where` ; `409` de `resource` |
| une ligne à laquelle d'autres appartiennent est supprimée (`:restrict`) | `Err({status: 409 error: "..."})` au lieu de `true` pour `db.delete`, au lieu du nombre pour `db.delete_where` ; `409` de `resource` ; rien n'est supprimé |

La vérification et l'écriture, ou la suppression et ce qui part avec elle, se font dans une seule transaction (un point de sauvegarde dans la vôtre) : annulées ensemble. Les règles valent entre les modèles de l'application (ceux donnés à `models`, `resource` et `admin_panel`), et pour une référence dont la table a un modèle ; les lignes écrites avant, ou par `db.sql`, ne sont pas regardées.

> Jusqu'à la version 0.2.0, un `belongs_to` ne vérifiait rien. Une application qui comptait là-dessus (des lignes qui renvoient à des lignes supprimées depuis, des parents supprimés avant leurs enfants) se charge toujours, et reçoit maintenant le `409` ci-dessus : donnez à ces références `{on_delete: :ignore}` pour garder l'ancien comportement, ou `:cascade` ou `:set_null` pour dire ce que fait une suppression.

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

**Insérer ou changer : `db.upsert`.** La ligne qui est déjà là reçoit les champs donnés (les autres gardent leurs valeurs) ; sans elle, l'enregistrement est inséré. La ligne est trouvée par l'`id` de l'enregistrement, ou par ce que nomme `on` : un champ `unique`, ou des champs uniques ensemble.

```rythme
db.upsert(pages {slug: "accueil" titre: "Bienvenue"} {on: :slug})       # Ok(enregistrement), Err({status: 422 ...})
db.upsert(adhesions {membre: ada equipe: rouge role: "chef"} {on: [:membre :equipe]})
db.upsert(pays {id: "fr" nom: "France"})                                # sur l'id (un modèle avec `{id: :text}`)
```

La vérification et l'écriture se font dans une seule transaction. Nommer dans `on` un champ qui n'est pas unique arrête la requête, en disant quoi écrire. Un `id` entier est fait par la base : `db.upsert(taches {id: 99 ...})` change la ligne 99 ou donne `Err(:not_found)` ; sans `id`, il insère.

**Des nombres ajoutés par la base : `db.increment`, `db.decrement`.** Dans les changements de `db.update` et `db.update_where`, ils ajoutent à ce que contient le champ au moment où la ligne est écrite, en une seule étape : deux requêtes qui comptent au même moment comptent toutes les deux.

```rythme
db.update_where(pages |> where(:slug "accueil") {vues: db.increment()})    # Ok(1) : une ligne, une vue de plus
db.update(comptes 7 {solde: db.decrement(50) note: "loyer"})               # Ok(enregistrement), avec le nouveau solde
```

Ils sont pour les champs `:int` et `:float` (un nombre entier pour un `:int`) ; un champ vide compte pour 0. Les règles `min` et `max` ne sont pas demandées sur le résultat, et un champ `unique` prend une valeur, pas une addition.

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

Une instruction qui lit donne ses lignes ; une instruction qui écrit donne le nombre de lignes qu'elle a ajoutées, changées ou supprimées (`db.sql("UPDATE taches SET fait = ? WHERE priorite < ?" [true 2])` vaut `Ok(3)`), et une instruction avec `RETURNING` ses lignes.

`db.to_sql(requête)` montre le SQL que Facile écrit lui-même pour une requête, sans l'exécuter : `{sql: "SELECT ... WHERE \"fait\" = ? ORDER BY \"id\" LIMIT 20" params: [false]}`, dans le SQL de la base utilisée, ou de celle que vous nommez (`db.to_sql(q :postgres)` ; `:sqlite`, `:mysql`, `:nuage`), ce qu'une base qui ne lit pas de SQL demande. Un `:matches` est montré comme la recherche de ses mots (les mots entiers sont reconnus parmi les lignes).

Les `?` sont des paramètres (Facile les écrit `$1`, `$2`... pour PostgreSQL). `db.sql` est fait pour les bases qui lisent du SQL (SQLite, PostgreSQL, MySQL, Nuage DB) ; avec les autres il donne `Err(message)`. Une liste d'un seul paramètre demande une virgule après le texte (`db.sql("SELECT * FROM taches WHERE id = ?", [id])`) : sans elle, la liste juste après le texte est lue comme un index du texte, qui en prendrait un caractère. Une liste de plusieurs paramètres n'en demande pas.

## Une autre base

Une application a une base, nommée par son URL. `db.open` en ouvre une autre à côté, pour lire une ancienne base, copier des lignes de l'une à l'autre, ou écrire un rapport ailleurs ; `db.on` exécute une fonction **là-bas** :

```rythme
ancienne = db.open("sqlite://ancienne.db")                   # n'importe quelle URL du tableau en haut de cette page
lignes = db.on(ancienne fn() = taches |> where(:fait false) |> db.all)
db.insert_all(taches lignes)                                 # ici, dans la base de l'application

archive = db.open(env("ARCHIVE_URL") {models: [taches]})     # ses tables y sont faites, ou complétées
db.on(archive fn() = db.insert_all(taches lignes))
```

Dans `db.on`, tout ce que fait `db` (requêtes, écritures, `db.transaction`, `db.sql`) est fait sur l'autre base, avec les mêmes modèles ; sa valeur est celle de la fonction. Une transaction ouverte sur la base de l'application reste ouverte et intacte pendant ce temps : les deux bases ne partagent pas de transaction. `db.open` se connecte tout de suite (une adresse fausse ou qui ne répond pas s'arrête là, et dit pourquoi), une fois par worker ; appelé là où l'application est écrite, il est vérifié quand l'application se charge.

| Option | Effet |
|---|---|
| `models: [taches users]` | fait là-bas les tables de ces modèles, et ajoute les colonnes qui leur manquent |
| `branch: "apercu-42"` | un serveur Nuage DB : cette branche, faite à partir de la base principale si elle manque (sans elle, la base principale) |
| `token: "..."` | un serveur Nuage DB : le jeton d'une autre application que celle de `NUAGE_TOKEN` |

## Une API REST en une ligne

```rythme
app("API") |> resource("/api/taches" taches)
```

| Requête | Effet |
|---|---|
| `GET /api/taches` | la liste ; `?fait=false` filtre, `?q=lait` cherche, `?order=-id` trie, `?limit=10&offset=20`, ou `?page=2&per_page=10` ; le nombre de lignes avant `limit` et `offset` est dans l'en-tête `X-Total-Count` |
| `POST /api/taches` | crée (JSON ou formulaire) : `201` et la ligne |
| `GET /api/taches/:id` | une ligne |
| `PUT /api/taches/:id` | remplace tous les champs : celui que le corps omet reprend son `default`, ou est vidé s'il n'en a pas |
| `PATCH /api/taches/:id` | change les champs donnés |
| `DELETE /api/taches/:id` | `204` |

| Quand | Statut | Corps |
|---|---|---|
| le corps n'est pas un objet JSON (ni un formulaire) | `400` | `{"error": "le corps doit être un objet JSON"}` |
| `?limit=` ou `?offset=` n'est pas un nombre entier, zéro ou plus | `400` | ``{"error": "`limit` doit être un nombre entier, zéro ou plus (reçu `abc`)"}`` |
| aucune ligne n'a cet `id` (un `id` qu'aucune ligne du modèle ne peut avoir aussi : pas un nombre, pas un UUID) | `404` | `{"error": "not found"}` |
| une valeur `unique` est déjà prise | `409` | `{"status": 409, "error": "courriel est déjà pris", "fields": {"courriel": "est déjà pris"}}` |
| les règles des champs refusent la ligne | `422` | `{"status": 422, "error": "...", "fields": {"titre": "est obligatoire"}}` |
| la méthode n'a pas d'action (`resource(app chemin modele [:list :show])`) | `405` | avec l'en-tête `Allow` |

`resource(app chemin modele [:list :show])` ne garde que certaines actions. Les middlewares de l'application s'appliquent aussi à ces routes ; pour garder une API, montez-la : `mount(app "/api" api)` avec `middleware(api mw.bearer(jeton))`.

## Un panneau d'administration en une ligne

```rythme
app("Tâches") |> admin_panel({models: [taches projets]})
```

`/admin` liste les lignes de chaque modèle, les cherche, les trie et les filtre, et les crée, les modifie et les supprime par des formulaires faits à partir des champs et vérifiés par leurs règles. Voir [Panneau d'administration](/docs/admin).

## Migrations

**Les tables se créent toutes seules** à partir des modèles. Ce que les modèles ne savent pas dire (remplir une nouvelle colonne, déplacer ou nettoyer des données, un index écrit à la main, du SQL à vous) va dans des migrations versionnées :

```rythme
app("Blog")
  |> models([articles])
  |> migrations([
    migration(1 "creer_articles" articles)
    migration(2 "premiers_articles" fn() = db.insert(articles {titre: "Bonjour"}))
    migration(3 "remplir_slug" [articles fn() = db.update_where(articles |> where(:slug None) {slug: "a-venir"})])
    migration(4 "index_titres" "CREATE INDEX articles_titre ON articles (titre)")
  ])
```

Chaque migration s'exécute **une fois**, dans l'ordre de sa version, dans une **transaction**, au démarrage du serveur et avec `facile db:migrate`. La table `facile_migrations` retient celles qui sont passées, sur n'importe quelle base. Une migration qui échoue ne garde rien de ce qu'elle a écrit et arrête le démarrage, avec sa version, son nom et ce qui n'a pas marché ; celles d'avant restent.

Au démarrage du serveur, les migrations passent d'abord, puis les tables de `models` sont créées ou complétées, puis `on_start` s'exécute. Une migration qui a besoin d'une table, ou d'une colonne qu'un modèle vient de recevoir, commence donc par ce modèle comme étape (`remplir_slug` ci-dessus) : la table du modèle est alors créée, ou reçoit les colonnes qui lui manquent, telle que le modèle est aujourd'hui.

Une étape de `migration(version nom étapes)` est :

| Étape | Effet |
|---|---|
| un texte | du SQL, exécuté comme `db.sql` l'exécute (une instruction par texte) |
| un modèle | sa table est créée, ou reçoit les colonnes qui lui manquent |
| une fonction | appelée sans argument ; elle utilise `db` et échoue en renvoyant `Err(...)` (ou en s'arrêtant sur une erreur) |
| un enregistrement | une étape par base : `{sqlite: "..." postgres: "..." default: fn() = ...}` |
| une liste | plusieurs étapes, dans l'ordre |

Un enregistrement nomme les bases comme `health` (`memory`, `sqlite`, `postgres`, `mysql`, `redis`, `mongodb`, `nuage`) ; la base utilisée prend son étape, ou celle de `default`, et n'a rien à faire quand il n'y a ni l'une ni l'autre. Du SQL dans un simple texte vaut pour les bases qui le lisent : sur `memory://`, Redis ou MongoDB il échoue, écrivez donc ces étapes en fonctions ou en enregistrements.

```rythme
migration(5 "pas_de_vues_vides" {
  postgres: "UPDATE articles SET vues = 0 WHERE vues IS NULL"
  mysql: "UPDATE articles SET vues = 0 WHERE vues IS NULL"
  default: fn() = db.update_where(articles |> where(:vues None) {vues: 0})
})
```

Les migrations passent aussi sur une base neuve et vide, où une étape de modèle crée la table telle que le modèle est aujourd'hui : écrivez celles qui changent des données de façon qu'elles n'y aient rien à faire. MySQL garde aussitôt une instruction qui change une table (`CREATE`, `ALTER`), quelle que soit la transaction : c'est sa règle, pas celle de Facile.

**Une migration par fichier** : `migrations(app "migrations")` lit chaque fichier `.ry` du dossier `migrations`, dans l'ordre de leurs noms ; chaque fichier se termine par sa `migration(...)`. Ajouter une migration, c'est ajouter un fichier :

```rythme
# migrations/0004_index_titres.ry
migration(4 "index_titres" "CREATE INDEX articles_titre ON articles (titre)")
```

Un fichier qui a besoin d'un modèle utilise le fichier qui le définit (`use "../modeles.ry" as modeles`, puis `modeles.articles`). Deux migrations de même version sont refusées au chargement de l'application, et `facile check` le dit. Chaque fichier a ses propres noms de premier niveau, comme un fichier amené par `use ... as` : deux migrations peuvent définir chacune `fn up()` ou `fn slug()`, et chacune exécute la sienne. Un fichier voit aussi les noms de premier niveau d'`app.ry` (pas les fichiers qu'`app.ry` utilise), il ne peut donc pas redéfinir l'un d'eux : `facile check` dit lequel.

`facile make:migration index_titres` écrit le fichier suivant du dossier, avec sa version, et ajoute `migrations("migrations")` à l'application (voir [Générateurs](/docs/generators#migrations)).

```sh
facile db:status       # chaque migration : passée (et quand) ou en attente
facile db:migrate      # exécute celles qui ne sont pas encore passées
```

## Données de départ

`seed(app fonction)` donne à l'application ses premières lignes. Les fonctions s'exécutent avec `facile db:seed`, dans l'ordre où elles ont été données, et **jamais au démarrage du serveur** (ça, c'est `on_start`) :

```rythme
fn exemples()
  db.insert(articles {titre: "Bonjour" slug: "bonjour"})?
  db.insert(articles {titre: "Deuxième article" slug: "deuxieme"})?
  Ok("deux articles")
end

app("Blog") |> models([articles]) |> seed(exemples)
```

```sh
facile db:seed         # les migrations et les tables d'abord, puis les données de départ
```

Une fonction qui renvoie `Err(...)` arrête la commande, avec ce qu'elle a dit. Lancée deux fois, elle écrit deux fois : vérifiez d'abord (`db.count(articles) == 0`) dans celle qui ne le doit pas.

## Le stockage clé-valeur

À côté de ses tables, une application a un **stockage clé-valeur** : un cache, des compteurs, des verrous, des choses qui expirent. Rien à déclarer :

```rythme
fn tableau_de_bord(req)
  # Un cache en un appel : lu, ou calculé et gardé cinq minutes.
  total = kv.remember("commandes:total" 300 fn() = db.count(commandes))
  # Un compteur avec sa fenêtre : une limite de débit en une étape.
  ip = req.ip()
  visites = kv.incr("visites:{ip}" 1 {ttl: 60})
  # Un worker à la fois : un verrou qui se libère seul après 30 secondes.
  if kv.set("verrou:rapport" "moi" {if_absent: true ttl: 30}) then do
    # ... le travail ...
    kv.delete("verrou:rapport")
  end else ()
  "{total} commandes, {visites} requêtes de votre part cette minute"
end
```

| Appel | Effet |
|---|---|
| `kv.get(clé)` | `Some(valeur)`, ou `None` s'il n'y en a pas ou qu'elle a expiré |
| `kv.set(clé valeur options)` | garde une valeur ; `true` quand elle a été écrite. Options : `{ttl: 60}` (en secondes ; `0.5` vaut une demi-seconde), `{if_absent: true}`, `{if_present: true}`, `{keep_ttl: true}` |
| `kv.delete(clé)`, `kv.exists(clé)` | `true` si la clé existait, si elle existe |
| `kv.incr(clé by options)` | ajoute 1 (ou `by`) et donne la nouvelle valeur, en une étape ; `{ttl: 60}` est l'expiration d'un compteur que cet appel crée |
| `kv.expire(clé secondes)`, `kv.persist(clé)` | pose, retire l'expiration ; `true` si la clé existe |
| `kv.ttl(clé)` | `Some(secondes)` restantes, `None` sans expiration (ou sans la clé) |
| `kv.keys(préfixe)` | les clés qui commencent par le préfixe (toutes, sans préfixe), triées |
| `kv.clear()` | supprime toutes les clés ; combien il y en avait |
| `kv.remember(clé secondes fonction)` | la valeur gardée sous la clé, ou le résultat de la fonction, gardé ensuite ce temps-là (`None` : pour de bon) |

Une valeur est un texte, un nombre, un booléen, une liste ou un enregistrement : elle est gardée en JSON et revient telle qu'elle a été écrite. Une clé est un texte de 1 à 512 octets. `kv.incr` et `kv.set` avec `if_absent` se décident en une étape même quand plusieurs workers, ou plusieurs serveurs, demandent en même temps : un seul obtient le verrou, aucun compte n'est perdu. Une réponse qui a lu ou écrit le stockage n'est jamais gardée par le cache des réponses pures.

Où vivent les clés dépend de la base :

| Base | Stockage | Partagé par | Un redémarrage |
|---|---|---|---|
| un serveur Nuage DB | le stockage de l'application sur le serveur | toutes les instances de l'application | le vide, sauf si le serveur le garde dans sa base (`NUAGE_KV_STORAGE=database`) |
| Redis | Redis lui-même, sous `facile:kv:` (le `?prefix=` de l'adresse) | toutes les instances | garde ce que Redis garde |
| `memory://`, `memory://fichier` | la mémoire du serveur | ses workers | le vide |
| SQLite, PostgreSQL, MySQL, MongoDB, Nuage DB dans un dossier | une table, `facile_kv`, créée au premier appel | tout ce qui partage la base | le garde |

Dans une table, le stockage fait partie de la base : une clé écrite dans un `db.transaction` annulé est annulée avec lui, et les clés expirées sont retirées de temps en temps par les écritures. Les requêtes qui écrivent la même clé au même moment y passent chacune à leur tour, en réessayant l'une après l'autre : c'est bien pour des verrous, des caches et les compteurs d'un visiteur ; un compteur que tout le site incrémente à chaque requête est mieux gardé dans Redis ou sur un serveur Nuage DB. Les autres stockages sont à part des transactions. Depuis Rust, le même stockage est `facile::kv` (`get`, `set_with`, `set_if_absent`, `incr`, `expire`, `ttl`, `keys`...).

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
| `nuage(app "data")` et `NUAGE_URL` | rien à installer pour développer, un serveur Nuage DB avec sauvegardes, branches et console en production ([Nuage DB](/docs/nuage)) |

Tout ce que décrit cette page fonctionne sur chacune : modèles, colonnes ajoutées, validation, `unique`, relations, agrégats, pages, transactions avec points de sauvegarde, `resource`, migrations, données de départ, stockage clé-valeur. `db.sql` demande une base qui lit du SQL.

### La base en mémoire gardée dans un fichier

`DATABASE_URL=memory://data/app.facile` garde tout en mémoire, partagé par les workers comme `memory://`, et écrit aussi chaque changement dans le fichier, relu quand le serveur redémarre. Le chemin part du dossier de l'application ; le fichier et son dossier sont créés s'ils manquent.

Le fichier est du texte, un changement par ligne, chacun avec une somme de contrôle. Un changement est ajouté à la fin, en une écriture, quand il est gardé (à la fin de sa transaction) : il survit à un plantage du serveur. Une ligne coupée par un plantage se reconnaît à sa somme et est écartée au démarrage suivant (une copie du fichier est gardée à côté, avec `.damaged`). De temps en temps, et à chaque démarrage, le fichier est réécrit en entier, plus court : dans un fichier voisin, qui prend ensuite sa place d'un coup, si bien que le fichier n'est jamais à moitié écrit.

Il lui faut un disque qui reste (pas celui de Heroku), et un seul processus serveur : deux processus ne doivent pas ouvrir le même fichier.

**Chiffré.** Avec `MEMORY_ENCRYPTION_KEY`, le fichier est chiffré : rien des tables ne s'y lit, et il ne s'ouvre pas sans sa clé.

```sh
MEMORY_ENCRYPTION_KEY=$(openssl rand -hex 32) DATABASE_URL=memory://data/app.facile facile serve
```

La variable contient une clé (64 chiffres hexadécimaux, ou le Base64 de 32 octets) ou une phrase secrète de 12 caractères ou plus, comme `NUAGE_ENCRYPTION_KEY`, et les primitives sont celles avec lesquelles Nuage DB chiffre son journal : AES-256-GCM pour chaque changement, sous des clés dérivées par HKDF-SHA256 (Argon2id pour une phrase secrète), nouvelles chaque fois que le fichier est réécrit en entier. Un fichier qui n'était pas chiffré l'est à partir du démarrage suivant avec la variable. Sans la variable, ou avec une autre clé, l'application ne démarre pas et dit pourquoi ; rien n'est lu, rien n'est écrit. Gardez la clé : sans elle le fichier est illisible.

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

