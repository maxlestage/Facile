<div align="center">

# Facile

**Le framework web full-stack du langage [Rythme](https://github.com/maxlestage/Rythme).**

Un serveur aussi rapide que Vitesse, des middlewares, un ORM qui parle à toutes vos bases, et un front-end en WebAssembly : le tout écrit en Rythme, du serveur au navigateur.

[English](README.md) · **Français**

</div>

---

```rythme
use client/compteur

taches = model("taches" {
  titre: field(:text {required: true max: 120})
  fait: field(:bool {default: false})
})

fn accueil(req) = page({title: "Mes tâches" lang: "fr"} [
  h1("Bonjour 👋")
  island(compteur.component {depart: 0})
])

app("Tâches")
  |> models([taches])
  |> resource("/api/taches" taches)     # GET, POST, PUT, PATCH, DELETE, validés
  |> on_get("/" accueil)
  |> middleware(mw.shield())             # WAF, CSP, CSRF, limite de débit...
```

```sh
facile dev     # http://localhost:3000
```

C'est une application complète : une page rendue par le serveur avec son SEO, une API REST
enregistrée dans une base de données et validée par les règles des champs, un composant qui vit
dans le navigateur grâce à Rythme compilé en WebAssembly, et un bouclier de sécurité devant
chaque requête.

## Pourquoi Facile

| | |
|---|---|
| ⚡ **Aussi rapide que Vitesse** | Un thread par cœur, epoll, pipelining, aucun verrou ni allocation sur le chemin d'une requête. Sur le banc d'essai de Vitesse, Facile et Vitesse sont au coude-à-coude, loin devant actix-web et axum (voir plus bas). |
| ♻️ **Le cache de la pureté** | Rythme est purement fonctionnel : une réponse qui ne lit que son chemin est gardée et redonnée en ~70 ns de CPU, sans rien configurer. Facile observe ce que lit le handler (en-têtes, base, horloge, fichiers) et ne garde que ce qui est sûr. |
| 🧅 **Middlewares** | En Rythme (`fn(req next)`), ou natifs en Rust avec `mw` : WAF, robots, en-têtes de sécurité et CSP, CSRF, CORS, limite de débit, Basic/Bearer, clés d'idempotence, gzip, identifiants, journaux. Pour toute l'application, un groupe (`mount`) ou une seule route. |
| 🗄️ **Un ORM qui gère tout** | Modèles, requêtes composables, validation, relations (`include`), agrégats, pagination, transactions (points de sauvegarde), SQL à la main, migrations automatiques et versionnées, données de départ, stockage clé-valeur (`kv`), API REST en une ligne. En mémoire (gardée dans un fichier si vous voulez), SQLite, PostgreSQL, MySQL/MariaDB, Redis, MongoDB ou Nuage DB (un dossier en développement, un serveur en production) : la base est une URL. |
| 🏝️ **Front en WebAssembly** | Les composants s'écrivent en Rythme (`init`, `update`, `view`, effets) et tournent dans le navigateur. Le serveur envoie leur première vue en HTML ; seule la partie qui change est réécrite. Les îlots partagent leurs données (`query`, `mutate` : une requête et une valeur pour tous les îlots qui demandent la même clé) et un état gardé dans le navigateur (`save`, `watch`). |
| 🧊 **De la 3D, avec de la physique** | `scene3d({camera lights meshes})` dans la vue d'un îlot : une scène décrite comme des données, dessinée avec WebGL 2 (lumières, ombres, textures) et animée par une physique des corps rigides (masses, gravité, forces, collisions), avec les moteurs d'[Active](https://github.com/maxlestage/Active). Son module n'est chargé que par les pages qui ont une scène. |
| 🔌 **WebSocket** | `on_ws(app "/chat/:nom" chat)` : le handler reçoit chaque événement d'un socket et renvoie ce qu'il faut faire (`ws.send`, `ws.join`, `ws.broadcast`, `ws.close`). Les salons sont partagés entre les workers, une route ordinaire leur parle avec `ws.publish`, et un îlot vit sur un socket avec `ws_open`. La poignée de main passe par le bouclier, et seules vos propres pages peuvent se connecter. |
| 🔒 **HTTPS, HTTP/2 et HTTP/3** | `settings(app {tls: {cert: "fullchain.pem" key: "privkey.pem" redirect: 80}})`, ou `TLS_CERT` et `TLS_KEY` : le serveur parle HTTPS lui-même (TLS 1.2 et 1.3), HTTP/2 avec les clients qui le demandent et `wss://`, sur un seul port, avec les limites dont un serveur a besoin ; `http3: true` ajoute HTTP/3 sur QUIC, sur le port UDP du même numéro (`--features http3`). Les routes, les middlewares et le cache ne changent pas ; un certificat renouvelé est relu sur `SIGHUP`. |
| 🔎 **Pages et SEO** | `page({...})` écrit tout le `<head>` : titre, description, canonique, Open Graph, Twitter, JSON-LD, hreflang. `markdown()` rend la documentation, avec le code Rythme coloré. |
| 📈 **Exploitation** | `health()`, `metrics()` (Prometheus) et `api_docs()` (OpenAPI 3.1 et Swagger UI, à partir de vos routes et de vos modèles) tiennent chacun en une ligne ; `pwa()` rend l'application installable et utilisable hors ligne ; les pages ont un thème intégré, des transitions et le préchargement, sous une Content-Security-Policy qui autorise exactement ce qu'elles écrivent. |
| 🔑 **Sessions et comptes** | `req.session()` garde un enregistrement dans un cookie signé. `auth.accounts()` ajoute les pages d'inscription, de connexion, de mot de passe oublié et de codes à deux facteurs, `req.user()`, `auth.login_required` et `auth.admin_required` : Argon2id, échecs comptés, liens signés à usage unique, secrets chiffrés dans la base. |
| 🗂 **Panneau d'administration** | `admin_panel({models: [taches auth.users]})` donne aux modèles un tableau de bord, des listes avec recherche, tri, filtres et pages, et des formulaires vérifiés par les règles de leurs champs. Les administrateurs entrent ; les champs nommés `password`, `secret` ou `token` ne sont jamais montrés. |
| 🛡️ **Sûr par défaut** | Requêtes SQL paramétrées, textes échappés, en-têtes vérifiés, contrebande de requêtes refusée, limites de taille et de temps, cookies `HttpOnly`/`SameSite`. |
| 🚀 **Prêt à déployer** | `facile new` crée un Dockerfile, `heroku.yml`, `app.json` et une CI GitHub Actions. |

## Démarrer

```sh
cargo install --git https://github.com/maxlestage/Facile facile --locked
facile new mon-app
cd mon-app && facile dev
```

| Commande | Effet |
|---|---|
| `facile new NOM` | une application complète, avec ses tests, prête à déployer (`--minimal` : une page) |
| `facile dev` | sert avec rechargement et erreurs détaillées |
| `facile serve` | sert pour la production (`PORT`, `WEB_CONCURRENCY`, `DATABASE_URL` ou `NUAGE_URL`) |
| `facile check` | vérifie toute l'application, sans la lancer |
| `facile test` | lance les tests écrits en Rythme contre l'application, en mémoire (`client.get`, `client.post`, `client.login`) |
| `facile make:model`, `make:api`, `make:page`, `make:migration`, `make:test`, `make:auth`, `make:admin` | générateurs : ils écrivent le code et l'ajoutent à `app.ry` |
| `facile routes` | liste les routes, avec ce que fait chacune |
| `facile doctor` | vérifie ce dont le projet a besoin : l'application, la base, `APP_KEY`, le port |
| `facile db:migrate`, `db:status`, `db:seed` | exécute les migrations qui ne sont pas encore passées, les liste, exécute les données de départ |
| `facile nuage create` | crée la base de l'application sur un serveur Nuage DB |
| `facile reference` | toutes les fonctions de Facile, en Markdown |

La documentation complète est dans [`site/docs/fr`](site/docs/fr) (et sur le site, servi par Facile lui-même, aussi exporté sur [GitHub Pages](https://maxlestage.github.io/Facile/)) : [démarrer](site/docs/fr/start.md), [routes](site/docs/fr/routes.md), [requêtes et réponses](site/docs/fr/requests.md), [middlewares](site/docs/fr/middlewares.md), [ORM](site/docs/fr/orm.md), [Nuage DB](site/docs/fr/nuage.md), [vues et SEO](site/docs/fr/views.md), [îlots WebAssembly](site/docs/fr/islands.md), [la 3D dans un îlot](site/docs/fr/3d.md), [WebSocket](site/docs/fr/websocket.md), [authentification](site/docs/fr/authentication.md), [panneau d'administration](site/docs/fr/admin.md), [sécurité](site/docs/fr/security.md), [exploitation](site/docs/fr/operations.md), [déploiement](site/docs/fr/deploy.md), [la commande](site/docs/fr/cli.md), [générateurs](site/docs/fr/generators.md), [tests](site/docs/fr/testing.md), [référence](site/docs/fr/reference.md).

## Performances

Le banc d'essai de Vitesse, ses routes réécrites en Rythme (`bench/app.ry`), Facile et Vitesse mesurés à tour de rôle (`bench/ab.sh`, médiane de 7 mesures, 128 connexions, serveur sur 2 cœurs) :

| Scénario | Facile | Vitesse | Écart |
|---|--:|--:|--:|
| `GET /` (texte) | 182 211 | 176 846 | +3,0 % |
| `GET /json` | 185 985 | 184 331 | +0,9 % |
| `GET /json`, 12 en-têtes de navigateur | 165 742 | 172 452 | −3,9 % |
| `GET /users/:id` (paramètre + JSON) | 193 260 | 184 753 | **+4,6 %** |
| `POST /echo` (JSON lu et renvoyé) | 151 567 | 179 761 | −15,7 % |
| `GET /` en pipeline ×16 | 1 834 231 | 1 817 494 | +0,9 % |

Requêtes par seconde. Facile et Vitesse sont au coude-à-coude : depuis novembre 2026, Vitesse a un moteur par thread comme celui de Facile, et les écarts sur quatre scénarios restent dans le bruit de la machine (5 %). Facile passe devant sur `/users/:id` grâce à son cache des réponses pures (la réponse est gardée, le handler ne tourne plus) ; Vitesse passe devant avec la requête d'un navigateur, et nettement sur l'écho JSON, où chaque requête traverse vraiment l'interpréteur Rythme (lire le JSON en valeurs, appeler le handler, écrire le JSON).

Contre actix-web et axum, l'écart est net : de +3 à +26 % face à actix-web, de +71 à +101 % face à axum, et en pipeline 2 fois plus qu'actix-web, 11 fois plus qu'axum. Toutes les mesures, avec et sans le cache, et la méthode : [`site/docs/fr/performance.md`](site/docs/fr/performance.md).


## Comment c'est fait

| Dossier | Contenu |
|---|---|
| [`crates/facile`](crates/facile) | le serveur et la commande `facile` : le moteur ([`server`](crates/facile/src/server/mod.rs), avec [WebSocket](crates/facile/src/server/ws.rs), [HTTPS](crates/facile/src/server/tls.rs), [HTTP/2](crates/facile/src/server/h2.rs) et [HTTP/3](crates/facile/src/server/h3.rs)), le runtime qui exécute les applications Rythme, les fonctions ajoutées à Rythme ([`host`](crates/facile/src/host)), les middlewares natifs, l'ORM ([`orm`](crates/facile/src/orm)) |
| [`crates/facile-client`](crates/facile-client) | le côté navigateur : l'interpréteur Rythme et le runtime des composants, compilés en WebAssembly ([`facile.js`](crates/facile/assets/facile.js) applique les vues au DOM) |
| [`crates/facile-core`](crates/facile-core) | ce que les deux partagent : vues, JSON, Markdown, composants, effets, la description d'une scène 3D |
| [`crates/facile-scene`](crates/facile-scene) | la 3D des îlots : une scène et sa physique (celles d'[Active](https://github.com/maxlestage/Active)) gardées au pas d'une description, compilées dans un module WebAssembly à part, chargé seulement par les pages qui ont un `scene3d`. Un workspace à part : construire ou installer `facile` n'en a pas besoin |
| [`site`](site) | le site de Facile, écrit en Rythme : animations 3D en WebGL écrites à la main, un `scene3d` avec de la physique, documentation en Markdown |
| [`examples/taches`](examples/taches) | une liste de tâches : ORM, API REST, deux îlots |
| [`bench`](bench) | le banc d'essai, les routes de celui de Vitesse écrites en Rythme |

Chaque worker charge sa propre copie de l'application (les valeurs de Rythme appartiennent au
thread qui les a créées) : aucune requête n'attend un autre thread. Le WebAssembly est construit
par [`scripts/build-wasm.sh`](scripts/build-wasm.sh) et embarqué dans le binaire (le module 3D
demande `wasm-bindgen-cli` à la version de `Cargo.lock` : `cargo install wasm-bindgen-cli --version 0.2.130 --locked`).

## Développer Facile

```sh
cargo test                                   # moteur, ORM (mémoire, SQLite, Nuage DB dans un dossier), applications de test
FACILE_TEST_POSTGRES=postgres://... cargo test --test orm    # aussi sur PostgreSQL
FACILE_TEST_MYSQL=mysql://... FACILE_TEST_REDIS=redis://localhost/5 cargo test --test orm   # MySQL ou MariaDB, Redis
FACILE_TEST_MONGODB=mongodb://localhost/facile_test cargo test --features mongodb --test orm --test store --test accounts --test admin
FACILE_TEST_NUAGE=http://localhost:8080 NUAGE_TOKEN=jeton-dev cargo test --test orm --test store   # un serveur Nuage DB
cargo test --manifest-path crates/facile-scene/Cargo.toml    # la 3D des îlots : sa scène et sa physique, sans navigateur
cargo test --features http3 --test http3 --test http3_stop   # HTTP/3, compilé seulement sur demande
scripts/build-wasm.sh                        # après un changement du côté navigateur
node tests/browser/islands.cjs http://localhost:3300         # les îlots dans Chromium (Playwright)
node tests/browser/chat.cjs http://localhost:3302            # deux pages qui discutent par un WebSocket (crates/facile/tests/apps/chat)
node tests/browser/shared.cjs http://localhost:3303          # des îlots qui partagent leurs données (crates/facile/tests/apps/islands, tout juste lancée)
node tests/browser/scene.cjs http://localhost:3303           # des scènes 3D : les pixels du canvas, un corps qui tombe (la même application)
node tests/browser/https.cjs https://localhost:3443          # HTTP/2 et wss:// dans Chromium, sur le HTTPS du serveur (crates/facile/tests/apps/https)
facile dev site                              # le site, http://localhost:3000
```

## Licence

MIT.
