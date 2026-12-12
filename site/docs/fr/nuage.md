# Nuage DB

[Nuage DB](https://github.com/maxlestage/Nuage) est une base de données écrite en Rust, par l'auteur de Facile. Une application garde ses données dans un dossier du projet pendant le développement, et sur un serveur Nuage DB en production, avec le même code :

```rythme
app("Blog")
  |> nuage("data")          # le dossier data/ en développement ; un serveur quand NUAGE_URL le dit
  |> models([articles])
```

Les modèles, les requêtes, les relations, les agrégats, les pages, les transactions, `resource`, `db.sql`, les migrations et le stockage clé-valeur y fonctionnent comme sur les autres bases (voir [ORM](/docs/orm)). Une application reçoit cette ligne de son premier modèle (`facile add model`), ou de `facile new --full` ; ses tests (`facile test`) n'ouvrent jamais le dossier : chacun tourne sur une base vide en mémoire.

## Pourquoi Nuage DB

- **Rien à installer pour développer** : le moteur est dans `facile`. Le dossier est créé au premier démarrage.
- **Elle prend soin d'elle-même** : chaque changement est écrit dans un journal et synchronisé sur le disque avant d'être confirmé, la base est rétablie au démarrage après un plantage, les pages et le journal portent des sommes de contrôle.
- **Sur le disque, sans la limite de la mémoire** : les tables et les index vivent dans un fichier, avec un cache borné ; une ligne trouvée par son id ou par un champ indexé est lue seule.
- **Un serveur pour la production**, un seul programme réglé par des variables : des sauvegardes vers un dossier ou un stockage compatible S3 (rétablies toutes seules sur un disque vide, ce qui permet Heroku), une console (`/admin`), un tableau de bord en direct (`/app`), des **branches** créées en un instant pour les aperçus, et un **stockage clé-valeur** à côté de chaque base.

## Développement et production

L'environnement décide où vont les données :

| Environnement | Base | La ligne de démarrage se termine par |
|---|---|---|
| rien | le dossier de `nuage(app "data")`, dans le dossier de l'application | `nuage, local (data)` |
| `NUAGE_URL=https://mon-nuage.example.com` et `NUAGE_TOKEN=...` | un serveur Nuage DB | `nuage (https://mon-nuage.example.com)` |
| `NUAGE_URL=autre-dossier` | ce dossier | `nuage, local (autre-dossier)` |
| `DATABASE_URL=...` sans `NUAGE_URL` | cette base : PostgreSQL, SQLite... | `postgres`, `sqlite`... |

`NUAGE_URL` l'emporte sur `DATABASE_URL`, qui l'emporte sur le dossier de `nuage(app ...)` (et sur `database(app ...)`). `NUAGE_URL` vaut aussi sans `nuage(app ...)` : n'importe quelle application tourne sur Nuage DB en la définissant. Un fichier `.env` à côté de `app.ry` peut porter `NUAGE_URL` et `NUAGE_TOKEN` (ne le versionnez jamais).

Si le serveur est injoignable ou refuse le jeton, l'application ne démarre pas, et dit pourquoi. Le jeton ne fait jamais partie de l'adresse (une adresse qui en porte un est refusée), et aucun message ne le montre.

### Le dossier

`nuage(app "data")` (ou `nuage(app)` : `data` est le dossier par défaut) garde la base dans `data/` : un fichier de pages, `nuage.db`, et son journal, `wal/`. Ajoutez `/data` à `.gitignore` (et à `.dockerignore` si vous en avez un).

C'est le moteur qu'un serveur Nuage DB fait tourner, dans le processus de votre application : les workers le partagent, chacun avec ses transactions. Le dossier appartient à **un seul processus à la fois** : `facile db:migrate` ou un second serveur sur un dossier qu'un serveur en marche tient est refusé, avec un message qui le dit. Avec Docker, montez le dossier en volume (`-v blog-data:/app/data`) ; chez un hébergeur dont le disque est vidé à chaque démarrage (Heroku), prenez un serveur.

`NUAGE_ENCRYPTION_KEY` (64 chiffres hexadécimaux, le base64 de 32 octets, ou une phrase secrète) chiffre le dossier, comme un serveur chiffre le sien. Le dossier demande la fonctionnalité `nuage` de `facile`, présente sauf si vous avez retiré les fonctionnalités par défaut ; un serveur se joint sans elle.

## Lancer un serveur sur votre machine

Le serveur est le programme `nuage` du [dépôt Nuage](https://github.com/maxlestage/Nuage) :

```sh
cargo install --locked --git https://github.com/maxlestage/Nuage nuage
NUAGE_TOKEN=jeton-dev NUAGE_ENCRYPTION_KEY=$(openssl rand -hex 32) NUAGE_ADMIN_PASSWORD=mot-de-passe-dev nuage
# nuage: listening on 0.0.0.0:8080
```

Puis, dans votre projet :

```sh
NUAGE_URL=http://localhost:8080 NUAGE_TOKEN=jeton-dev facile dev
# Facile · Blog · http://localhost:3000 · 8 workers · développement · nuage (http://localhost:8080)
```

La console est à `http://localhost:8080/admin`, le tableau de bord à `/app`. Le déploiement du serveur (Heroku, Docker, une machine à vous), ses sauvegardes et ses réglages sont dans le [dépôt Nuage](https://github.com/maxlestage/Nuage) ; gardez sa `NUAGE_ENCRYPTION_KEY`, sans laquelle ses données sont illisibles.

## Relier votre application

Chaque application a la sienne sur le serveur : une base à elle, ouverte par son propre jeton. Une commande la crée, dans le dossier du projet :

```sh
export NUAGE_URL=https://mon-nuage.example.com NUAGE_ADMIN_TOKEN=...   # le serveur, et son jeton de gestion
facile nuage create               # nommée comme le dossier ; ou : facile nuage create boutique "La boutique"
# ✓ application `mon-app` créée sur https://mon-nuage.example.com, avec sa propre base
#   .env : NUAGE_URL et NUAGE_TOKEN écrits : `facile dev` tourne dessus
#   production : définissez les deux mêmes variables chez votre hébergeur, par exemple sur Heroku :
#   heroku config:set NUAGE_URL=https://mon-nuage.example.com NUAGE_TOKEN=nuage_...
```

`NUAGE_ADMIN_TOKEN` est celui du serveur (ses réglages) : il ouvre toutes les applications du serveur, il est donc lu dans l'environnement de votre terminal seulement, jamais dans `.env`. `facile nuage create --print` affiche les deux lignes au lieu de les écrire, et `facile nuage list` liste les applications du serveur. `.env` est ajouté à `.gitignore` s'il n'y est pas.

En production, définissez les deux variables chez l'hébergeur de votre application :

| Variable | Valeur |
|---|---|
| `NUAGE_URL` | `https://mon-nuage.example.com` |
| `NUAGE_TOKEN` | le jeton donné par `facile nuage create` (ou le `NUAGE_TOKEN` du serveur, pour sa première application) |

L'application démarre, vérifie le jeton, crée les tables de ses modèles et exécute ses migrations. Chaque worker garde une connexion ouverte avec le serveur, en TLS pour une adresse `https://`. Une connexion que le serveur a fermée entre-temps est vue avant d'écrire la requête suivante, qui part alors sur une nouvelle. Quand une connexion se termine après le départ d'une requête et avant sa réponse, une requête qui ne fait que lire (un `SELECT`, un `kv.get`) est renvoyée, une fois ; une écriture n'est jamais envoyée deux fois : elle s'arrête sur une erreur qui dit que le serveur l'a peut-être appliquée, ou pas, puisque rien ne le dit.

## Des branches pour les aperçus

Une branche est une copie de la base faite en un instant, quelle que soit sa taille : elle partage toutes les pages de sa base d'origine et ne garde que ses propres changements. Définissez `NUAGE_BRANCH` à côté de `NUAGE_URL` sur une application d'aperçu (une review app de Heroku, un serveur de recette) :

```text
NUAGE_URL=https://mon-nuage.example.com
NUAGE_TOKEN=...
NUAGE_BRANCH=apercu-42
```

Au démarrage, Facile crée la branche à partir de la base principale si elle n'existe pas encore, puis exécute chaque requête dessus : l'aperçu travaille sur de vraies données et ne peut pas toucher celles de la production. Les changements faits ensuite à la base principale n'atteignent pas la branche. Le dossier n'a pas de branches.

Une branche se remet à zéro ou se supprime dans la console du serveur, ou depuis l'application :

```rythme
db.reset_branch("apercu-42")       # Ok(true) : elle contient de nouveau ce que contient sa base d'origine ; Ok(false) : pas de telle branche
db.delete_branch("apercu-42")      # Ok(true) : supprimée
```

Les deux donnent `Err(message)` sur une base qui n'a pas de branches (tout sauf un serveur Nuage DB), et l'application ne supprime ni la branche sur laquelle elle tourne, ni `main`.

**Des tests sur de vraies données.** `facile test` tourne sur une base vide en mémoire : rapide, et ce qu'il faut pour la plupart des tests. `facile test --nuage` lance chaque test sur **une branche à lui** du serveur nommé par `NUAGE_URL` (avec `NUAGE_TOKEN`) : une copie de ce que contient la base principale, faite en un instant, supprimée quand le test se termine. Ce qu'un test écrit n'atteint jamais la base principale, ni le test suivant.

```sh
NUAGE_URL=https://mon-nuage.example.com NUAGE_TOKEN=... facile test --nuage
```

## Transactions

Une instruction hors de `db.transaction` prend son tour et est sur le disque quand elle répond. Une transaction lit la base telle qu'elle était à son début, plus ce qu'elle a écrit ; à sa fin, tout ce qu'elle a écrit est gardé d'un coup, sauf si une autre transaction ou instruction a changé entre-temps une table qu'elle utilisait. C'est un conflit : rien n'est gardé et `db.transaction` relance la fonction, comme sur les autres bases (cinq fois en tout, voir [ORM](/docs/orm#transactions)). Deux requêtes ne se bloquent donc jamais l'une l'autre, et une fonction donnée à `db.transaction` peut s'exécuter plus d'une fois.

Une transaction dans une autre s'annule seule, comme un point de sauvegarde ; Nuage DB le fait en recommençant la transaction extérieure et en rejouant ses instructions précédentes, ce qui coûte leur temps une fois de plus quand (et seulement quand) une transaction intérieure échoue.

Sur un serveur, une transaction laissée 30 secondes sans instruction est abandonnée par le serveur, et une application en a 64 ouvertes au plus : gardez hors de `db.transaction` un appel lent à un autre service.

## Le stockage clé-valeur

`kv.get`, `kv.set`, `kv.incr`... (voir [ORM](/docs/orm#le-stockage-cle-valeur)) utilisent le stockage de l'application sur le serveur Nuage DB : toutes les instances de votre application le partagent, un verrou ou une limite de débit vaut donc pour toutes. Il est dans la mémoire du serveur, ou dans la base de l'application avec le réglage `NUAGE_KV_STORAGE=database` du serveur. Avec le dossier, les clés sont dans une table du dossier, `facile_kv`.

## SQL

`db.sql` fonctionne sur Nuage DB, avec des paramètres `?` :

```rythme
db.sql("SELECT statut, COUNT(*) AS n FROM taches WHERE priorite >= ? GROUP BY statut", [3])
```

Son SQL couvre ce que les applications écrivent à la main : `SELECT` avec jointures (`JOIN`, `LEFT JOIN`), `GROUP BY`, `HAVING`, sous-requêtes, `UNION`, les fonctions et agrégats usuels ; `INSERT` (avec `ON CONFLICT`, `RETURNING`), `UPDATE`, `DELETE` ; `CREATE TABLE`, `CREATE INDEX`, `ALTER TABLE ... ADD COLUMN`, `DROP TABLE`. Absents : les jointures `RIGHT` et `FULL`, `WITH`, les fonctions de fenêtrage, les vues, renommer ou supprimer une colonne (créez une nouvelle table avec `CREATE TABLE ... AS SELECT`).

Sur un serveur, dans `db.transaction`, les noms des colonnes d'un `SELECT` sont demandés à part, la première fois que chaque instruction s'exécute.

## Limites

- **Un seul écrivain à la fois** : les écritures s'appliquent l'une après l'autre, les lectures ensemble ; un serveur (ou un processus sur le dossier) par base.
- **Le dossier est pour une machine** : ni branches, ni console, ni sauvegardes vers S3 (le moteur fait ses points de contrôle et se rétablit seul). Copiez le dossier, serveur arrêté, pour le sauvegarder.
- **Les jointures, `GROUP BY` et les agrégats** autres que `COUNT(*)` lisent en mémoire les lignes qu'ils combinent, après les filtres de chaque table.

## Passer une application existante à Nuage DB

Sans `NUAGE_URL` et sans `nuage(app ...)`, rien ne change : la base vient de `DATABASE_URL`, et elle est en mémoire sans elle. Pour passer à Nuage DB, ajoutez `|> nuage("data")` à l'application, `/data` à `.gitignore`, et définissez `NUAGE_URL` et `NUAGE_TOKEN` en production. Pour copier des lignes existantes, ouvrez l'ancienne base à côté de la nouvelle dans des [données de départ](/docs/orm#donnees-de-depart), lisez là-bas et insérez ici (voir [Une autre base](/docs/orm#une-autre-base)) :

```rythme
fn copier()
  ancienne = db.open(env("OLD_DATABASE_URL"))
  db.insert_all(taches db.on(ancienne fn() = db.all(taches)))
end
```

Une ligne insérée ainsi reçoit un nouvel `id` quand les id sont des nombres que fait la base ; avec `{id: :text}` ou `{id: :uuid}`, les lignes gardent le leur.
