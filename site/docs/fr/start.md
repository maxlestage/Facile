# Démarrer

Facile est le framework web du langage [Rythme](https://github.com/maxlestage/Rythme). Une application commence par un fichier, `app.ry` : ses pages et ses routes, puis, quand elle en a besoin, ses modèles, ses comptes et ses composants dans le navigateur. Le tout en Rythme.

## 1. Installer

```sh
curl -fsSL https://pub-557c67d3ac8344c8a14acaf22f106562.r2.dev/install.sh | sh   # Rythme
rythme install facile                                                               # Facile
facile version
```

Linux et macOS ; sous Windows, dans WSL. Ni Rust ni Cargo : `facile` est un programme prêt à l'emploi d'environ 32 Mo, qui contient tout (le serveur, l'interpréteur Rythme, les bases de données, le WebAssembly qu'il envoie aux navigateurs).

## 2. Créer une application

```sh
facile new mon-app --lang fr
cd mon-app
facile dev                # http://localhost:3000
```

`facile new` écrit quatre fichiers : `app.ry`, ses tests dans `tests/app_test.ry`, un `README.md` et un `.gitignore` ; le dossier est déjà un dépôt Git, sans rien de commité. Avec `--lang fr`, les commentaires et les textes sont en français ; sans, en anglais. `facile help` montre les quelques commandes dont vous avez besoin maintenant.

## 3. Modifier app.ry

```rythme
# La page d'accueil : `page` écrit tout le document HTML.
fn accueil(req) = page({title: "mon-app" lang: "fr" theme: true} main([
  h1("mon-app")
  p("Modifiez app.ry : cette page se recharge toute seule.")
  p(a({href: "/bonjour/Ada"} "Dire bonjour à Ada"))
]))

# Une page avec un paramètre dans son chemin : /bonjour/Ada, /bonjour/Bob...
fn bonjour(req) = page({title: "Bonjour" lang: "fr" theme: true} main([
  h1("Bonjour, {req.params.nom} !")
  p(a({href: "/"} "Retour à l'accueil"))
]))

# L'application : une route par ligne.
app("mon-app")
  |> on_get("/" accueil)
  |> on_get("/bonjour/:nom" bonjour)
  |> middleware(mw.shield())  # en-têtes de sécurité, contrôle CSRF, limite de débit
```

- Un handler est **une fonction de la requête vers une réponse** ; ici, une page avec ses balises SEO.
- `req.params.nom` est la partie du chemin que remplace `:nom`.
- La dernière expression du fichier est **l'application** : `app("mon-app")` en crée une vide, et chaque `|>` la renvoie avec une chose de plus.

Enregistrez : le serveur redémarre et la page se recharge toute seule. Une erreur dit **où**, **pourquoi** et **comment corriger**, dans le terminal et dans le navigateur.

## 4. Tester

```sh
facile test               # les tests de tests/, contre l'application, en mémoire
facile check              # toute l'application, sans la lancer
```

## 5. Ajouter ce qu'il faut, une commande pour chaque chose

```sh
facile add page about                       # pages/about.ry, sur /about, avec son test
facile add api Post title:string body:text  # une table de la base, son API REST sur /api/posts
facile add island counter                   # client/counter.ry : un composant vivant dans le navigateur
facile add auth                             # les comptes : inscription, connexion, mots de passe oubliés
facile add admin Post                       # un panneau d'administration sur /admin
```

Chacune écrit du Rythme ordinaire, ajoute ses lignes à `app.ry` et un test ; lisez-le, changez-le, il est à vous. Le premier modèle donne sa base à l'application : [Nuage DB](/docs/nuage), dans le dossier `data/`, sans rien installer. Voir [Générateurs](/docs/generators).

## 6. Déployer

```sh
facile deploy docker      # Dockerfile, .dockerignore, .env.example
docker build -t mon-app .
docker run -p 3000:3000 -v mon-app-data:/app/data mon-app
```

Le volume `mon-app-data` garde la base. L'image tourne chez n'importe quel hébergeur Docker ; `facile deploy github` ajoute un workflow qui teste chaque envoi et fusionne les branches vertes. Voir [Déployer](/docs/deploy).

`facile new mon-app --full` démarre avec tout cela d'un coup : une page, un modèle et son API REST, un îlot, et les fichiers d'un déploiement (voir [La commande facile](/docs/cli#une-nouvelle-application)).

## Et ensuite

- [Routes et pages](/docs/routes), [Requêtes et réponses](/docs/requests), [Middlewares](/docs/middlewares) : chemins, paramètres, groupes, ce qu'un handler lit et renvoie ;
- [ORM et bases de données](/docs/orm) et [Nuage DB](/docs/nuage) : modèles, requêtes, relations, transactions, migrations ;
- [Vues et SEO](/docs/views), [Îlots WebAssembly](/docs/islands) et [La 3D dans un îlot](/docs/3d) : les pages et les modèles, et des composants en Rythme dans le navigateur ;
- [WebSocket](/docs/websocket) et [Flux et Server-Sent Events](/docs/streaming) : sockets, salons, îlots en direct, fils d'événements, corps faits au fil du temps ;
- [Authentification](/docs/authentication) et [Panneau d'administration](/docs/admin) : sessions, comptes, et un panneau pour vos modèles ;
- [Sécurité](/docs/security), [Exploitation](/docs/operations) et [Déployer](/docs/deploy) : le bouclier, bilan de santé et métriques, Docker, un serveur à vous, HTTPS sans proxy ;
- [La commande facile](/docs/cli), [Générateurs](/docs/generators) et [Tests](/docs/testing) : `facile add`, `facile deploy`, `facile test`, `facile doctor` ;
- [Référence](/docs/reference) : toutes les fonctions ;
- [Venir de Paquets](/docs/paquets) : les noms de Paquets dans Facile, et ce qui diffère.
