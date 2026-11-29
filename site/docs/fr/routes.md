# Routes et pages

Une route associe une **méthode HTTP** et un **chemin** à un handler. Les routes s'ajoutent à l'application, dans n'importe quel ordre.

## Déclarer des routes

```rythme
app("Boutique")
  |> on_get("/" accueil)
  |> on_get("/produits/:id" produit)
  |> on_post("/panier" ajouter)
  |> on_put("/panier/:id" remplacer)
  |> on_patch("/panier/:id" modifier)
  |> on_delete("/panier/:id" retirer)
  |> on_head("/panier" poids)
  |> on_options("/panier" methodes)
  |> on_any("/sonde" sonde)
```

| Fonction | Répond à |
|---|---|
| `on_get(app chemin handler)` | `GET`, et `HEAD` aussi (la même réponse, sans son corps) |
| `on_post`, `on_put`, `on_patch`, `on_delete` | `POST`, `PUT`, `PATCH`, `DELETE` |
| `on_head` | `HEAD`, avec son propre handler |
| `on_options` | `OPTIONS` |
| `on_any` | toutes les méthodes |
| `route(app methode chemin handler)` | la méthode donnée : `:get`, `:post`, `:put`, `:patch`, `:delete`, `:head`, `:options`, `:any` |

`on_get(app chemin handler)` est `route(app :get chemin handler)`. Sans route à elle, une requête `OPTIONS` sur un chemin connu reçoit `204` avec l'en-tête `Allow` : les méthodes que le chemin accepte.

Un chemin peut aussi ouvrir un WebSocket : `on_ws(app "/chat/:nom" chat)`, dont le handler reçoit les événements de chaque socket (voir [WebSocket](/docs/websocket)).

**Une route par méthode et par chemin.** Deux routes pour la même méthode et le même chemin empêchent l'application de se charger, avec les deux endroits : `facile check`, `facile dev` et `facile serve` disent `deux routes répondent à GET /utilisateurs/:nom : l'une est écrite en app.ry:6, l'autre en app.ry:8`. Les noms des paramètres ne comptent pas (`/utilisateurs/:id` est `/utilisateurs/:nom`), ni une barre oblique finale ; les routes de `resource`, de `mount`, d'`auth.accounts` et d'`admin_panel` comptent comme les autres. `on_any` à côté d'`on_get`, et `on_head` à côté d'`on_get`, sont d'autres routes : la route de la méthode demandée répond d'abord.

## Paramètres de chemin

```rythme
fn produit(req) = "Produit numéro {req.params.id}"

fn fichier(req) = "Chemin demandé : {req.params.chemin}"

app("Exemple")
  |> on_get("/produits/:id" produit)
  |> on_get("/fichiers/*chemin" fichier)
```

- `:nom` capture un segment ; sa valeur est un texte (`parse_int(req.params.id)` pour un nombre) ;
- `*nom` capture la fin du chemin, barres obliques comprises, et peut être vide : `/fichiers`, `/fichiers/` et `/fichiers/a/b.txt` répondent tous, avec `""`, `""` et `"a/b.txt"` ;
- `/a/b/` et `/a/b` sont la même route.

Les chemins sans paramètre sont trouvés dans une table de hachage ; les autres sont comparés segment par segment, dans l'ordre de déclaration.

## Groupes : `mount`

Une application peut en contenir une autre sous un préfixe, avec ses propres middlewares :

```rythme
admin = app("Admin")
  |> on_get("/" tableau_de_bord)
  |> on_get("/commandes" commandes)
  |> middleware(mw.basic_auth("admin" unwrap_or(env("ADMIN_MDP") "secret")))

app("Boutique")
  |> on_get("/" accueil)
  |> mount("/admin" admin)
```

Les routes de `admin` deviennent `/admin` et `/admin/commandes`, et seules elles passent par son authentification : ses middlewares gardent `/admin` et tout ce qui est dessous (`/admin/...`), pas `/administrateurs`. C'est ainsi qu'on met toute une partie d'un site derrière un mot de passe ou un jeton.

## Des middlewares pour une seule route

Chaque fonction `on_*`, et `route`, prend un dernier argument : les middlewares de cette route seulement. Ce sont des fonctions `fn(req next)` écrites en Rythme, ou des middlewares de `mw`, dans une liste (ou un seul) :

