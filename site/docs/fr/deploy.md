# Déployer

`facile serve` est le serveur de production : il lit `PORT`, lance un worker par cœur (`WEB_CONCURRENCY` pour en choisir le nombre), lit `DATABASE_URL` (ou `NUAGE_URL`), parle HTTPS, HTTP/2 et HTTP/3 lui-même quand on lui donne un certificat ([HTTPS sans proxy](#https-sans-proxy)), et s'arrête proprement sur `SIGTERM` : il finit ce qu'il écrit en 10 s au plus, et un handler qui tourne encore alors ne le retient pas. Sa ligne de démarrage se termine par la base sur laquelle il tourne. Le port est `--port`, sinon `PORT`, sinon `settings(app {port: ...})`, sinon 3000.

```sh
facile serve mon-app --port 8080 --workers 4
```

## Docker

`facile new` écrit un `Dockerfile` pour une image légère : l'installeur de Rythme, puis `rythme install facile`, y posent les programmes prêts à l'emploi (sans Rust), avec l'application, lancée par un utilisateur qui n'est pas root (`app`, uid 10001), à qui appartient `/app/data` et qui ne peut écrire nulle part ailleurs. [HTTP/3](#http-3) et [MongoDB](#bases-de-donnees) demandent Facile compilé depuis sa source, dans une étape de compilation (plus bas).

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

### Depuis GitHub, même depuis un téléphone

Une nouvelle application contient aussi deux workflows GitHub, qui la mettent en ligne sans la CLI de Heroku ni ordinateur : chaque étape ci-dessous se fait dans le navigateur d'un téléphone.

| Fichier | Nom dans l'onglet Actions | Tourne | Fait |
|---|---|---|---|
| `.github/workflows/ci.yml` | **CI** | à chaque envoi et pull request, et à la main | `facile check .` et `facile test .` ; quand ils passent, fusionne la branche dans la branche par défaut (`main`) et lance le déploiement |
| `.github/workflows/heroku.yml` | **Deploy to Heroku** | après chaque fusion, à un envoi sur la branche par défaut, à la main | envoie le code à Heroku, qui construit l'image de `heroku.yml`, et écrit l'adresse de l'application dans le résumé du run |

**La fusion.** Seulement pour les envois, sur toute branche sauf celle par défaut, et jamais pour une branche dont le nom commence par `wip/` (`wip/nouveau-design` : testée, jamais fusionnée, pour le travail en cours). Une branche partie de la branche par défaut la fait avancer ; une que la branche par défaut a laissée derrière est fusionnée par un commit `Merge branch '...' into main (auto-merge)`. Une branche déjà dedans ne change rien ; les fusions s'attendent l'une l'autre. Un conflit fait échouer le job et laisse la branche par défaut telle quelle : ramenez-la dans votre branche, corrigez, envoyez à nouveau. Le job lance ensuite le déploiement lui-même, puisqu'un envoi fait par un workflow ne lance aucun autre workflow.

**Régler le déploiement**, une fois, sur github.com (l'application GitHub ne montre pas ces réglages) : le dépôt, **Settings → Secrets and variables → Actions**.

| Nom | Sorte | Valeur |
|---|---|---|
| `HEROKU_API_KEY` | secret | la clé d'API de votre compte Heroku : dashboard.heroku.com, **Account settings → API Key → Reveal** (ou un jeton à part : **Applications → Create authorization**) |
| `HEROKU_APP_NAME` | variable | le nom de l'application Heroku ; le workflow la crée (stack container, un `APP_KEY` fait pour elle, `FACILE_ENV=production`) quand elle n'existe pas |
| `HEROKU_REGION` | variable, facultative | `us` (par défaut) ou `eu`, lue quand l'application est créée |

Sans le secret et la variable, le déploiement est sauté avec une note, et le run reste vert.

**Déployer depuis un téléphone**, ensuite : modifiez un fichier sur github.com (le crayon), choisissez **Create a new branch for this commit**, confirmez. **CI** le vérifie et le teste ; vert, il fusionne la branche et lance **Deploy to Heroku** ; quelques minutes plus tard (la première construction compile `facile`, ce qui prend un moment), la nouvelle version est en ligne. **Pour redéployer à la main** (après avoir changé une variable de configuration, par exemple) : **Actions → Deploy to Heroku → Run workflow**, sur la branche par défaut. Heroku ne publie qu'une construction réussie : quand une échoue, la version d'avant reste en ligne, et le journal du run dit pourquoi.

L'application que crée ce workflow n'a pas de module de base de données : ajoutez **Heroku Postgres** dans son onglet **Resources** (Heroku donne alors `DATABASE_URL`), ou donnez `NUAGE_URL` et `NUAGE_TOKEN` dans ses **Settings → Config Vars**, avant d'y garder des données : le disque de Heroku est vidé à chaque démarrage.

### Avec le buildpack Rust

Avec le buildpack Rust (`emk/rust`) plutôt que le stack container, le dépôt de Facile montre le montage pour son propre site : `RustConfig` saute la construction par défaut et lance `heroku-build.sh`, qui construit la commande `facile` dans `bin/`, et le `Procfile` sert l'application :

```sh
heroku buildpacks:set emk/rust
heroku stack:set heroku-24
```

```text
web: exec bin/facile serve site
```

## HTTPS sans proxy

Sur Heroku et derrière la plupart des proxys et des CDN, HTTPS est géré devant l'application, qui continue de parler HTTP en clair : rien à faire. Sur votre propre machine, le serveur parle HTTPS lui-même. Donnez-lui un certificat et sa clé privée, deux fichiers PEM :

```rythme
app("Boutique")
  |> on_get("/" accueil)
  |> settings({
    port: 443
    tls: {cert: "/etc/facile/fullchain.pem" key: "/etc/facile/privkey.pem" redirect: 80}
  })
```

ou laissez l'application telle quelle et nommez les deux fichiers dans l'environnement, qui l'emporte sur les réglages :

```sh
TLS_CERT=/etc/facile/fullchain.pem TLS_KEY=/etc/facile/privkey.pem facile serve mon-app --port 443
```

```text
Facile · Boutique · https://localhost:443 · HTTP/2 · 4 workers · production · sqlite
```

Les routes, les middlewares, les handlers, le cache des réponses pures, la compression et les métriques ne changent pas. Ce qui change :

- Chaque connexion sur le port commence par une poignée de main TLS (TLS 1.2 et 1.3, avec [rustls](https://github.com/rustls/rustls) : pas d'OpenSSL à installer), qu'un client a 10 secondes pour finir. Le port ne parle que TLS : une requête `http://` en clair n'y reçoit pas de réponse. `{redirect: 80}` ouvre un second port pour elles.
- HTTP/1.1, WebSocket (`wss://`) et HTTP/2 sont servis sur le même port. Chaque client prend celui qu'il parle : les navigateurs prennent HTTP/2.
- Les cookies sont `Secure`, en développement aussi. `mw.https()` et le bouclier strict laissent passer une requête arrivée par le HTTPS du serveur, quoi que disent ses en-têtes ; HSTS est envoyé en production, comme avant.

| Dans `tls` | Ce que ça fait |
|---|---|
| `cert` | le fichier PEM du certificat, suivi des certificats qui l'ont signé (le `fullchain.pem` de Let's Encrypt) |
| `key` | le fichier PEM de sa clé privée (`privkey.pem`) : RSA, ECDSA P-256 ou P-384, ou Ed25519 |
| `http2` | `false` pour ne parler que HTTP/1.1 (HTTP/2 est proposé quand il n'est pas donné) |
| `http3` | `true` pour servir aussi [HTTP/3](#http-3), sur le port UDP du même numéro (un `facile` compilé avec `--features http3`) |
| `redirect` | un port qui répond au HTTP en clair en renvoyant vers la même adresse en HTTPS (`308`) : `80` |
| `challenges` | avec `redirect` : un dossier dont ce port sert les fichiers de `.well-known/acme-challenge/`, pour l'outil qui obtient vos certificats |

Les chemins sont lus depuis le dossier de l'application. `TLS_CERT` et `TLS_KEY` remplacent `cert` et `key` ; les autres réglages restent.

### Les certificats

Un certificat inutilisable arrête le serveur avant qu'il n'écoute, et dit quoi donner :

```text
facile: la clé privée `/etc/facile/privkey.pem` n'est pas celle du certificat `/etc/facile/fullchain.pem` : donnez les deux fichiers faits ensemble, le certificat en premier dans son fichier
```

**Let's Encrypt.** [certbot](https://certbot.eff.org) obtient des certificats gratuits. Le serveur tient le port 80 pour la redirection : laissez certbot écrire son défi dans un dossier, que le port en clair sert.

```rythme
settings(app {port: 443 tls: {cert: "/etc/facile/fullchain.pem" key: "/etc/facile/privkey.pem" redirect: 80 challenges: "/var/www/acme"}})
```

```sh
sudo certbot certonly --webroot -w /var/www/acme -d example.com -d www.example.com
```

Pour le tout premier certificat, démarrez le serveur sur le port 80 sans `tls`, avec `assets(app "/.well-known/acme-challenge" "/var/www/acme/.well-known/acme-challenge")`, ou utilisez le `--standalone` de certbot avant de démarrer le serveur.

**Les renouvellements.** Let's Encrypt renouvelle un certificat tous les deux mois environ. Les fichiers sont lus au démarrage du serveur, et relus quand il reçoit `SIGHUP`, sans fermer une connexion : les connexions qui commencent ensuite voient le nouveau certificat. Des fichiers inutilisables laissent en service celui qui l'est, et disent pourquoi.

```sh
certbot renew --deploy-hook "cp -L /etc/letsencrypt/live/example.com/*.pem /etc/facile/ && chown app /etc/facile/*.pem && pkill -HUP -x facile"
```

Les clés de Let's Encrypt ne sont lisibles que par root : le crochet ci-dessus les copie là où l'utilisateur du service peut les lire.

**Les ports sous 1024** demandent un droit : servez dans un conteneur (`docker run -p 443:8443 -p 80:8080 ...`), donnez-le au programme (`sudo setcap cap_net_bind_service=+ep $(which facile)`), ou laissez systemd le faire (`AmbientCapabilities=CAP_NET_BIND_SERVICE`).

**En développement**, [mkcert](https://github.com/FiloSottile/mkcert) fabrique un certificat que votre machine reconnaît (`mkcert localhost` écrit `localhost.pem` et `localhost-key.pem`), et `openssl` un certificat dont les navigateurs avertissent :

```sh
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -days 365 \
  -keyout mon-app/key.pem -out mon-app/cert.pem -subj /CN=localhost -addext subjectAltName=DNS:localhost
TLS_CERT=cert.pem TLS_KEY=key.pem facile dev mon-app
```

### HTTP/2

Un client qui propose HTTP/2 pendant la poignée de main TLS (ALPN `h2`) l'obtient ; les autres restent en HTTP/1.1, sur le même port. HTTP/2 n'est parlé que sur TLS, comme le font les navigateurs. Beaucoup de requêtes voyagent alors en même temps sur une connexion, chacune sur son flux, avec leurs en-têtes compressés (HPACK) : les champs qui se répètent d'une réponse à l'autre, les en-têtes de sécurité du bouclier en premier, coûtent un octet chacun après la première réponse.

Un handler voit la même requête qu'en HTTP/1.1 : `req.header("host")` est l'adresse que le client a demandée, et les cookies qu'un navigateur envoie en plusieurs champs font un seul en-tête `cookie`. Pour voir quel protocole un client a obtenu : `curl -sI --http2 https://example.com | head -1`.

Ce qui protège le serveur, sans rien régler :

| Limite | Valeur |
|---|---|
| Flux ouverts en même temps sur une connexion | 100 ; les suivants sont refusés (`REFUSED_STREAM` : le client les renvoie) |
| Champs d'en-tête d'une requête | 16 Kio, 100 champs : `431` au-delà |
| Corps d'une requête | `body_limit` (8 Mio) : `413` au-delà. Les corps qui arrivent sur une connexion partagent un budget de `body_limit` + 1 Mio (contrôle de flux) : un client ne peut pas faire garder au serveur cent gros corps à la fois |
| Réponses qu'un client ne lit pas | passé 4 Mio en attente sur une connexion, ses requêtes suivantes attendent à leur tour |
| Une requête qui n'arrive pas en entier | abandonnée après 30 secondes (son flux seul est réinitialisé) |
| Requêtes ouvertes et abandonnées aussitôt (« rapid reset »), rafales de `PING`, de `SETTINGS`, de trames vides ou `CONTINUATION` | comptées : passé un seuil dont aucun navigateur n'approche (200 abandons en 10 secondes), le client reçoit `ENHANCE_YOUR_CALM` et la connexion se termine |
| Une connexion sans requête | fermée après 75 secondes, avec un `GOAWAY` |

Quand le serveur s'arrête (`SIGTERM`), chaque client HTTP/2 apprend quelles requêtes ont été traitées (`GOAWAY` : il peut renvoyer les autres ailleurs), les réponses en cours sont terminées, en 10 secondes au plus, et TLS dit au revoir.

Les routes **WebSocket** fonctionnent telles quelles sur le HTTPS du serveur (`wss://`). Un WebSocket s'ouvre en HTTP/1.1 : un navigateur qui parle HTTP/2 avec le serveur ouvre de lui-même une seconde connexion pour lui. (WebSocket dans HTTP/2, RFC 8441, n'est pas proposé ; ni le « server push », que les navigateurs ont retiré, ni HTTP/2 sans TLS.)

### HTTP/3

Un `facile` compilé avec HTTP/3 le sert aussi, sur QUIC, sur le port UDP du même numéro que son port HTTPS. HTTP/3 n'est compilé que sur demande, comme MongoDB : ajoutez `--features http3` à la ligne `cargo install` (ou `cargo build`).

```sh
cargo install --git https://github.com/maxlestage/Facile facile --locked --features http3
```

Dites-le ensuite dans les réglages :

```rythme
settings(app {port: 443 tls: {cert: "/etc/facile/fullchain.pem" key: "/etc/facile/privkey.pem" http3: true redirect: 80}})
```

```text
Facile · Boutique · https://localhost:443 · HTTP/2 · HTTP/3 · 4 workers · production · sqlite
```

- **Les navigateurs le trouvent seuls.** Un navigateur arrive d'abord par TCP, en HTTP/2 ; chaque réponse lui dit que HTTP/3 est parlé sur le même port (`Alt-Svc: h3=":443"; ma=86400`), et il l'utilise à partir de sa connexion suivante. Ouvrez aussi le port UDP : dans le pare-feu, et avec Docker (`-p 443:443/tcp -p 443:443/udp`). Là où UDP ne passe pas, les navigateurs restent en HTTP/2 sans rien dire.
- **La même application.** Les requêtes, les routes, les middlewares, le cache des réponses pures, la compression et les métriques ne changent pas, ni le certificat et son renouvellement (`SIGHUP`). `TLS_CERT` et `TLS_KEY` nomment les fichiers ; `http3: true` se dit dans les réglages.
- **Les mêmes limites qu'en HTTP/2** : 100 flux à la fois, 16 Kio de champs d'en-tête (`431`), des corps dans `body_limit` (`413`) et dans un budget par connexion, une requête qui n'arrive pas en 30 secondes abandonnée seule, les requêtes abandonnées ou refusées comptées (passé 200 en 10 secondes la connexion se termine, `H3_EXCESSIVE_LOAD`), une connexion silencieuse fermée après 75 secondes. Passé 2 048 connexions sur un worker, un nouveau client doit d'abord montrer que son adresse est la sienne (un « retry » de QUIC), pour que des adresses falsifiées ne coûtent rien au serveur. Aucune requête n'est prise avant la fin de la poignée de main (pas de 0-RTT : une telle requête pourrait être rejouée).
- **Un socket UDP par worker.** Le système donne tous les datagrammes d'une adresse de client au même worker. Un client dont l'adresse change (un téléphone qui quitte le Wi-Fi) n'est pas suivi : il se reconnecte, comme il le ferait en TCP.
- **WebSocket** reste sur TCP (`wss://`), comme avec HTTP/2 : les navigateurs le font d'eux-mêmes.

**Avec Docker**, le programme prêt à l'emploi n'a pas HTTP/3 : compilez Facile depuis sa source dans une première étape, avec la fonctionnalité, et ouvrez le port UDP à côté du port TCP :

```dockerfile
FROM rust:1-bookworm AS build
RUN rustup target add wasm32-unknown-unknown
RUN cargo install --git https://github.com/maxlestage/Facile facile --locked --features http3

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/*
COPY --from=build /usr/local/cargo/bin/facile /usr/local/bin/facile
WORKDIR /app
COPY . .
ENV PORT=443
EXPOSE 443/tcp 443/udp 80/tcp
CMD ["facile", "serve", "."]
```

```sh
docker build -t mon-app .
docker run -p 443:443/tcp -p 443:443/udp -p 80:80 -v /etc/facile:/etc/facile:ro -v mon-app-data:/app/data mon-app
```

Le certificat reste sur la machine, monté en lecture seule ; `--features "http3 mongodb"` compile les deux.

QUIC lui-même (le chiffrement, les pertes, la congestion) est celui de [quinn-proto](https://github.com/quinn-rs/quinn), le protocole de quinn en machine à états : la boucle d'événements du worker lui donne les datagrammes et l'heure, sans thread ni runtime à lui. HTTP/3 et sa compression d'en-têtes (QPACK, utilisé sans sa table dynamique : un bloc d'en-têtes n'attend jamais un autre flux) sont écrits pour le moteur.

Un `facile` compilé sans lui s'arrête au démarrage quand `http3: true` est demandé, et dit comment l'obtenir. Pour voir HTTP/3 à l'œuvre : la colonne Protocole des outils réseau du navigateur montre `h3` après la première page, ou `curl --http3 -sI https://example.com` avec un curl qui le parle. Le serveur écoute en IPv4 : un essai sur votre propre machine se fait sur `https://127.0.0.1`.

### HTTPS dans le serveur, ou un proxy ?

Les deux sont solides. Le HTTPS du serveur, c'est un seul programme à faire tourner et rien entre le client et l'application ; `req.ip()` est l'adresse du client sans aucun réglage. Un proxy ou un CDN (Caddy, Nginx, Cloudflare, un répartiteur de charge) est le meilleur choix quand plusieurs applications partagent le port 443 de la machine, quand les certificats doivent se renouveler sans crochet, ou quand vous voulez son cache et sa protection contre les afflux de trafic. Derrière lui, ne donnez pas `tls` et dites où lire l'adresse du client (`client_ip`, voir [Sécurité](/docs/security)).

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

`facile` contient SQLite, PostgreSQL, MySQL/MariaDB, Redis et Nuage DB. MongoDB s'ajoute à la compilation, parce que son pilote est gros : compilez Facile depuis sa source avec `--features mongodb`, dans une étape de compilation du `Dockerfile` comme pour HTTP/3 plus haut. Une URL `mongodb://` donnée à un `facile` compilé sans lui arrête le serveur au démarrage, avec la commande pour l'installer.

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
| `MEMORY_ENCRYPTION_KEY` | chiffre le fichier de `memory://fichier` (voir [ORM](/docs/orm#la-base-en-memoire-gardee-dans-un-fichier)) |
| `NUAGE_ADMIN_TOKEN` | lu par `facile nuage create` et `facile nuage list` seulement, depuis votre terminal : le jeton de gestion du serveur |
| `TLS_CERT`, `TLS_KEY` | deux fichiers PEM, le certificat et sa clé privée : le serveur parle HTTPS et HTTP/2 lui-même (voir [HTTPS sans proxy](#https-sans-proxy) ; HTTP/3 avec `{tls: {http3: true}}`). L'emportent sur `settings(app {tls: ...})` |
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
