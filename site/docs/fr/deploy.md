# Déployer

`facile serve` est le serveur de production : il lit `PORT`, lance un worker par cœur (`WEB_CONCURRENCY` pour en choisir le nombre), lit `DATABASE_URL`, et s'arrête proprement sur `SIGTERM`. Le port est `--port`, sinon `PORT`, sinon `settings(app {port: ...})`, sinon 3000.

```sh
facile serve mon-app --port 8080 --workers 4
```

## Docker

`facile new` écrit un `Dockerfile` en deux étapes : la compilation de `facile`, puis une image légère qui ne contient que le binaire et l'application.

```sh
docker build -t mon-app .
docker run -p 3000:3000 -e DATABASE_URL=sqlite:///data/app.db mon-app
```

## Heroku

L'application créée contient `heroku.yml` et `app.json` :

```sh
heroku create mon-app --stack container
heroku addons:create heroku-postgresql:essential-0
git push heroku main
```

Heroku donne `PORT` et `DATABASE_URL` ; Facile se connecte à PostgreSQL en TLS et crée les tables au démarrage. Derrière le routeur de Heroku, `req.ip()` et la limite de débit lisent l'adresse que le routeur ajoute à `X-Forwarded-For` (Facile voit `DYNO` : rien à régler), et `mw.https()` redirige vers HTTPS.

Derrière un autre proxy (Render, Fly.io, Cloudflare, Nginx), dites où est l'adresse du visiteur : `settings(app {client_ip: :forwarded})`, `:fly`, `:cloudflare` (voir [Sécurité](/docs/security)). Sans cela, tous les visiteurs ont l'adresse du proxy et partagent une seule limite de débit.

Avec le buildpack Rust (`emk/rust`) plutôt que le stack container, le dépôt de Facile montre le montage pour son propre site : `RustConfig` saute la construction par défaut et lance `heroku-build.sh`, qui construit la commande `facile` dans `bin/`, et le `Procfile` sert l'application :

```sh
heroku buildpacks:set emk/rust
heroku stack:set heroku-24
```

```text
web: exec bin/facile serve site
```

## Bilan de santé et métriques

`health(app)` donne aux répartiteurs de charge et aux plateformes de conteneurs un `GET /health` à interroger (`200`, ou `503` quand la base ne répond pas), et `metrics(app)` un `GET /metrics` pour Prometheus. Derrière un proxy comme le routeur de Heroku, les métriques demandent `METRICS_TOKEN` : voir [Exploitation](/docs/operations).

## Variables d'environnement

| Variable | Effet |
|---|---|
| `PORT` | le port (après `--port` ; avant `settings(app {port: ...})`, puis 3000) |
| `WEB_CONCURRENCY` | le nombre de workers (un par cœur par défaut) |
| `DATABASE_URL` | la base : `memory://`, `sqlite://...`, `postgres://...` |
| `FACILE_ENV` | `development` pour les erreurs détaillées avec `facile serve` |
| `DYNO` | posée par Heroku : l'adresse du client est alors lue auprès de son routeur |
| `METRICS_TOKEN` | avec `metrics(app)` : le jeton qui lit `/metrics` (`Authorization: Bearer ...`) |
| `SITE_URL` | lu par votre application avec `env("SITE_URL")` |

Un fichier `.env` à côté de `app.ry` donne ces variables pendant le développement (des lignes `CLE=valeur`) ; une variable que l'environnement a déjà l'emporte sur le fichier (voir [Routes](/docs/routes)).

## Vérifier avant d'envoyer

```sh
facile check mon-app      # toute l'application, sans la lancer
facile routes mon-app     # la liste des routes
```