```rythme
fn admins_seulement(req next) = match req.cookie("role")
  Some("admin") -> next(req)
  _ -> problem(403 "réservé aux admins")
end

app("Boutique")
  |> on_get("/" accueil)
  |> on_get("/stats" stats [admins_seulement])
  |> on_post("/api/commandes" creer [mw.bearer(jeton) mw.rate_limit(30)])
  |> on_post("/paiements" payer [mw.idempotency()])
```

`/stats` passe par `admins_seulement`, les autres routes non. Les middlewares de l'application passent d'abord, puis ceux de la route, dans leur ordre. Ceux de `mw` passent avant tout, comme toujours, pour la route que vise la requête : `POST /api/commandes` demande le jeton, `GET /api/commandes` (une autre route) non.

Un middleware se place à trois endroits :

| Où | S'écrit | Passe pour |
|---|---|---|
| Toute l'application | `middleware(app m)` | toutes les requêtes : les routes, les fichiers statiques, les chemins sans route |
| Un groupe | `middleware(groupe m)`, puis `mount(app "/prefixe" groupe)` | ce qui est sous le préfixe |
| Une route | `on_get(app chemin handler [m])` | cette route |

`mw.logger()`, `mw.compress()`, `mw.request_id()`, `mw.timing()`, `mw.etag()` et `mw.shield()` sont des interrupteurs de toute l'application : Facile les refuse sur une seule route et dit où les mettre.

## Fichiers statiques

```rythme
app("Site") |> assets("/static" "public")
```

