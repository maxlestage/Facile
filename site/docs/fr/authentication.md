# Authentification

Les sessions et les comptes sont intégrés. Une **session** garde quelques valeurs pour un visiteur, dans un cookie signé ou sur le serveur. Les **comptes** ajoutent, en une ligne, les pages pour s'inscrire, se connecter, se déconnecter, choisir un nouveau mot de passe et activer les codes à deux facteurs, et disent à vos handlers qui est connecté.

```rythme
fn tableau(req)
  utilisateur = unwrap(req.user())
  page({title: "Tableau de bord" theme: true} h1("Bonjour {utilisateur.name}"))
end

app("Tâches")
  |> auth.accounts({name: "Mes tâches" admins: ["moi@example.com"]})
  |> on_get("/tableau" tableau [auth.login_required])
```

C'est tout : `/register`, `/login` et les autres existent, `/tableau` envoie les visiteurs à la page de connexion et les ramène, et `req.user()` est l'utilisateur.

## Les sessions

`req.session()` est l'enregistrement gardé pour le visiteur, ou `{}` ; `with_session(reponse enregistrement)` l'écrit ; `clear_session(reponse)` y met fin.

```rythme
fn ajouter_au_panier(req)
  session = req.session()
  panier = unwrap_or(get(session "panier") []) + [req.params.id]
  redirect("/panier") |> with_session({..session panier: panier})
end

fn panier(req) = json(unwrap_or(get(req.session() "panier") []))

fn vider_le_panier(req) = redirect("/panier") |> clear_session()
```

`with_session` remplace tout l'enregistrement : écrivez `{..session panier: panier}` pour garder ce qui y était.

La session voyage dans un cookie, `facile_session`, qui contient l'enregistrement lui-même, en JSON, **signé** avec HMAC-SHA256 : le visiteur peut le lire, pas le changer. Un cookie modifié, expiré, ou signé avec une autre clé n'est pas une session : `req.session()` donne `{}`. Rien n'est gardé sur le serveur : chaque worker, et chaque serveur s'il y en a plusieurs, lit la même session.

| | |
|---|---|
| Le cookie | `HttpOnly`, `SameSite=Lax` (`Strict` sous `mw.shield({preset: :strict})`), `Secure` en production, `Path=/` |
| Sa durée | 30 jours, écrite dans le cookie et signée avec lui : `settings(app {session_ttl: 86400})` pour un jour |
| Ce qu'elle contient | ce que contient du JSON : des enregistrements, des listes, des textes, des nombres, `true` et `false`, `None`. Un symbole revient en texte |
| Sa taille | 3 800 octets au plus, signature comprise (les navigateurs refusent les cookies plus gros) : gardez-y des identifiants, et le reste dans la base |
| Son secret | aucun : elle est signée, pas chiffrée. N'y mettez jamais un secret |

Une réponse qui lit la session, ou l'écrit, est calculée à chaque requête : elle n'est jamais gardée par le [cache des réponses pures](/docs/requests).

### Des sessions gardées sur le serveur

```rythme
app("Boutique") |> settings({session: {store: :kv ttl: 86400}})
```

Avec `store: :kv`, l'enregistrement est gardé sur le serveur, dans le [stockage clé-valeur](/docs/orm#le-stockage-cle-valeur) de l'application, et le cookie `facile_session` ne contient qu'un id tiré au hasard de 128 bits, signé. Rien d'autre ne change dans le code : `req.session()`, `with_session` et `clear_session` sont les mêmes.

| | Dans le cookie (`:cookie`, par défaut) | Sur le serveur (`:kv`) |
|---|---|---|
| Ce que le visiteur garde | l'enregistrement, signé | un id tiré au hasard, signé |
| Le visiteur peut-il la lire | oui : n'y mettez jamais un secret | non |
| Sa taille | 3 800 octets au plus | 1 Mo au plus |
| `clear_session` | supprime le cookie | supprime le cookie et l'enregistrement : une copie du cookie n'ouvre plus rien |
| Plusieurs serveurs | lisent la même session, avec la même clé | lisent la même session quand ils partagent la base |
| Ce qu'elle coûte | rien sur le serveur | une lecture du stockage par requête qui lit la session, une écriture par `with_session` |

