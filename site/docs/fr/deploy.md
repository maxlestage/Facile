# Déployer

`facile serve` est le serveur de production : il lit `PORT`, lance un worker par cœur (`WEB_CONCURRENCY` pour en choisir le nombre), lit `DATABASE_URL` (ou `NUAGE_URL`), et s'arrête proprement sur `SIGTERM`. Sa ligne de démarrage se termine par la base sur laquelle il tourne. Le port est `--port`, sinon `PORT`, sinon `settings(app {port: ...})`, sinon 3000.

```sh
facile serve mon-app --port 8080 --workers 4
```

## Docker

`facile new` écrit un `Dockerfile` en deux étapes : la compilation de `facile`, puis une image légère qui ne contient que le binaire et l'application.

```sh
docker build -t mon-app .
docker run -p 3000:3000 -v mon-app-data:/app/data mon-app
```

Une nouvelle application garde ses données avec [Nuage DB](/docs/nuage) dans le dossier `data/` (`/app/data` dans l'image) : montez-le comme un volume, comme ci-dessus, ou nommez une autre base (`-e NUAGE_URL=... -e NUAGE_TOKEN=...`, `-e DATABASE_URL=sqlite:///data/app.db`). `.dockerignore` tient votre propre `data/` et `.env` hors de l'image.

## Heroku

L'application créée contient `heroku.yml` et `app.json` :

```sh
heroku create mon-app --stack container
heroku addons:create heroku-postgresql:essential-0
heroku config:set APP_KEY="$(openssl rand -base64 48)"    # pour les sessions et les comptes
git push heroku main
```

Heroku donne `PORT` et `DATABASE_URL` ; Facile se connecte à PostgreSQL en TLS et crée les tables au démarrage (`DATABASE_URL` l'emporte sur le dossier de `nuage("data")`, que le disque de Heroku ne garderait pas ; avec `NUAGE_URL` et `NUAGE_TOKEN`, l'application tourne à la place sur votre serveur Nuage DB). Avec un autre module, donnez son URL à `DATABASE_URL` : `heroku config:set DATABASE_URL=$(heroku config:get JAWSDB_URL)` pour MySQL (JawsDB), de même avec `REDIS_URL` pour Heroku Key-Value Store (son certificat `rediss://` est accepté tel quel sur Heroku). `APP_KEY` est la clé qui signe les sessions et les connexions (voir [Authentification](/docs/authentication)) ; un bouton Heroku ou une application de revue, qui lisent `app.json`, en reçoivent une toute faite. Derrière le routeur de Heroku, `req.ip()` et la limite de débit lisent l'adresse que le routeur ajoute à `X-Forwarded-For` (Facile voit `DYNO` : rien à régler), et `mw.https()` redirige vers HTTPS.

Derrière un autre proxy (Render, Fly.io, Cloudflare, Nginx), dites où est l'adresse du visiteur : `settings(app {client_ip: :forwarded})`, `:fly`, `:cloudflare` (voir [Sécurité](/docs/security)). Sans cela, tous les visiteurs ont l'adresse du proxy et partagent une seule limite de débit.

Les WebSockets (`on_ws`) marchent sur Heroku tels quels, en `wss://` avec l'adresse de l'application : le serveur envoie un ping aux sockets silencieux toutes les 30 secondes, sous les 55 secondes du routeur de Heroku. Derrière Nginx, le proxy doit transmettre le changement de protocole et l'en-tête `Host` (voir [WebSocket](/docs/websocket)). Les salons vivent dans la mémoire d'un serveur : avec plusieurs dynos, une diffusion atteint les sockets du dyno où elle a été faite.

Avec le buildpack Rust (`emk/rust`) plutôt que le stack container, le dépôt de Facile montre le montage pour son propre site : `RustConfig` saute la construction par défaut et lance `heroku-build.sh`, qui construit la commande `facile` dans `bin/`, et le `Procfile` sert l'application :

```sh
heroku buildpacks:set emk/rust
heroku stack:set heroku-24
```

```text
web: exec bin/facile serve site
```

## Bases de données

`DATABASE_URL` choisit la base au démarrage du serveur (`NUAGE_URL`, un serveur ou un dossier [Nuage DB](/docs/nuage), l'emporte) ; les [migrations](/docs/orm#migrations) qui ne sont pas encore passées s'exécutent alors, les tables des modèles sont créées, et les colonnes ajoutées aux modèles depuis leur sont ajoutées, avant le lancement des workers. Pour les exécuter à part (une étape de livraison), `facile db:migrate`.

| Où vous déployez | Base |
|---|---|
| une machine ou un conteneur dont le disque reste | `sqlite:///data/app.db`, `NUAGE_URL=/data/nuage` (Nuage DB dans un dossier), ou `memory:///data/app.facile` pour une petite application (montez `/data` en volume) |
| Heroku, Render, Fly.io... (le disque est vidé à chaque démarrage) | un serveur : `postgres://...`, `mysql://...`, `redis://...`, `mongodb://...`, ou un serveur Nuage DB (`NUAGE_URL=https://...` et `NUAGE_TOKEN`) |

Une base dans un fichier (`sqlite://`, `memory://fichier`, Nuage DB dans un dossier) appartient à un seul processus serveur : un conteneur, pas plusieurs.

Sur Heroku, une phase de livraison exécute les migrations avant que la nouvelle version ne reçoive les requêtes (elles s'exécutent aussi au démarrage du serveur) :

```text
release: bin/facile db:migrate site
web: exec bin/facile serve site
```

`facile` contient SQLite, PostgreSQL, MySQL/MariaDB, Redis et Nuage DB. MongoDB s'ajoute à la compilation, parce que son pilote est gros : dans le `Dockerfile` qu'écrit `facile new`, ajoutez `--features mongodb` à la ligne `cargo install` (ou `cargo build`). Une URL `mongodb://` donnée à un `facile` compilé sans lui arrête le serveur au démarrage, avec la commande pour l'installer.

## Bilan de santé et métriques

`health(app)` donne aux répartiteurs de charge et aux plateformes de conteneurs un `GET /health` à interroger (`200`, ou `503` quand la base ne répond pas), et `metrics(app)` un `GET /metrics` pour Prometheus. Derrière un proxy comme le routeur de Heroku, les métriques demandent `METRICS_TOKEN` : voir [Exploitation](/docs/operations).

## Variables d'environnement

| Variable | Effet |
|---|---|
| `PORT` | le port (après `--port` ; avant `settings(app {port: ...})`, puis 3000) |
| `WEB_CONCURRENCY` | le nombre de workers (un par cœur par défaut) |
| `DATABASE_URL` | la base : `memory://`, `memory://fichier`, `sqlite://...`, `postgres://...`, `mysql://...`, `redis://...`, `mongodb://...` (voir [ORM](/docs/orm)) |
| `NUAGE_URL` | [Nuage DB](/docs/nuage) : l'adresse d'un serveur (`https://...`), ou un dossier (`data`). L'emporte sur `DATABASE_URL` |
| `NUAGE_TOKEN` | le jeton de l'application sur le serveur Nuage DB (jamais dans l'adresse) |
| `NUAGE_BRANCH` | une branche de la base sur le serveur, créée si elle manque (aperçus) |
| `NUAGE_ENCRYPTION_KEY` | chiffre le dossier de Nuage DB (inutile avec un serveur, qui a la sienne) |
| `NUAGE_ADMIN_TOKEN` | lu par `facile nuage create` et `facile nuage list` seulement, depuis votre terminal : le jeton de gestion du serveur |
| `FACILE_ENV` | `development` pour les erreurs détaillées avec `facile serve` |
| `DYNO` | posée par Heroku : l'adresse du client est alors lue auprès de son routeur |
| `METRICS_TOKEN` | avec `metrics(app)` : le jeton qui lit `/metrics` (`Authorization: Bearer ...`) |
| `APP_KEY` | la clé qui signe les sessions et les connexions, 32 octets ou plus (`openssl rand -base64 48`) ; sans elle, une clé est tirée au hasard à chaque démarrage |
| `APP_KEY_PREVIOUS` | les clés qu'`APP_KEY` remplace, séparées par des virgules : ce qu'elles ont signé est encore lu |
| `APP_URL` | avec `auth.accounts` : l'adresse publique du site (`https://example.com`), écrite dans les liens envoyés par e-mail |
| `SITE_URL` | lu par votre application avec `env("SITE_URL")` |

Un fichier `.env` à côté de `app.ry` donne ces variables pendant le développement (des lignes `CLE=valeur`) ; une variable que l'environnement a déjà l'emporte sur le fichier (voir [Routes](/docs/routes)).

## Vérifier avant d'envoyer

```sh
facile check mon-app      # toute l'application, sans la lancer
facile test mon-app       # ses tests, en mémoire
facile routes mon-app     # la liste des routes, avec ce que fait chacune
FACILE_ENV=production facile doctor mon-app   # chez l'hébergeur : la base répond, APP_KEY est donnée...
```

Il n'y a pas d'étape de construction : `facile serve` exécute l'application depuis ses fichiers source (voir [La commande facile](/docs/cli#avant-un-deploiement)).