`public/css/site.css` est servi à `/static/css/site.css`. En production, chaque fichier est lu une fois, compressé en gzip, avec un `ETag` (réponse `304` quand le navigateur l'a déjà) et `Cache-Control` ; un nom qui contient une empreinte (`app.4f3a9c1e.js`) est gardé un an. En développement, les fichiers sont relus à chaque requête.

- **Les fichiers cachés ne sont jamais servis.** Un fichier ou un dossier dont le nom commence par un point (`public/.env`, `public/.git/config`, `public/docs/.htpasswd`) répond `404`, quels que soient les middlewares. La seule exception est `.well-known/`, directement dans le dossier servi : là où les outils de certificats, `security.txt` et les liens d'applications sont cherchés.
- **Un fichier HTML peut exécuter ses propres scripts.** Derrière le bouclier (ou `mw.security_headers`), la politique interdit les scripts en ligne ; un fichier `.html` d'un dossier servi reçoit la même politique avec l'empreinte de chaque `<script>` qu'il écrit lui-même : il marche tel qu'il est écrit, et rien d'autre en ligne ne peut s'exécuter (voir [Sécurité](/docs/security#la-content-security-policy)).
- **Les middlewares de l'application voient les fichiers** : une barrière écrite en Rythme les garde aussi (voir [Middlewares](/docs/middlewares#fichiers-statiques-404-et-405)).

Pour un fichier dont le chemin vient de la requête, `send_file` prend le dossier où il doit rester, et le traite de la même façon (`..` et les fichiers cachés répondent `404`) :

```rythme
fn piece_jointe(req) = send_file(req.params.chemin {root: "envois"})

app("Site") |> on_get("/pieces/*chemin" piece_jointe [auth.login_required])
```

## Pages introuvables et erreurs

```rythme
fn introuvable(req) = page({title: "Introuvable" status: 404} [h1("Cette page n'existe pas")])

fn en_cas_d_erreur(req message) = page({title: "Oups" status: 500} [h1("Une erreur est survenue")])

app("Site")
  |> not_found(introuvable)
  |> on_error(en_cas_d_erreur)
```

Sans `not_found`, Facile répond une page 404 sobre (ou du JSON si le client n'accepte pas le HTML). Une méthode non prévue sur un chemin connu donne `405` avec l'en-tête `Allow` (et `OPTIONS` donne `204` avec le même en-tête). En développement, une erreur d'exécution affiche le message complet de Rythme ; en production, une page courte.

## Au démarrage

```rythme
fn remplir() = if db.count(taches) > 0 then Ok([]) else db.insert_all(taches [{titre: "Bienvenue"} {titre: "Lire la documentation"}])

app("Tâches") |> models([taches]) |> on_start(remplir)
```

`on_start` est appelé **une fois**, avant que les workers ne commencent à servir. Quand il renvoie `Err(...)`, le serveur ne démarre pas : `facile serve` dit `` `on_start` a renvoyé `Err` : ... `` avec ce que contient l'erreur, et se termine sur un statut autre que 0 (sur Heroku, le dyno s'arrête et le journal dit pourquoi). Une erreur pendant qu'il s'exécute fait de même. `facile check` ne l'exécute pas.

Le serveur ne démarre pas non plus quand son port est pris : `le port 3000 est déjà pris : un autre programme (ou un autre facile) l'écoute`, dit avant de toucher à la base. Les workers d'un serveur se partagent le port ; un second serveur sur le même port, de Facile ou d'un autre programme, est refusé.

## Réglages

```rythme
app("Boutique") |> settings({port: 8080 workers: 4 quiet: true client_ip: :cloudflare})
```

| Réglage | Effet | Par défaut |
|---|---|---|
| `port` | le port d'écoute, quand ni `--port` ni `PORT` ne le disent | `3000` |
| `workers` | le nombre de workers, quand ni `--workers` ni `WEB_CONCURRENCY` ne le disent | un par cœur |
| `quiet` | `true` : pas de ligne de démarrage, et pas de journal des requêtes même avec `mw.logger()` | `false` |
| `client_ip` | où lire l'adresse du client (voir [Sécurité](/docs/security)) | la connexion ; sur Heroku, son routeur |
| `cache` | `false` : pas de cache des réponses pures | `true` |
| `body_limit` | le plus gros corps que le serveur lit, en octets | 8 Mio |
| `lang` | la langue des pages et des messages de Facile (voir [La langue](#la-langue)) | l'anglais, sauf si l'environnement dit autre chose |
| `theme` | `true`, `:light` ou `:dark` : le thème intégré sur toutes les pages (voir [Vues](/docs/views#le-theme-integre)) | pas de thème |
| `secret`, `previous_secret` | la clé qui signe les sessions et les connexions, et celles qu'elle remplace (voir [Authentification](/docs/authentication#la-cle)) | `APP_KEY`, `APP_KEY_PREVIOUS` |
| `session_ttl` | la durée d'une session, en secondes | 30 jours |
| `tls` | `{cert key}` : le serveur parle HTTPS et HTTP/2 lui-même ; aussi `http2`, `http3`, `redirect`, `challenges` (voir [Déployer](/docs/deploy#https-sans-proxy)) | HTTP simple ; `TLS_CERT` et `TLS_KEY` l'emportent |

Les réglages que lit Facile sont vérifiés quand ils sont écrits : une valeur fausse empêche l'application de se charger, et dit quoi écrire.

Le port est choisi dans cet ordre : l'option `--port`, la variable `PORT`, `settings(app {port: ...})`, puis 3000. Ce que l'hébergeur fixe l'emporte toujours sur ce que l'application a écrit.

Vos propres réglages se lisent avec `env(nom)` de Rythme, qui donne `Some(texte)` ou `None` :

```rythme
nom_du_site = unwrap_or(env("NOM_DU_SITE") "Mon site")
```

Pendant le développement, écrivez-les dans un **fichier `.env`** à côté de `app.ry` : `facile dev`, `serve`, `check`, `test`, `routes`, `doctor`, les générateurs et les commandes `db:` le lisent au démarrage.

```sh
# .env
PORT=8080
NOM_DU_SITE="Ma boutique"
export API_JETON='0123456789abcdef0123'
```

Un `CLE=valeur` par ligne ; `#` commence un commentaire ; `export` est permis ; les valeurs peuvent être entre guillemets. Une variable que l'environnement a déjà **garde sa valeur** : en production ce sont les réglages de l'hébergeur qui comptent, pas le fichier. `facile new` met `.env` dans `.gitignore`, et écrit `.env.example`, la liste des réglages à copier : gardez les secrets hors de Git.

### La langue

Tous les textes que Facile écrit lui-même, ses pages 404 et 500 par défaut, les pages d'`auth.accounts` et du panneau d'administration, ses erreurs JSON (`{"error": "introuvable"}`), ses messages dans le terminal, et le `lang` des pages qui n'en donnent pas, suivent une règle :

1. `settings(app {lang: "fr"})`, quand l'application le dit ;
2. sinon `--lang fr` sur la ligne de commande ;
3. sinon la locale de l'environnement : `RYTHME_LANG`, puis `LC_ALL`, `LC_MESSAGES`, `LANG`, `LANGUAGE` (`fr_FR.UTF-8` est le français) ;
4. sinon **l'anglais**.

Un conteneur (Docker, Heroku) n'a pas de locale : sans `lang`, une application y répond en anglais, quelle que soit la langue de la machine où elle a été écrite. Les textes de Facile sont en anglais et en français ; une autre langue (`es`, `de`...) est écrite dans le `lang` des pages, et les textes de Facile sont alors en anglais.