- **Où sont les enregistrements** : dans le stockage de la base de l'application, sous `facile:session:` suivi de l'id : la mémoire du serveur avec `memory://` (partagée par ses workers, perdue quand il s'arrête), Redis, un serveur Nuage DB, ou la table `facile_kv` de SQLite, PostgreSQL, MySQL, MongoDB ou d'un dossier Nuage DB. Chacun expire avec la session (`ttl`, en secondes, 30 jours sans lui ; `session_ttl` dit la même chose).
- **L'id reste** d'un `with_session` au suivant. À une connexion, donnez au visiteur un nouvel id : `with_session(res {utilisateur: id} {renew: true})` supprime l'enregistrement de l'ancien id et écrit la session sous un nouveau, pour qu'un id connu avant la connexion (posé par quelqu'un d'autre, par exemple) n'ouvre plus rien après elle.
- **Les connexions d'[`auth.accounts`](#les-comptes)** y sont gardées aussi : voir [Déconnecté partout](#deconnecte-partout).
- Changer `store` met fin aux sessions écrites de l'autre façon : les visiteurs repartent de `{}`, et se reconnectent.

### La clé

Les sessions, les connexions et les liens de réinitialisation sont signés avec une seule clé : la variable d'environnement `APP_KEY`, de 32 octets ou plus.

```sh
openssl rand -base64 48      # une clé
APP_KEY=... facile serve     # ou dans le fichier `.env` à côté d'app.ry, ou dans les réglages de votre hébergeur
```

- **Sans `APP_KEY`**, une clé est tirée au hasard au démarrage du serveur, et une ligne le dit, en développement comme en production : les sessions et les connexions cessent alors de marcher à chaque redémarrage, et les secrets à deux facteurs ne peuvent plus être lus. Sous `facile dev`, la clé est gardée d'un rechargement à l'autre : changer un fichier ne déconnecte personne.
- **Tous les serveurs** d'une même application ont besoin de la même clé.
- **Pour en changer**, donnez la nouvelle à `APP_KEY` et l'ancienne à `APP_KEY_PREVIOUS` (plusieurs anciennes clés : séparées par des virgules) aussi longtemps que les anciennes sessions peuvent durer : ce que l'ancienne clé a signé est encore lu, ce qui est signé maintenant l'est avec la nouvelle.
- La clé peut aussi s'écrire dans l'application, lue là où vous la gardez : `settings(app {secret: cle previous_secret: [ancienne_cle]})`. Le réglage l'emporte sur la variable.
- Une clé de moins de 32 octets est refusée, avec un message qui dit comment en faire une.

## Les comptes

```rythme
app("Tâches") |> auth.accounts()
```

| Route | Page |
|---|---|
| `GET/POST /register` | crée un compte (nom, e-mail, mot de passe deux fois), puis connecte |
| `GET/POST /login` | connecte, puis va à `?next=` (un chemin du site seulement) ou à l'accueil |
| `POST /logout` | déconnecte |
| `GET/POST /forgot-password` | envoie un lien pour choisir un nouveau mot de passe |
| `GET/POST /reset-password?token=…` | choisit le nouveau mot de passe |
| `GET /account` | le compte : les codes à deux facteurs, la déconnexion |
| `GET/POST /two-factor` | le code demandé après le mot de passe, une fois les codes à deux facteurs activés |

Les pages sont rendues sur le serveur avec les vues de Facile et le [thème intégré](/docs/views), en anglais ou en français : elles suivent `settings(app {lang: "fr"})`. Chacune est envoyée en `noindex`, avec sa propre Content-Security-Policy (le thème, les quelques règles des pages par leur empreinte, des formulaires qui s'envoient au site ; aucun script) et `Cache-Control: no-store`, et dit au navigateur de ne donner son adresse à aucune autre page (`<meta name="referrer" content="no-referrer">` : l'adresse d'une page de réinitialisation contient son lien). Les champs sont vérifiés, et un formulaire invalide revient (statut `422`) avec ce qui a été saisi, sauf les mots de passe, et une erreur sous chaque champ. `facile routes` liste les routes ; `api_docs` les laisse hors de la documentation de l'API.

`auth.accounts` appartient à l'application qui est servie : une application montée dans une autre avec `mount` ne l'apporte pas.

### Dans les handlers

`req.user()` est l'utilisateur connecté, `Some({id email name admin two_factor created_at updated_at})`, ou `None` pour un visiteur :

```rythme
fn bonjour(req) = match req.user()
  Some(utilisateur) -> "Bonjour {utilisateur.name}"
  None -> "Bonjour, qui que vous soyez"
end
```

Le cookie de connexion est vérifié et la ligne de l'utilisateur est lue une fois par requête, quel que soit le nombre d'appels de `req.user()`. Une réponse qui demande l'utilisateur n'est jamais gardée par le cache des réponses pures.

### Protéger des routes

Deux middlewares, pour une route, un groupe ou toute l'application :

```rythme
gestion = app("Gestion")
  |> on_get("/" stats)
  |> middleware(auth.admin_required)            # un groupe : toutes les routes sous /gestion

app("Tâches")
  |> auth.accounts({admins: ["moi@example.com"]})
  |> on_get("/tableau" tableau [auth.login_required])    # une route
  |> mount("/gestion" gestion)
  # |> middleware(auth.login_required)          # ou toute l'application
```

| Middleware | Un visiteur | Un utilisateur | Un administrateur |
|---|---|---|---|
| `auth.login_required` | la page de connexion, puis retour à la page demandée ; `401` pour un programme | passe | passe |
| `auth.admin_required` | de même | `403` | passe |

Une requête qui demande une page (`Accept: text/html`, ce qu'envoient les navigateurs) est redirigée vers `/login?next=…` ; toute autre (`Accept: application/json`, `curl`) reçoit `401` et `{"error": "connectez-vous d'abord"}`. Autour de toute l'application, les pages où l'on se connecte (`/login`, `/register`, `/forgot-password`, `/reset-password`, `/two-factor`) restent ouvertes, et les fichiers de Facile lui-même aussi (`/_facile/...` : le thème de ces pages). Tout le reste demande une connexion, y compris les fichiers statiques d'`assets` et les chemins sans route : donnez le middleware à un groupe (`mount`) quand une partie du site, ou ses feuilles de style, doit rester publique.

### Les utilisateurs

Les utilisateurs sont des lignes de la table `users`, dans la [base de données](/docs/orm) de l'application. La table est créée au démarrage du serveur (et complétée, si une version suivante ajoute une colonne). `auth.users` est son modèle : interrogez-le comme tout [modèle](/docs/orm).

```rythme
fn administrateurs(req) = auth.users |> where(:admin true) |> order_by(:email) |> db.all

app("Tâches")
  |> auth.accounts()
  |> on_get("/administrateurs" administrateurs [auth.admin_required])
  |> resource("/api/utilisateurs" auth.users [:list :show])
```

| Champ | |
|---|---|
| `id` | la clé |
| `email` | unique, en minuscules : ce avec quoi l'utilisateur se connecte |
| `name` | affiché dans les pages |
| `admin` | `true` pour un administrateur : `auth.admin_required` le laisse passer |
| `two_factor` | `true` quand l'utilisateur a activé les codes à deux facteurs ; remettez-le à `false` pour un utilisateur qui a perdu son téléphone |
| `created_at`, `updated_at` | comme pour tout modèle |

`admin_panel(app {models: [auth.users]})` liste les utilisateurs dans le [panneau d'administration](/docs/admin), où un administrateur rend quelqu'un administrateur.

La table a trois colonnes de plus, que le modèle ne connaît pas : l'empreinte du mot de passe, le secret à deux facteurs (chiffré) et la version des sessions. Aucun enregistrement, aucun JSON, aucun filtre (`?password_hash=…`), aucun tri et aucune recherche faits à partir d'`auth.users` ne peut les lire. `db.sql`, qui exécute le SQL que vous écrivez, le peut.

Les comptes créés par le code passent par les règles de la page d'inscription :

```rythme
fn semer()
  auth.create_user({email: "moi@example.com" name: "Moi" password: unwrap_or(env("MDP_ADMIN") "à changer vite") admin: true})
end

app("Tâches") |> auth.accounts({registration: false}) |> on_start(semer)
```

- `auth.login({email password code})` et `auth.logout()` connectent et déconnectent depuis un handler, pour une API en JSON, avec les règles de la page de connexion.
- `auth.create_user({email name password admin})` donne `Ok(utilisateur)`, ou `Err({status: 422 error fields: {email: "Cette adresse a déjà un compte"}})`.
- `auth.set_password(id mot_de_passe)` (ou `auth.set_password(utilisateur mot_de_passe)`) donne un nouveau mot de passe à l'utilisateur : ses sessions et ses liens de réinitialisation prennent fin.
- `auth.logout_everywhere(utilisateur)` (ou son identifiant) déconnecte l'utilisateur de tous ses appareils, en gardant son mot de passe (voir [Déconnecté partout](#deconnecte-partout)).
- Les adresses de `admins: [...]` sont administrateurs dès qu'elles s'inscrivent ou se connectent. Un autre utilisateur le devient quand son `admin` est posé : `db.update(auth.users id {admin: true})`.
- Une ligne insérée avec `db.insert(auth.users {...})` n'a pas de mot de passe : son propriétaire en choisit un avec la page du mot de passe oublié.

### Les options

```rythme
app("Tâches") |> auth.accounts({
  prefix: "/auth"                 # /auth/login, /auth/register...
  home: "/tableau"                # après la connexion, sans ?next=
  name: "Mes tâches"
  url: env("APP_URL")
  admins: ["moi@example.com"]
  mailer: envoyer_le_lien
})
```

| Option | Par défaut |
|---|---|
| `prefix: "/auth"` | les routes à la racine (`/login`) |
| `home: "/tableau"` | `/`, où vont les utilisateurs après la connexion sans `?next=` |
| `name: "Mes tâches"` | le nom de l'application : le titre des pages, et le nom affiché par les applications d'authentification |
| `url: "https://example.com"` | `APP_URL`, puis le `Host` de la requête : l'adresse écrite dans les liens envoyés par e-mail |
| `secret: cle`, `previous_secret: [ancienne_cle]` | `APP_KEY` et `APP_KEY_PREVIOUS` (voir [La clé](#la-cle)) |
| `registration: false` | les visiteurs peuvent s'inscrire |
| `two_factor: false` | les utilisateurs peuvent activer les codes à deux facteurs |
| `admins: ["moi@example.com"]` | aucun administrateur |
| `session_ttl: 86400` | 30 jours : la durée d'une connexion, en secondes |
| `throttle: {attempts: 5 minutes: 15}` | 5 échecs par compte et par adresse, puis 15 minutes |
| `mailer: fn(lien) ...` | affiche le lien dans le terminal pendant le développement |
| `hasher: :fast_for_tests` | `:argon2id` (voir [Dans les tests](#dans-les-tests)) |

Les options sont vérifiées quand l'application est écrite : une option inconnue, ou de la mauvaise sorte, arrête `facile check` en disant quoi écrire à la place.

### Envoyer l'e-mail de réinitialisation

`mailer` est une fonction à vous, qui reçoit `{url user}` : le lien, valable une heure et une seule fois, et l'utilisateur qui l'a demandé.

```rythme
fn envoyer_le_lien(lien)
  http_post("https://mail.example.com/envoyer" to_json({a: lien.user.email sujet: "Votre nouveau mot de passe" texte: lien.url}))
end

app("Tâches") |> auth.accounts({mailer: envoyer_le_lien url: "https://taches.example.com"})
```

- Sans `mailer`, `facile dev` affiche le lien dans le terminal ; en production rien n'est envoyé, et une ligne sur la sortie d'erreur le dit.
- Donnez `url` (ou posez `APP_URL`) en production : sinon le lien est écrit avec l'en-tête `Host` de la requête, que n'importe qui peut écrire.
- La page du mot de passe oublié répond de la même façon que l'adresse ait un compte ou non, et quand le `mailer` échoue (son erreur va dans le terminal).

### Les codes à deux facteurs

Sur sa page de compte, un utilisateur ajoute la clé affichée à une application d'authentification (Google Authenticator, 1Password, Bitwarden, toute application qui connaît TOTP, RFC 6238 : la clé est aussi un lien, `otpauth://…`, que ces applications ouvrent), puis saisit le code qu'elle montre. Dès lors, chaque connexion demande un code après le mot de passe. Désactiver les codes demande un code aussi. Un administrateur peut les désactiver pour un utilisateur qui a perdu son téléphone : `db.update(auth.users id {two_factor: false})`.

### Déconnecté partout

Un téléphone perdu, un ordinateur partagé : la page du compte a un bouton **Se déconnecter de tous les appareils**, et `auth.logout_everywhere(utilisateur)` fait la même chose depuis le code (une page d'administrateur, un changement d'e-mail) :

```rythme
fn tout_fermer(req) = match auth.logout_everywhere(unwrap(req.user()))
  Ok(_) -> redirect("/login")
  Err(e) -> problem(500 e.error)
end

app("Tâches")
  |> auth.accounts()
  |> on_post("/securite/partout" tout_fermer [auth.login_required])
```

Chaque connexion de l'utilisateur prend fin à sa prochaine requête, sur tous ses appareils : la version de ses sessions change, comme avec un nouveau mot de passe, et son mot de passe reste. `Ok(utilisateur)`, ou `Err({status: 404 ...})` pour un identifiant qui n'est pas un utilisateur.

Avec `settings(app {session: {store: :kv}})`, chaque connexion est aussi gardée dans le stockage clé-valeur : le cookie `facile_user` contient un id tiré au hasard, signé, le stockage contient l'utilisateur qu'il connecte (sous `facile:login:`) et la liste des connexions de chaque utilisateur (sous `facile:logins:`). Se déconnecter supprime la connexion, si bien qu'une copie de son cookie n'ouvre plus rien ; un nouveau mot de passe et `auth.logout_everywhere` les suppriment toutes.

### Comment cela vous protège

- **Les mots de passe** sont hachés avec Argon2id, avec les paramètres de l'OWASP (19 Mio de mémoire, 2 passes), chacun avec son propre sel ; 8 caractères au moins, 1 024 octets au plus. Une adresse sans compte met autant de temps à être refusée qu'un mauvais mot de passe : les temps de réponse ne disent pas quelles adresses ont un compte.
- **Les essais** : les connexions ratées et les demandes de lien de réinitialisation sont comptées par compte et par adresse du client, les mauvais codes à deux facteurs par compte. Après 5 échecs, les essais suivants sont refusés pendant 15 minutes, même les bons : `429`, avec `Retry-After`. Un succès oublie les échecs. L'adresse est celle que donne `req.ip()` : derrière un proxy, réglez [`client_ip`](/docs/security). Les compteurs vivent dans le [stockage clé-valeur](/docs/orm#le-stockage-cle-valeur) de la base de l'application (le stockage d'un serveur Nuage DB, Redis, ou la table `facile_kv` d'une base SQL, de MongoDB ou d'un dossier Nuage DB), sous `facile:throttle:` suivi d'une empreinte (aucune adresse n'y est écrite), et chacun finit avec ses 15 minutes : plusieurs instances derrière un répartiteur de charge qui partagent la base comptent ensemble. Avec `memory://`, ils sont dans la mémoire du serveur, partagés par ses workers, et perdus quand il s'arrête. Une connexion sans échec avant elle coûte une lecture du stockage ; `kv.clear()` oublie les comptes avec le reste.
- **Les connexions** sont des cookies signés (`facile_user` : `HttpOnly`, `SameSite=Lax`, `Secure` en production). Ils contiennent l'identifiant de l'utilisateur et la version de ses sessions, rien d'autre ; avec des sessions gardées sur le serveur, un id tiré au hasard. Changer le mot de passe, ou `auth.logout_everywhere`, met fin à toutes les connexions de l'utilisateur, sur tous ses appareils.
- **Les liens de réinitialisation** sont signés, durent une heure, et ne servent qu'une fois : choisir le nouveau mot de passe met fin au lien avec les sessions.
- **Les secrets à deux facteurs** sont chiffrés dans la base avec XChaCha20-Poly1305, avec une clé dérivée d'`APP_KEY` (pas celle qui signe) et liée à la ligne de l'utilisateur : copié dans une autre ligne, un secret ne s'ouvre pas.
- **Les formulaires** envoyés par un autre site sont refusés (`403`), comme [`mw.csrf`](/docs/security) les refuse, avec ou sans le bouclier. `?next=` ne prend qu'un chemin du site.
- **Les applications installées** : avec [`pwa`](/docs/views), le service worker ne garde aucune copie des pages des comptes (chaque route qu'ajoute `auth.accounts`, par son chemin exact) : elles viennent toujours du réseau, et la page de compte d'un utilisateur n'est donc jamais montrée depuis un cache au suivant. Vos propres pages qui montrent l'utilisateur sont gardées comme toute page, pour quand le réseau manque : listez-les dans `pwa(app {network_only: [...]})` pour les en sortir.
- **Les journaux** : rien n'affiche un mot de passe, une empreinte ou un secret ; en Rust, le `Debug` d'un utilisateur montre `<redacted>` à leur place.

Hacher un mot de passe est lent exprès : des dizaines de millisecondes, pendant lesquelles le worker qui répond ne fait rien d'autre. Les comptes ci-dessus bornent ce qu'une adresse peut demander ; mettez aussi `mw.shield()` (ou `mw.rate_limit`) devant l'application.

### Dans les tests

Les tests écrits en Rythme et lancés par `facile test` n'ont besoin de rien : les mots de passe y sont hachés presque sans travail, et `client.login({email: "ada@example.com"})` connecte un utilisateur sans la page de connexion (voir [Tests](/docs/testing#cookies-sessions-et-connexions)).

Pour des tests qui appellent de l'extérieur un serveur à vous, Argon2id rendrait lente chaque connexion. `hasher: :fast_for_tests` hache presque sans travail :

```rythme
rapide = env("TESTS") == Some("1")

app("Tâches") |> auth.accounts({hasher: if rapide then :fast_for_tests else :argon2id})
```

```sh
TESTS=1 facile dev     # le serveur qu'appellent vos tests
```

Il est refusé en production (`facile serve`) : l'application ne se charge pas, et dit pourquoi. Les empreintes faites avec les vrais paramètres sont encore vérifiées avec lui.

## Ensuite

- [Sécurité](/docs/security) : le bouclier devant chaque requête, et l'adresse du client derrière un proxy.
- [Middlewares](/docs/middlewares) : les vôtres, pour une route, un groupe ou l'application.
- [Panneau d'administration](/docs/admin) : les utilisateurs, et vos modèles, gérés dans le navigateur par les administrateurs.
- [ORM](/docs/orm) : interroger `auth.users`.
