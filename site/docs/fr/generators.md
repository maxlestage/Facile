# Générateurs

`facile make:*` écrit le code que vous écririez à la main (un modèle, son API REST, une page, une migration, un test, les comptes, un panneau d'administration) et ajoute ses lignes à `app.ry`. Le code généré est du Rythme ordinaire : lisez-le, changez-le, il est à vous.

| Commande | Écrit | Ajoute à `app.ry` |
|---|---|---|
| `facile make:model Post title:string body:text` | `models/post.ry` | `use models/post`, `post.posts` dans `models([...])` |
| `facile make:api Post title:string` | le modèle, et `tests/posts_api_test.ry` | aussi `resource("/api/posts" post.posts)` |
| `facile make:page about` | `pages/about.ry`, `tests/about_test.ry` | `use pages/about`, `on_get("/about" about.show)` |
| `facile make:migration add_slug` | `migrations/0001_add_slug.ry` | `migrations("migrations")` |
| `facile make:test checkout` | `tests/checkout_test.ry` | rien |
| `facile make:auth` | `tests/accounts_test.ry` | `auth.accounts()` |
| `facile make:admin Post Comment` | rien | les modèles dans `admin_panel({models: [...]})` |

`make:model` prend aussi `--api` (comme `make:api`) et `--admin` (le modèle va dans le [panneau d'administration](/docs/admin)). `facile make` liste les générateurs.

Lancez-les dans le dossier de l'application. Ils suivent trois règles :

- **Un générateur n'écrase jamais un fichier.** Générer deux fois le même modèle est une erreur, et rien n'est écrit.
- **Ce qu'il écrit est formaté** comme `rythme fmt` le formate ; un `app.ry` qui était formaté le reste, un autre garde sa mise en page.
- **L'application est chargée ensuite**, comme `facile check` la charge : les lignes ne sont gardées que si elle se charge encore, et qu'elle a la nouvelle route.

## Modèles et champs

```sh
facile make:api Post title:string body:text published:bool "views:int?" slug:string:unique --admin
```

écrit `models/post.ry` :

```rythme
## The posts: a table of the database (`posts`), also sent and received as JSON.
posts = model("posts" {
  title: field(:text {required: true max: 255})
  body: field(:text {required: true})
  published: field(:bool {default: false})
  views: :int
  slug: field(:text {required: true unique: true max: 255})
})
```

ajoute ces lignes à `app.ry` :

```rythme
use models/post

app("Blog")
  |> nuage("data")
  |> models([post.posts])
  |> resource("/api/posts" post.posts)
  |> admin_panel({models: [post.posts]})
```

et écrit un test qui crée une ligne par `POST /api/posts`, la liste, et vérifie qu'une ligne sans ses champs obligatoires est refusée.

Les champs s'écrivent `nom:genre`, après l'`id` et les dates que tout modèle a :

| Genre | Champ |
|---|---|
| `string` | `:text`, 255 caractères au plus : une ligne de texte |
| `text` | `:text`, de n'importe quelle longueur |
| `int` (`integer`, `i64`) | `:int` |
| `float` (`number`, `f64`) | `:float` |
| `bool` (`boolean`) | `:bool`, `false` par défaut |
| `date`, `datetime`, `time` | `:date`, `:datetime`, `:time` |
| `json` | `:json` |
| `uuid` | `:uuid`, fait pour une nouvelle ligne qui n'en donne pas |
| `binary` (`bytes`, `blob`) | `:binary`, des octets écrits en Base64 |
| `belongs_to` | `author:belongs_to` donne `author: belongs_to("authors")` |

Un champ est `required`, sauf si un `?` suit son genre (entre guillemets dans votre shell : `"views:int?"`). `:unique` et `:index` ajoutent ces règles (`slug:string:unique`, `"code:string?:index"`). Les règles que vous ajoutez ensuite à la main (`min`, `max`, `email`, `one_of`, `default`) sont dans [ORM](/docs/orm#modeles).

Les noms s'écrivent en `snake_case` (`BlogPost` et `blog-post` donnent tous deux `blog_post`), la table et le chemin de l'API au pluriel anglais (`posts`, `categories`, `blog_posts`). Un modèle se trouve sous `post.posts` : le nom de son fichier, puis celui de sa table. `User` est refusé : les utilisateurs sont ceux de `facile make:auth`, et leur modèle est `auth.users`.

## Pages

`facile make:page pricing` écrit une page rendue par le serveur, servie sur `/pricing`, avec un test qui la demande :

```rythme
## `GET /pricing`, rendered on the server with its SEO tags.
fn show(req) = page({title: "Pricing" description: "Pricing." theme: true} main([
  h1("Pricing")
  p("Edit pages/pricing.ry.")
]))
```

`pricing_plans` est servie sur `/pricing-plans`. Voir [Vues et SEO](/docs/views).

## Migrations

`facile make:migration add_slug` écrit la migration suivante du dossier `migrations/`, et ajoute `migrations("migrations")` à l'application la première fois :

```rythme
# migrations/0003_add_slug.ry
fn migrate_add_slug()
  # db.update_where(post.posts |> where(:slug None) {slug: "to-come"})?
  Ok("nothing to change yet")
end

migration(3 "add_slug" migrate_add_slug)
```

Sa version suit celles des migrations que l'application a déjà (celles du dossier, et celles listées dans `app.ry`). Écrivez ses étapes : du SQL dans un texte, un modèle, une fonction, un enregistrement avec une étape par base (voir [ORM](/docs/orm#migrations)). Un fichier qui a besoin d'un modèle utilise le fichier qui le définit : `use ../models/post`, puis `post.posts`.

> Chaque fichier de `migrations/` a ses propres noms de premier niveau : deux migrations peuvent définir une fonction du même nom (`fn up()`). Un fichier voit aussi les noms de premier niveau d'`app.ry`, et ne peut pas redéfinir l'un d'eux : le générateur nomme la fonction d'après la migration (`migrate_add_slug`), un nom qu'aucune application n'a.

## Tests

`facile make:test checkout` écrit `tests/checkout_test.ry`, un test qui demande sa page d'accueil à l'application, en mémoire :

```rythme
test "checkout"
  response = client.get("/")
  assert_eq(response.status 200)
end
```

`facile test` le lance. Voir [Tests](/docs/testing).

## Les comptes et le panneau d'administration

`facile make:auth` active les [comptes](/docs/authentication) : inscription, connexion, mots de passe oubliés et codes à deux facteurs, sur `/register`, `/login`, `/account`... Il écrit aussi un test qui connecte un utilisateur avec `client.login`.

`facile make:admin Post Comment` met des modèles dans le [panneau d'administration](/docs/admin), sur `/admin` : il les ajoute à `admin_panel({models: [...]})`, et ajoute cette ligne quand l'application n'a pas encore de panneau. `facile make:admin auth.users` y liste les utilisateurs des comptes.

## Quand app.ry est écrit autrement

Les générateurs ajoutent leurs lignes `use` après les autres lignes `use` (ou en haut), et leurs autres lignes à **l'expression par laquelle `app.ry` se termine**, comme des étapes de son enchaînement :

```rythme
app("Blog")
  |> models([post.posts])                    # la liste reçoit les nouveaux modèles
  |> resource("/api/posts" post.posts)       # une nouvelle API va après les autres
  |> on_get("/" home)                        # une nouvelle page après les autres routes
  |> middleware(mw.shield())
```

Une ligne va après la dernière ligne de son genre, ou à la fin. Cela marche pour une application écrite sur une ligne, construite par une fonction, ou choisie par un `match`. Quand cela ne marche pas (les lignes n'atteindraient pas l'application, ou `app.ry` ne se chargerait plus), `app.ry` est laissé tel quel, les fichiers restent, et la commande affiche les lignes à ajouter vous-même :

```text
✓ pages/about.ry
✓ tests/about_test.ry
facile: les fichiers sont écrits, mais app.ry n'a pas pu recevoir leurs lignes (il est laissé tel quel). Ajoutez-les vous-même, les lignes `use` en haut et les autres à l'application :
    use pages/about
    |> on_get("/about" about.show)
```

Un `app.ry` qui avait déjà des erreurs reçoit les lignes sans la vérification, et la commande le dit.

## Ensuite

- [Tests](/docs/testing) : ce qu'utilisent les tests générés.
- [ORM](/docs/orm) : les modèles, les règles de leurs champs, les migrations.
- [La commande facile](/docs/cli) : toutes les commandes.
