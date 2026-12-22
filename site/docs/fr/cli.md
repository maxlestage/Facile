# La commande facile

| Commande | Effet |
|---|---|
| `facile new NOM` | crée une application dans le dossier `NOM` : une page, ses tests, un README ; `--full` : une page, un modèle et son API REST, un îlot, les fichiers d'un déploiement |
| `facile dev [APP]` | sert, en redémarrant à chaque modification, avec des erreurs détaillées ; les pages ouvertes se rechargent seules |
| `facile serve [APP]` | sert pour la production : un worker par cœur, HTTPS, HTTP/2 et HTTP/3 lui-même quand on lui donne un certificat (voir [Servir](#servir)) |
| `facile check [APP]` | vérifie toute l'application (le vérificateur de Rythme) sans la servir |
| `facile fix [APP]` | applique les corrections sûres que trouve `facile check`, dans chaque fichier de l'application : il réécrit le code d'avant Rythme 3.0 (blocs `do \|x\| ... end`, `unless`, `#{x}`, appels sans parenthèses) |
| `facile test [APP]` | lance les tests écrits en Rythme contre l'application, en mémoire (voir [Tests](/docs/testing)) |
| `facile routes [APP]` | liste les routes, avec ce que fait chacune (une route WebSocket est notée `WS`) |
| `facile doctor [APP]` | vérifie ce dont le projet a besoin : l'application, la base, `APP_KEY`, le certificat de HTTPS, le port... |
| `facile add GENRE ...`, `facile make:GENRE ...` | générateurs (`page`, `model`, `api`, `island`, `auth`, `admin`, `migration`, `test`) : ils écrivent le code et l'ajoutent à `app.ry` (voir [Générateurs](/docs/generators)) |
| `facile deploy docker\|heroku\|github` | écrit les fichiers d'un déploiement, ceux qui ne sont pas encore là (voir [Déployer](#deployer)) |
| `facile help [all\|make\|deploy]` | les commandes d'une première application ; `all` : toutes les commandes, comme ce tableau |
| `facile db:migrate [APP]` | exécute les migrations qui ne sont pas encore passées, puis crée ou complète les tables des modèles |
| `facile db:status [APP]` | liste les migrations : passée (et quand) ou en attente |
| `facile db:seed [APP]` | exécute les fonctions données à `seed(app ...)` (après les migrations et les tables) |
| `facile nuage create [NOM] [DESCRIPTION]` | crée une application sur un serveur Nuage DB et écrit ses `NUAGE_URL` et `NUAGE_TOKEN` dans `.env` (`--print` les affiche à la place) |
| `facile nuage list` | liste les applications de ce serveur |
| `facile reference` | toutes les fonctions que Facile ajoute à Rythme, en Markdown |
| `facile version` | les versions de Facile et de Rythme |

`APP` est un dossier qui contient `app.ry`, ou un fichier `.ry` ; par défaut, le dossier actuel. Les chemins écrits dans l'application (`read`, `write`, `read_file`, `sqlite://app.db`, `memory://app.facile`, `assets`) partent de son dossier ; une adresse web donnée à `read` reste une adresse web.

Options : `--port N`, `--workers N`, `--lang fr|en|es|de|pt|zh` (la langue des messages ; `settings(app {lang: "fr"})` la fixe pour l'application).

`dev`, `serve`, `check`, `test`, `routes`, `doctor`, les générateurs et les commandes `db:` lisent d'abord le fichier `.env` du dossier de l'application, s'il y en a un : des lignes `CLE=valeur`, des commentaires `#`, un `export` facultatif, des guillemets. Une variable que l'environnement a déjà garde sa valeur.

## Une nouvelle application

```sh
facile new mon-app
# ✓ mon-app est créée (4 fichiers).
#
#   cd mon-app
#   facile dev        http://localhost:3000
#   facile test       ses tests, en mémoire
```

| Fichier | Rôle |
|---|---|
| `app.ry` | l'application : une page d'accueil, une page dont le chemin prend un paramètre (`/hello/:name`), le bouclier |
| `tests/app_test.ry` | ses tests, lancés par `facile test` |
| `README.md` | les quatre commandes du projet : `dev`, `test`, `add`, `deploy` |
| `.gitignore` | tient `data/`, les bases et `.env` hors de Git |

C'est tout : le reste vient quand vous en avez besoin, une commande pour chaque chose. `facile add page about` écrit une page, `facile add api Post title:string` un modèle avec son API REST, `facile add island counter` un composant qui vit dans le navigateur (voir [Générateurs](/docs/generators)), et `facile deploy heroku` les fichiers d'un déploiement (plus bas).

Le premier modèle (ou `facile add auth`) donne sa base à l'application : `nuage("data")` la garde avec [Nuage DB](/docs/nuage) dans le dossier `data/` pendant le développement (rien à installer ; le dossier est dans `.gitignore`), et `NUAGE_URL` avec `NUAGE_TOKEN` la dirigent vers un serveur Nuage DB en production, sans changer le code. `DATABASE_URL` (PostgreSQL, MySQL, SQLite...) choisit toujours une autre base. Les tests ne touchent jamais à `data/`.

`facile new mon-app --full` écrit l'application plus grande qu'écrivait `facile new` jusqu'ici (14 fichiers) : une page, un modèle (`models/task.ry`) avec son API REST sur `/api/tasks`, un îlot (`client/counter.ry`), `public/style.css`, un bilan de santé, ses tests, et tous les fichiers du [déploiement](#deployer) ci-dessous. `--minimal` est le choix par défaut, et reste accepté.

Ce qu'écrit `facile new` est en anglais, noms et commentaires, comme ce qu'écrivent les générateurs ; avec `--lang fr`, les commentaires et les textes de la petite application sont en français. `facile check` n'a rien à dire ni de l'une ni de l'autre.

`facile new` lance ensuite `git init` dans le dossier (sur la branche `main`, celle qu'on pousse sur Heroku), et le dit : rien n'est ajouté ni commité. Il ne le fait pas quand `git` n'est pas installé, ni quand le dossier est déjà dans un dépôt (une application créée dans un dossier d'un projet plus grand appartient au dépôt de ce projet) ; l'application est aussi complète sans.

Le nom est celui du dossier : un chemin est permis (`facile new sites/blog`), un dossier qui existe doit être vide. Le nom s'écrit avec des lettres ASCII, des chiffres, `-` et `_`, en commençant par une lettre, 64 caractères au plus (`mon-app`, `blog2`, `liste_de_taches`, `Boutique`) : il est écrit dans `app.ry`, le README et `app.json`. Un autre est refusé avant que rien ne soit écrit : `` `Mon App` n'est pas un nom valide : utilisez des lettres, des chiffres, `-` et `_`, en commençant par une lettre ``. Paquets demande des minuscules, parce que son nom est celui d'un paquet Cargo ; rien dans Facile n'en a besoin.

## Déployer

`facile deploy` écrit, dans le dossier de l'application, les fichiers dont un déploiement a besoin ; un fichier déjà là est gardé tel quel, et rien n'est envoyé nulle part : la commande affiche ce qu'il faut lancer ensuite. `facile make:deploy heroku` dit la même chose.

| Commande | Écrit |
|---|---|
| `facile deploy docker` | `Dockerfile` (une image légère, lancée par un utilisateur qui n'est pas root), `.dockerignore`, `.env.example` (les réglages, à copier dans `.env`) |
| `facile deploy heroku` | la même chose, avec `heroku.yml` et `app.json` ; l'extension Postgres n'est dans `app.json` que quand l'application a des modèles ou des comptes |
| `facile deploy github` | la même chose que `heroku`, avec `.github/workflows/ci.yml` (à chaque envoi : `facile check .` et `facile test .` ; quand ils passent, la branche est fusionnée dans la branche par défaut, sauf `wip/...`) et `.github/workflows/heroku.yml` (déploie la branche par défaut sur Heroku par son API : `HEROKU_API_KEY`, `HEROKU_APP_NAME`, `HEROKU_REGION`) |

Voir [Déployer](/docs/deploy) pour chaque hébergeur, et [depuis GitHub, même depuis un téléphone](/docs/deploy#depuis-github-meme-depuis-un-telephone).

## Servir

```sh
facile dev                                   # pendant le développement
facile serve mon-app --port 8080 --workers 4 # en production
# Facile · Boutique · http://localhost:8080 · 4 workers · production · sqlite
```

Les deux exécutent l'application depuis ses fichiers source. La ligne de démarrage dit l'adresse, le nombre de workers, le mode et la base sur laquelle tourne l'application (jamais une adresse avec un mot de passe ou un jeton).

| | `facile dev` | `facile serve` |
|---|---|---|
| Un fichier change | le serveur redémarre, les pages ouvertes se rechargent (voir [Le rechargement](#le-rechargement)) | rien : les fichiers sont lus une fois, au démarrage |
| Un handler échoue | le message complet de Rythme, dans le navigateur | une page courte ; les détails restent dans les journaux (`FACILE_ENV=development` les montre) |
| Fichiers statiques | relus à chaque requête | lus une fois, compressés, avec un `ETag` et des en-têtes de cache |
| Cookies | sans `Secure` en HTTP simple | `Secure` |

| Quoi | Choisi par, dans cet ordre | Par défaut |
|---|---|---|
| le port | `--port`, `PORT`, `settings(app {port: ...})` | 3000 |
| les workers | `--workers`, `WEB_CONCURRENCY`, `settings(app {workers: ...})` | un par cœur |
| la base de données | `NUAGE_URL`, `DATABASE_URL`, `nuage(app ...)` ou `database(app ...)` | en mémoire |
| HTTPS | `TLS_CERT` et `TLS_KEY`, `settings(app {tls: {...}})` | HTTP simple |

**HTTPS.** Avec un certificat et sa clé privée (deux fichiers PEM), `serve` et `dev` parlent HTTPS eux-mêmes, avec HTTP/2, sur le même port, et la ligne de démarrage le dit :

```sh
TLS_CERT=/etc/facile/fullchain.pem TLS_KEY=/etc/facile/privkey.pem facile serve mon-app --port 443
# Facile · Boutique · https://localhost:443 · HTTP/2 · 4 workers · production · sqlite
```

Les deux variables l'emportent sur `settings(app {tls: {cert key}})`, dont les autres champs restent (`http2: false`, `http3: true`, `redirect: 80`, `challenges`) ; une variable sans l'autre arrête le serveur, comme un certificat inutilisable, avant qu'il écoute. HTTP/3 demande un `facile` compilé avec (`cargo install ... --features http3`) ; la ligne de démarrage termine alors son adresse par `· HTTP/2 · HTTP/3`. Les certificats, leur renouvellement et les ports sous 1024 sont dans [Déployer](/docs/deploy#https-sans-proxy) ; `facile doctor` vérifie les deux fichiers sans rien démarrer.

| Signal | Effet |
|---|---|
| `SIGTERM`, `Ctrl-C` | le serveur ne prend plus de connexions, termine les réponses en cours d'écriture, ferme les WebSockets (`1001`), dit aux clients HTTP/2 et HTTP/3 quelles requêtes ont été traitées, et s'arrête : en 10 secondes au plus, même quand un client ne lit pas |
| `SIGHUP` | avec HTTPS : le certificat et sa clé sont relus dans leurs fichiers (après un renouvellement), sans fermer de connexion |

**Ce qui empêche le démarrage.** Le serveur n'écoute pas, et la commande se termine sur un statut autre que 0, quand l'application ne se charge pas (deux routes pour une méthode et un chemin, un réglage faux...), quand la base ne répond pas, quand `on_start` renvoie `Err(...)` ou échoue, et quand le port est pris par un autre programme ou un autre serveur : `le port 3000 est déjà pris`, dit avant de toucher à la base. Les workers d'un serveur se partagent son port ; rien d'autre ne le peut.

## Les routes

```sh
facile routes
# GET     /api/tasks      List the tasks rows
# POST    /api/tasks      Create a row of tasks
# GET     /api/tasks/:id  Get a row of tasks
# GET     /login          Login page
# GET     /stats          Statistiques
# GET     /
# GET     /health         Health check
```

Une ligne par route : sa méthode, son chemin, et ce qu'elle fait quand quelque chose le dit : le `summary` donné par [`describe`](/docs/operations#decrire-une-route), l'action d'une `resource`, les pages des comptes et du panneau d'administration, les routes que Facile ajoute (`health`, `metrics`, `api_docs`, `pwa`). Ces textes sont ceux de la documentation de l'API : ceux que Facile écrit sont en anglais.

## Le diagnostic

`facile doctor` vérifie ce dont un projet a besoin, une ligne par vérification :

```sh
facile doctor
# facile 0.6.0 (Rythme 3.0.1)
#
#   ✓ l'application se charge : Blog, 14 route(s)
#   ✓ la base de données répond : nuage, local (data)
#   ! 1 migration(s) ne sont pas encore passées
#       → `facile db:migrate` les exécute (le serveur aussi, au démarrage)
#   ! APP_KEY n'est pas donnée : sans gravité pendant le développement
#       → en production, donnez-la chez votre hébergeur : `openssl rand -base64 48` en fait une
#   ✓ îlots : 1 composant(s) dans client/, le runtime WebAssembly est dans facile (5221 ko)
#   ✓ 3 fichier(s) de tests dans tests/ : `facile test` les lance
#   ✓ HTTPS : le certificat `/etc/facile/fullchain.pem` et sa clé privée `/etc/facile/privkey.pem` vont ensemble (HTTP/1.1, HTTP/2)
#   ✓ le port 443 est libre
#   ✓ le port 80, qui renvoie le HTTP simple vers HTTPS (port 443), est libre
#
# Prêt : `facile dev` pour développer, `facile test` pour tester, `facile serve` en production.
```

`✓` est en ordre, `!` est à savoir, `✗` est un problème : avec un seul, la commande se termine avec un statut différent de 0, et un script de déploiement peut compter dessus.

| Vérification | Un problème (`✗`) quand | À savoir (`!`) quand |
|---|---|---|
| l'application | elle ne se charge pas (`facile check` montre où) | |
| la base de données | elle ne répond pas : un `NUAGE_URL`, un `NUAGE_TOKEN` ou un `DATABASE_URL` faux, un serveur arrêté | un serveur qui tourne tient le dossier de Nuage DB (il appartient à un seul processus) ; des migrations ne sont pas encore passées |
| `APP_KEY` | elle fait moins de 32 octets ; elle manque avec `FACILE_ENV=production` | elle manque pendant le développement |
| les fichiers statiques | un dossier donné à `assets(app préfixe dossier)` n'existe pas | |
| les îlots | il y a des composants dans `client/` et ce `facile` n'a pas de runtime WebAssembly | |
| les tests | | il n'y a pas de test dans `tests/` |
| `.env` | | le fichier existe et `.gitignore` ne le liste pas |
| HTTPS, avec `settings(app {tls: ...})` ou `TLS_CERT` et `TLS_KEY` | le certificat ou sa clé est inutilisable ; `http3: true` dans un `facile` compilé sans HTTP/3 | le dossier de `challenges` n'existe pas |
| le port | | il est pris (`--port`, puis `PORT`, puis `settings(app {port})`, puis 3000), ou sous 1024 pour un utilisateur qui n'a pas le droit de l'ouvrir ; de même pour le port de `redirect` |

**Le certificat est lu comme le serveur le lit** : les deux mêmes fichiers (`TLS_CERT` et `TLS_KEY`, dans l'environnement ou dans `.env`, l'emportent sur les réglages ; les chemins partent du dossier de l'application), les mêmes vérifications, les mêmes mots. Ce qui arrête `facile serve` avant qu'il écoute est ici un problème :

```sh
facile doctor
#   ✗ HTTPS : la clé privée `/etc/facile/privkey.pem` n'est pas celle du certificat `/etc/facile/fullchain.pem` : donnez les deux fichiers faits ensemble, le certificat en premier dans son fichier
#       → le serveur s'arrêterait avant d'écouter : vérifiez TLS_CERT et TLS_KEY (l'environnement, puis le fichier `.env`)
```

| Ce qui ne va pas | Ce que dit `doctor` |
|---|---|
| un fichier manque, ou cet utilisateur ne peut pas le lire | `le certificat ... est illisible`, `la clé privée ... est illisible`, avec la raison |
| les deux fichiers sont donnés à l'envers, ou un fichier n'est pas du PEM | `... ne contient aucun certificat`, `... ne contient aucune clé privée`, avec ce par quoi le fichier doit commencer |
| la clé est celle d'un autre certificat | `la clé privée ... n'est pas celle du certificat ...` |
| une variable est donnée sans l'autre | `TLS_CERT est défini sans TLS_KEY` (ou l'inverse) |
| `http3: true`, dans un `facile` compilé sans | `ce facile a été compilé sans HTTP/3`, avec la ligne `cargo install` qui l'ajoute |

Sans `tls` et sans les deux variables, `doctor` ne dit rien de HTTPS. Il ne demande pas si le certificat est encore valide, ni s'il est celui de votre domaine : il vérifie ce qui arrête le serveur.

La base est ouverte comme le serveur l'ouvre (un dossier ou un fichier qui n'existe pas encore est créé), et reçoit une question ; rien d'autre ne démarre. Lancez-le chez l'hébergeur avec `FACILE_ENV=production` pour vérifier une application comme la production l'exécute : la clé est alors exigée, et ce que la production refuse (le hacheur des tests, par exemple) empêche l'application de se charger. Hors d'un projet, il ne montre que les versions.

## La base de données

`db:migrate`, `db:status` et `db:seed` chargent l'application comme le serveur, ouvrent sa base (`NUAGE_URL`, puis `DATABASE_URL`, puis ce que dit l'application), disent laquelle sur leur première ligne, et ne servent rien :

```sh
facile db:status
# base de données : sqlite
#   1  creer_articles  passée 2026-11-28T08:30:00Z
#   2  index_titres    en attente
facile db:migrate
# base de données : sqlite
# ✓ 2 index_titres
# 1 migration exécutée(s)
facile db:seed
# base de données : sqlite
# 2 fonctions `seed` exécutée(s)
```

`on_start` ne s'exécute pas avec ces commandes. Une migration ou une fonction `seed` qui échoue arrête la commande avec un statut différent de 0 : un script de déploiement peut compter dessus. Voir [ORM](/docs/orm#migrations).

`facile nuage create` et `facile nuage list` parlent à l'API de gestion d'un serveur Nuage DB, dans le dossier actuel : le serveur est `NUAGE_URL` (l'environnement, ou `.env`), son jeton de gestion `NUAGE_ADMIN_TOKEN`, lu dans l'environnement seulement. Sans nom, l'application porte celui du dossier. Voir [Nuage DB](/docs/nuage#relier-votre-application).

## Le rechargement

`facile dev` relance le serveur dès que l'un de ces fichiers change :

| Ce qui change | Pourquoi |
|---|---|
| un fichier `.ry`, n'importe où dans le projet | l'application, ses pages, ses modèles, ses migrations, les composants de `client/` |
| un fichier de `public/` (modifié, ajouté, supprimé) | les feuilles de style, les scripts, les images |
| un fichier de `templates/` (modifié, ajouté, supprimé) | les modèles de `template(...)`, compilés au démarrage du serveur |
| un fichier `.md` | le Markdown que l'application lit au démarrage (`read("docs/guide.md")`) |
| `.env` | les réglages |

Les dossiers cachés, `target/` et `node_modules/` ne sont pas surveillés ; ce que l'application écrit pendant qu'elle tourne (sa base dans `data/`, un fichier SQLite, des fichiers reçus) ne relance rien. Le serveur met un instant à redémarrer : les sessions et les connexions y survivent.

**Les pages ouvertes se rechargent seules.** Sous `facile dev` seulement, chaque `page` relie un petit script (`/_facile/live.js`) qui demande au serveur, chaque seconde, s'il a redémarré, et recharge la page quand c'est le cas. Le script est un fichier du site lui-même : la Content-Security-Policy du bouclier le permet telle quelle ; ses requêtes ne sont pas dans le journal des requêtes. `facile serve` ne l'ajoute jamais.

Si l'application a une erreur, le message s'affiche dans le terminal et `facile dev` attend la modification suivante ; un handler qui échoue montre tout le message de Rythme dans le navigateur.

**L'arrêter.** `Ctrl-C`, `kill PID` (`SIGTERM`) et un terminal qui se ferme (`SIGHUP`) arrêtent `facile dev` et le serveur qu'il a lancé : le serveur reçoit `SIGTERM` et s'arrête comme `facile serve`, en 15 secondes au plus. Tué sans pouvoir le dire (`kill -9`), `facile dev` laisse un serveur qui voit qu'il n'est plus là et s'arrête de lui-même, en une seconde. Rien ne garde le port, ni le dossier de Nuage DB.

## Avant un déploiement

```sh
facile check       # toute l'application, sans l'exécuter
facile test        # ses tests, en mémoire
facile doctor      # ce dont elle a besoin : la base, APP_KEY...
```

**Il n'y a pas de `facile build`.** D'autres frameworks compilent l'application ; une application Facile ne se compile pas : `facile serve` l'exécute depuis ses fichiers source, lit et compresse les fichiers statiques au démarrage, et contient le runtime WebAssembly des îlots. Il n'y a rien à préparer avant un déploiement, donc la commande n'existe pas (la taper le dit) : ce qu'une étape de construction vérifie ailleurs, les trois commandes ci-dessus le vérifient.
