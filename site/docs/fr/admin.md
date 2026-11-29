# Panneau d'administration

`admin_panel(app {models: [...]})` donne à vos modèles un panneau d'administration, comme l'admin de Django : un tableau de bord, des listes avec recherche, tri, filtres et pages, et des formulaires pour créer, modifier et supprimer des lignes. Il est fait à partir des champs des modèles : il n'y a rien d'autre à écrire.

```rythme
taches = model("taches" {
  titre: field(:text {required: true max: 120})
  fait: field(:bool {default: false})
})

app("Tâches")
  |> admin_panel({models: [taches]})    # http://localhost:3000/admin
```

Lancez `facile dev`, ouvrez `/admin` : la table est créée, et le panneau vous laisse entrer parce que vous êtes sur la machine du serveur (voir [Qui entre](#qui-entre)).

## Les pages

| Route | Page |
|---|---|
| `GET /admin` | chaque modèle, avec son nombre de lignes |
| `GET /admin/<table>` | les lignes, 25 par page |
| `GET/POST /admin/<table>/new` | crée une ligne |
| `GET/POST /admin/<table>/:id` | modifie une ligne |
| `GET/POST /admin/<table>/:id/delete` | supprime une ligne, après une confirmation |

La liste lit son adresse :

| Paramètre | Effet |
|---|---|
| `?q=lait` | les lignes où un champ texte contient `lait`, quelle que soit la casse (`É` trouve `é`) ; `%` et `_` sont des caractères comme les autres |
| `?sort=titre`, `&dir=desc` | triées selon un champ (les en-têtes du tableau sont ces liens) ; selon la clé sans lui |
| `?fait=true`, `?fait=false` | les lignes où un champ booléen est vrai, ou faux : les filtres montrés au-dessus du tableau, un par champ booléen |
| `?page=2` | les lignes suivantes ; une page après la dernière est la dernière |

Ils se combinent (`?q=lait&fait=false&sort=titre&dir=desc&page=2`), et les liens de la page gardent les autres quand l'un change. Les lignes de même valeur gardent l'ordre de leurs clés, un champ vide vient avant les autres et les textes sont triés octet par octet : la même liste sort de chaque [base de données](/docs/orm).

Les pages sont rendues sur le serveur avec les vues de Facile et le [thème intégré](/docs/views), en anglais ou en français : elles suivent `settings(app {lang: "fr"})`. Chacune est envoyée `noindex`, avec une Content-Security-Policy à elle (le thème, les quelques règles des pages par leur empreinte, des formulaires qui s'envoient au site ; aucun script) et `Cache-Control: no-store`, et est calculée à chaque requête : le [cache des réponses pures](/docs/requests) n'en garde jamais. `facile routes` liste les routes ; `api_docs` les laisse hors de la documentation de l'API.

`admin_panel` appartient à l'application servie : une application montée dans une autre avec `mount` ne l'apporte pas.

Dans une application rendue installable par [`pwa`](/docs/views), les pages du panneau viennent toujours du réseau : le service worker n'en garde aucune copie.

## Les formulaires

Chaque champ reçoit le contrôle de sa sorte et de ses règles :

| Champ | Dans le formulaire |
|---|---|
| `:text` avec un `max` de 255 ou moins | une ligne de texte, avec `minlength` et `maxlength` |
| `:text` sans `max`, ou avec un plus long | une zone de texte : il peut tenir plusieurs lignes |
| `field(:text {email: true})` | un champ d'adresse e-mail |
| un champ avec `one_of: [...]` | une liste de ses valeurs |
| `:int`, `:float` | un champ numérique, avec `min` et `max` |
| `:bool` | une case à cocher |
| `:date` | un champ de date |
| `:datetime` | un texte comme `2026-10-19T08:30:00Z` |
| `:time` | un champ d'heure, à la seconde |
| `:uuid` | une ligne de texte qui prend un UUID ; laissé vide dans une nouvelle ligne, un champ `required` est fait |
| `:binary` | une zone de texte qui contient les octets en Base64 |
| `:json` | une zone de texte qui contient du JSON, montré sur plusieurs lignes |
| `belongs_to("projets")` | la liste des projets (leur id et leur premier champ texte) quand `projets` est l'un des modèles du panneau et a 200 lignes ou moins ; un champ pour l'id sinon (un nombre, ou une ligne de texte quand les id de `projets` sont des textes ou des UUID) |

Un champ `required` est obligatoire dans le navigateur aussi. Une nouvelle ligne commence avec le `default` de ses champs ; un champ laissé vide est enregistré vide.

Ce qui est envoyé est vérifié **par les règles des champs, comme `db.insert` et `db.update` le vérifient** : un formulaire invalide revient (statut `422`) avec ce qui a été saisi, et chaque message sous son champ (`est obligatoire`, `doit valoir au plus 120 caractères`, `est déjà pris`...). Rien n'est écrit tant que tout n'est pas juste.

Certains champs ne sont pas aux formulaires :

- la clé `id` et les dates `created_at` et `updated_at` sont montrées, jamais modifiées ; le formulaire d'une **nouvelle** ligne d'un modèle avec `{id: :text}` demande son id, vérifié comme un champ (`est obligatoire`, `est déjà pris`), et un UUID est fait ;
- **un champ dont le nom contient `password`, `secret` ou `token`** (`password_hash`, `api_token`, `client_secret`...) n'est jamais montré : ce n'est pas une colonne des listes, il ne peut être ni cherché, ni trié, ni filtré, et il n'est pas dans les formulaires. Modifier une ligne le laisse comme il était. Un modèle qui *exige* un tel champ ne peut pas recevoir de nouvelles lignes depuis le panneau : le formulaire le dit, et la ligne est faite par votre code.

Une ligne à laquelle d'autres appartiennent (`belongs_to`, avec `on_delete: :restrict`) n'est pas supprimée : la page dit quelles lignes la retiennent (statut `409`). Avec `:cascade` ou `:set_null` elles la suivent, comme avec `db.delete`.

Les formulaires envoyés par un autre site sont refusés (`403`), comme [`mw.csrf`](/docs/security) les refuse, avec ou sans le bouclier.

## Qui entre

Par défaut :

- **avec des [comptes](/docs/authentication)** (`auth.accounts`), les utilisateurs dont `admin` est vrai. Les visiteurs sont envoyés à la page de connexion et reviennent ensuite (un programme qui ne demande pas une page reçoit `401`) ; les autres utilisateurs reçoivent `403` ;
- **sans comptes**, seulement pendant que vous développez (`facile dev`), et seulement les requêtes qui viennent de la machine du serveur sans avoir été relayées par un proxy. En production (`facile serve`) personne n'entre, et une ligne le dit au démarrage du serveur.

`allow` en décide autrement : une fonction à vous qui reçoit la requête et donne `true` ou `false`.

```rythme
fn equipe(req) = match req.user()
  Some(utilisateur) -> utilisateur.email.ends_with("@example.com")
  None -> false
end

app("Boutique")
  |> auth.accounts()
  |> admin_panel({models: [produits commandes] allow: equipe})
```

Avec `allow`, la règle par défaut ne s'applique plus : un administrateur que la fonction refuse n'entre pas, et cette machine n'entre pas parce qu'elle est cette machine. Avec des comptes, un visiteur que la fonction refuse est d'abord envoyé à la page de connexion ; tout autre qu'elle refuse reçoit `403`. Une fonction qui donne autre chose que `true` ou `false` arrête la requête sur une erreur.

## Les utilisateurs

Les utilisateurs des [comptes](/docs/authentication) sont un modèle aussi :

```rythme
app("Boutique")
  |> auth.accounts({admins: ["moi@example.com"]})
  |> admin_panel({models: [produits auth.users]})
```

`/admin/users` les liste, et leur formulaire permet à un administrateur de changer un nom ou une adresse, de **rendre quelqu'un administrateur** (la case `Admin`), ou de supprimer un compte. `auth.users` ne connaît pas les colonnes du hachage du mot de passe, du secret à deux facteurs et de la version des sessions : le panneau ne les montre jamais, et enregistrer un utilisateur laisse le mot de passe et les connexions comme ils étaient.

- Une adresse est gardée comme les comptes la gardent, en minuscules.
- La case `Two factor` ne peut qu'être décochée ici (pour un utilisateur qui a perdu son téléphone) : activer les codes demande un secret, que seul l'utilisateur fabrique, depuis sa page de compte.
- Un utilisateur créé dans le panneau n'a pas de mot de passe : son propriétaire en choisit un avec la page de mot de passe oublié.

## Les options

```rythme
app("Boutique") |> admin_panel({
  models: [produits commandes auth.users]
  path: "/arriere-boutique"
  title: "Arrière-boutique"
  per_page: 50
  allow: equipe
})
```

| Option | Par défaut |
|---|---|
| `models: [produits commandes]` | aucun : les modèles que le panneau gère, chacun entier (un modèle, pas une requête faite à partir de lui avec `where` ou `limit`). Leurs tables sont créées au démarrage du serveur, comme avec `models(app [...])` |
| `path: "/arriere-boutique"` | `/admin` |
| `title: "Arrière-boutique"` | `Admin` : le titre des pages |
| `per_page: 50` | 25 lignes par page de liste, de 1 à 500 |
| `allow: fn(req) ...` | la règle de [Qui entre](#qui-entre) |

Les options sont vérifiées quand l'application est écrite : une option inconnue, ou de la mauvaise sorte, arrête `facile check` avec ce qu'il faut écrire à la place. `admin_panel` s'appelle une fois, avec tous ses modèles.

Les noms montrés sont faits à partir des vôtres : la table `articles_de_blog` a pour titre `Articles de blog`, le champ `date_limite` a pour étiquette `Date limite`, et `projet: belongs_to("projets")` a pour étiquette `Projet`.

## Pour aller plus loin

- [Authentification](/docs/authentication) : les comptes et les administrateurs.
- [ORM](/docs/orm) : les modèles, les sortes et les règles de leurs champs.
- [Exploitation](/docs/operations) : documentation de l'API, bilan de santé et métriques.
