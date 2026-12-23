# Vues et SEO

Une vue se construit avec des fonctions qui portent le nom des éléments HTML. Le serveur la rend en HTML fini.

## Les éléments

```rythme
fn carte(produit) = article({class: "carte"} [
  img({src: produit.image alt: produit.nom loading: "lazy"})
  h2(produit.nom)
  p({class: ["prix" if produit.promo then "promo" else ()]} ["{produit.prix} €"])
  a({href: "/produits/{produit.id}"} "Voir")
])
```

- `tag()`, `tag(enfants)`, `tag(attributs)`, `tag(attributs enfants)` ; un texte seul est un enfant (`h2("Titre")`) ;
- un seul enfant n'a pas besoin de liste : `div({class: "carte"} h3(nom))`. Une espace sépare les arguments : dans `page({title: "Accueil"} [h1("Bonjour")])` la liste est le deuxième, alors que `xs[0]`, sans espace, est un index ;
- les enfants sont des textes, des vues, des nombres, et des listes (aplaties) ; `()` et `None` ne donnent rien ;
- un attribut `true` s'écrit seul (`disabled`), `false` ou `()` ne s'écrit pas, une liste de classes est jointe, un enregistrement `style: {color: "red"}` devient du CSS ;
- les textes sont **toujours échappés** : `raw("<b>...</b>")` écrit du HTML tel quel (seulement le vôtre) ;
- `h("input" {...})` donne n'importe quel élément ; les éléments courants ont leur fonction (`div`, `span`, `p`, `a`, `h1`...`h6`, `ul`, `ol`, `li`, `nav`, `header`, `footer`, `main`, `section`, `article`, `aside`, `button`, `img`, `form`, `label`, `table`...).

Une vue n'est qu'une valeur : une fonction peut en renvoyer, une liste peut en contenir, `map` en produit.

## Des pages complètes

```rythme
fn accueil(req) = page({
  title: "Boutique — accueil"
  description: "Des produits faits main."
  lang: "fr"
  url: "https://boutique.fr/"
  image: "https://boutique.fr/og.png"
  css: ["/static/site.css"]
  js: ["/static/site.js"]
  json_ld: {"@context": "https://schema.org" "@type": "Store" name: "Boutique"}
  alternates: {fr: "/" en: "/en/"}
} [
  header(nav(a({href: "/"} "Accueil")))
  main([h1("Bienvenue")])
])
```

`page` écrit tout le `<head>` : titre, description, URL canonique, Open Graph, carte Twitter, JSON-LD, `hreflang`, icône, feuilles de style. Elle ajoute la feuille de style de base de Facile (`base_css: false` pour s'en passer) et le script des îlots quand la page en contient. Réglages utiles aussi : `icon: "/favicon.svg"` (celle de Facile sans lui), `noindex: true` et `nofollow: true` pour tenir une page hors des moteurs de recherche (ou `robots: "..."` écrit à la main), `theme_color`, `manifest`, `head: [...]`, `body_class`, `status`.

Un réglage que `page` ne connaît pas arrête la page avec le plus proche : `` `twiter` n'est pas un réglage de `page` : vouliez-vous dire `twitter` ? `` (une erreur dans un handler est dite par la réponse, en développement ; dans une page faite au chargement de l'application, par `facile check`).

### Moteurs de recherche et réseaux sociaux

```rythme
fn article(req) = page({
  title: "Notre chaise en chêne"
  description: "En chêne massif, faite pour durer cinquante ans."
  url: "/fr/blog/chaise-en-chene"
  image: "/images/chaise.jpg"
  type: "article"
  alternates: {en: "/blog/oak-chair" fr: "/fr/blog/chaise-en-chene"}
} [h1("Notre chaise en chêne")])

app("Acme")
  |> on_get("/fr/blog/chaise-en-chene" article)
  |> settings({title_template: "%s · Acme" base_url: "https://acme.example" site_name: "Acme" locale: "fr_FR" twitter: "@acme"})
```

| Réglage | Écrit |
|---|---|
| `title` | `<title>`, `og:title`, `twitter:title` |
| `description` | `<meta name="description">`, `og:description`, `twitter:description` |
| `url` (ou `canonical`) | `<link rel="canonical">`, `og:url` |
| `image` | `og:image`, `twitter:image`, et une grande carte Twitter |
| `type` | `og:type` (`"website"` sans lui ; `"article"`, `"product"`...) |
| `site_name` | `og:site_name` |
| `locale` | `og:locale` (`"fr_FR"`, `"en_US"`) |
| `twitter` | `twitter:site` : le compte du site (`"@acme"` ; le `@` est ajouté s'il manque) |
| `title_template` | le `<title>`, avec `%s` remplacé par le titre de la page : `"%s · Acme"` donne `Notre chaise en chêne · Acme` ; Open Graph et Twitter gardent le titre seul. `title_template: false` laisse une page sans lui |
| `base_url` | l'adresse du site : l'URL canonique, l'image et les adresses d'`alternates` qui sont des chemins deviennent absolues (`https://acme.example/fr/blog/chaise-en-chene`) ; une adresse entière reste telle quelle |
| `alternates`, `json_ld`, `noindex`, `nofollow`, `robots` | `hreflang`, données structurées, `<meta name="robots">` |

`title_template`, `base_url`, `site_name`, `locale` et `twitter` donnés à `settings(app {...})` sont ceux de chaque page ; une page qui en donne un dit autre chose pour elle-même. Une valeur fausse (un modèle sans `%s`, un `base_url` qui n'est pas une adresse `http://` ou `https://`) est dite quand elle est écrite.

### Du CSS dans la page : `style`

```rythme
fn accueil(req) = page({title: "Acme" theme: true style: ":root \{ --accent: #e11d48; --radius: 6px }"} [h1("Acme")])
```

`style:` (un texte, ou une liste de textes) est écrit dans un `<style>` de l'en-tête, après les feuilles de style, pour quelques règles d'une page ; une feuille de style pour tout le site est mieux servie en fichier (`css: ["/static/site.css"]`), gardée par les navigateurs d'une page à l'autre. Dans un texte de Rythme une accolade s'écrit `\{`. Le CSS ne peut pas contenir `</style`.

## Le thème intégré

```rythme
fn accueil(req) = page({title: "Acme" description: "Des meubles, simplement." theme: true} [
  section({class: "hero"} [
    h1("Des meubles, simplement")
    p("Du chêne, de l'acier et un peu de Rythme.")
    div({class: "row" style: {"justify-content": "center"}} [
      a({class: "button" href: "/boutique"} ["Voir la boutique"])
      a({class: "button ghost" href: "/a-propos"} ["À propos"])
    ])
  ])
  div({class: "grid"} [
    div({class: "card"} [h3("Chaises") p({class: "muted"} "Dès 49 €")])
    div({class: "card"} [h3("Tables") p({class: "muted"} "Dès 199 €")])
    div({class: "card"} [h3("Lampes") p({class: "muted"} "Dès 29 €")])
  ])
])
```

`theme: true` donne à la page un petit thème (environ 4 ko) : une typographie lisible, des boutons, des formulaires, des tableaux, et un mode clair ou sombre qui suit les réglages du système du visiteur. Le HTML simple est déjà agréable, et quelques classes couvrent les mises en page courantes :

| Classe ou élément | Aspect |
|---|---|
| `header`, `nav`, `footer` | une rangée d'éléments ; l'en-tête a une bordure en bas, le pied une bordure en haut |
| `.hero` | une grande introduction centrée, pour le haut d'une page d'accueil |
| `.card` | une boîte avec une bordure et des coins arrondis |
| `.grid` | une grille qui s'adapte : autant de colonnes qu'il en tient (au moins 15rem chacune) |
| `.row` | des éléments côte à côte, qui passent à la ligne sur les petits écrans |
| `.stack` | des enfants espacés verticalement |
| `.center` | un texte centré |
| `.muted` | un texte gris, secondaire |
| `button`, `.button` | un bouton arrondi de la couleur d'accent ; `.button` donne cet aspect à un lien |
| `.ghost` | un bouton transparent avec une bordure, pour les actions secondaires |
| `input`, `select`, `textarea`, `label` | des champs sur toute la largeur, avec un anneau au focus |
| `table` | sur toute la largeur, avec des lignes entre les rangées |

- `theme: :light` et `theme: :dark` choisissent le mode à la place du visiteur.
- `settings(app {theme: true})` (ou `:light`, `:dark`) met le thème sur toutes les pages de l'application ; une page en sort avec `theme: false`.
- Tout autre nom (`theme: "sepia"`) est le vôtre : il s'écrit dans `<html data-theme="sepia">` pour vos feuilles de style, comme avant.

Le thème est éteint par défaut : une page qui ne demande rien garde la feuille de style de base. Il est servi comme une feuille de style à part, à la place de celle de base, sous un nom qui change avec son contenu (`/_facile/theme.983e097bc8.css`) : les navigateurs la chargent une fois et la gardent un an. `/_facile/theme.css` donne le même fichier sous un nom qui ne change pas.

### Changer les couleurs

Le thème repose sur des variables CSS. Écrivez les vôtres par-dessus dans votre propre feuille de style, que `page` relie après le thème :

```css
/* public/site.css, reliée avec `css: ["/static/site.css"]` */
:root { --accent: #e11d48; --radius: 6px; }
```

| Variable | Rôle |
|---|---|
| `--bg`, `--fg` | les couleurs du fond et du texte |
| `--muted` | le texte secondaire |
| `--line` | les bordures |
| `--card` | le fond des cartes, des champs et des blocs de code |
| `--accent`, `--accent-fg` | les boutons et les liens, et le texte des boutons |
| `--radius` | le rayon des coins des cartes |
| `--font`, `--mono` | les polices du texte et du code |

Le mode sombre redéfinit `--bg`, `--fg`, `--muted`, `--line`, `--card` et `--accent`.

## Des changements de page plus rapides

Trois réglages donnent au passage d'une page du site à la suivante l'allure d'une application, sans JavaScript à écrire :

```rythme
fn mise_en_page(titre contenu) = page({
  title: titre
  transitions: true  # la page suivante apparaît en fondu, comme dans une application
  prefetch: :hover   # et se charge pendant que le pointeur est sur son lien
} contenu)
```

- `transitions: true` : le navigateur passe d'une page à la suivante en fondu, et un élément qui porte le même `view-transition-name` (CSS) sur les deux pages glisse vers sa nouvelle place (l'API View Transitions). Rien ne se passe dans les navigateurs qui ne l'ont pas, ni pour les visiteurs qui préfèrent moins de mouvement.
- `prefetch: :hover` : la page vers laquelle mène un lien se charge pendant que le pointeur est dessus (ou que le lien a le focus), et s'affiche aussitôt au clic. `:press` attend l'appui, `:visible` charge les liens dès qu'ils sont à l'écran. Seulement les liens du site ; ceux qui portent `rel="nofollow"` ou `download`, ou qui sont dans un élément `data-no-prefetch`, sont laissés tranquilles.
- `prerender: :hover` (ou `:press`, `:visible`) : la même chose, avec la page suivante exécutée et dessinée en arrière-plan là où le navigateur le peut (Chrome, Edge). À garder pour les pages sans effet de bord à leur chargement.

Les pages chargées ainsi sont souvent déjà dans le cache des réponses pures de Facile : un préchargement ne coûte presque rien au serveur.

## Une application installable (PWA)

Une ligne rend l'application installable sur les téléphones et les ordinateurs, et utilisable hors ligne :

```rythme
app("Tâches")
  |> on_get("/" accueil)
  |> pwa({name: "Mes tâches" short_name: "Tâches" theme_color: "#6d4aff" background_color: "#0b0b12"})
```

- Le serveur sert le manifeste à `/manifest.webmanifest` et un service worker à `/sw.js` ; chaque `page` les relie, avec la couleur du thème, le titre de l'écran d'accueil et l'icône pour Apple, et enregistre le worker. Une page s'en passe avec `pwa: false`.
- Hors ligne : la page de départ, les feuilles de style de Facile, les icônes, et le moteur des îlots avec vos composants quand l'application en a (avec le module 3D quand un composant dessine une [scène](/docs/3d)), sont téléchargés à l'installation. Les pages viennent d'abord du réseau, puis du cache quand le réseau manque (la page de départ quand la page n'a jamais été visitée) ; les autres fichiers viennent du cache aussitôt et sont rafraîchis derrière. Les API REST de `resource`, le bilan de santé, les métriques, le [panneau d'administration](/docs/admin) et les pages des [comptes](/docs/authentication) (`/login`, `/register`, `/account`, le lien de réinitialisation... sous leur `prefix`) viennent toujours du réseau : aucune copie n'en est gardée.
- Une nouvelle version de l'application (un autre Facile, un autre manifeste, une feuille de style ou un script des dossiers servis qui a changé) remplace les anciens caches.
- Sans icônes, celles de Facile sont utilisées. Les vôtres (au moins un PNG de 192×192 et un de 512×512 parmi vos fichiers statiques) : `icons: [{src: "/static/icon-192.png" sizes: "192x192"} {src: "/static/icon-512.png" sizes: "512x512"} {src: "/static/icon-maskable.png" sizes: "512x512" purpose: :maskable}]`.
- Pendant le développement, le worker sert les fichiers autres que les pages depuis son cache et les rafraîchit derrière : une feuille de style que vous venez de changer apparaît au deuxième rechargement (ou cochez *Update on reload* dans les outils de développement du navigateur).
- Les navigateurs n'installent qu'une application servie en HTTPS (ou sur `localhost`). Sur un téléphone, ouvrez le site, puis *Sur l'écran d'accueil* (le menu de partage de Safari) ou *Installer l'application* (le menu de Chrome).

| Option | Effet |
|---|---|
| `name`, `short_name`, `description` | le nom (celui de l'application sans lui), le nom sous l'icône, ce qu'elle fait |
| `theme_color`, `background_color` | la couleur de la barre d'état, et celle de l'écran montré pendant le démarrage |
| `icons: [{src sizes type purpose}]` | les icônes ; un PNG `180x180`, sans coins transparents, est celui de l'écran d'accueil d'un iPhone (sinon, le plus grand) ; `type` se lit dans le nom du fichier, `purpose` vaut `:any` ou `:maskable` |
| `start_url` | la page qu'ouvre l'icône (`"/"` sans elle) |
| `display` | `:standalone` (sans elle), `:fullscreen`, `"minimal-ui"` ou `:browser` |
| `scope`, `id`, `orientation`, `lang`, `dir`, `categories: [...]` | les autres champs du manifeste |
| `shortcuts: [{name url short_name description icons}]` | les pages qu'ouvre un appui long sur l'icône ; `name` et `url` sont obligatoires |
| `screenshots: [{src sizes type form_factor label}]` | les images de la fenêtre d'installation ; `src` et `sizes` sont obligatoires, `form_factor` vaut `:narrow` (un téléphone) ou `:wide` (un ordinateur) |
| `offline` | la page montrée quand une page n'a jamais été visitée et que le réseau manque (la page de départ sans elle) |
| `precache: [...]` | d'autres adresses à télécharger à l'installation (votre feuille de style, une police) ; chacune doit exister : un fichier manquant annule l'installation |
| `network_only: [...]` | d'autres débuts de chemin qui passent toujours par le réseau |

Un site en plusieurs langues écrit la langue dans la page de départ comme un paramètre de route, `start_url: "/:lang/"` : chaque langue a alors son manifeste (`/fr/manifest.webmanifest`), relié par les pages dont `lang` vaut `fr`, et l'application installée s'ouvre dans la langue de la page depuis laquelle elle a été installée.

## La Content-Security-Policy d'une page

Avec `mw.shield()` ou `mw.security_headers()`, chaque réponse part avec une Content-Security-Policy qui ne laisse s'exécuter que les scripts du site : rien d'écrit dans une page, rien d'un autre site. Ce que `page` écrit elle-même (les règles de spéculation de `prefetch` et `prerender`, l'enregistrement du service worker) est autorisé **par son empreinte SHA-256, dans la politique de cette page seulement** :

| Permis | Bloqué |
|---|---|
| les fichiers de votre site (`/static/site.js`, images, polices) | les scripts d'autres sites |
| ce que `page` écrit pour ses réglages, et les `<script>` que vous écrivez dans `head: [...]`, par leur empreinte | tout autre script en ligne, même glissé dans la page |
| le WebAssembly de vos îlots | les gestionnaires d'événements en ligne comme `onclick="..."` |

Même si un attaquant parvenait à glisser du HTML dans une page, son script ne s'exécuterait pas. Les autres réponses gardent la politique écrite une fois pour toutes, et une page qui n'écrit rien en ligne ne coûte rien de plus.

**Les styles.** La politique du bouclier permet les styles en ligne (`style-src 'self' 'unsafe-inline'`) : les attributs `style` qu'écrit une vue (`div({style: {color: "red"}} ...)`), ceux que changent les îlots, et les `<style>` des modèles et du HTML `raw` marchent tels quels. Le CSS ne peut pas exécuter de code ; ce qu'un attaquant pourrait glisser est du texte échappé. Une politique plus stricte (`mw.shield({csp: "...; style-src 'self'; style-src-attr 'unsafe-inline'; ..."})`, comme l'écrit Paquets) reçoit, dans chaque page, l'empreinte de chaque `<style>` que `page` écrit elle-même (`style:`, `transitions`, ceux de `head: [...]`) ; un `<style>` écrit ailleurs est alors bloqué.

Un script à vous dans le head d'une page est autorisé de la même façon (seulement le vôtre : `raw` ne sert jamais à ce qu'un visiteur a écrit) :

```rythme
fn accueil(req) = page({title: "Accueil" head: [raw("<script>document.documentElement.classList.add('js')</script>")]} [
  h1("Bonjour")
])
```

Pour utiliser un fichier d'un autre site, le plus simple est de le télécharger parmi vos fichiers statiques. S'il vous faut vraiment une autre source, `with_csp` l'ajoute à la politique d'une réponse, directive par directive :

```rythme
fn accueil(req) = page({title: "Accueil" css: ["https://fonts.googleapis.com/css2?family=Inter"]} [h1("Bonjour")])
  |> with_csp("style-src https://fonts.googleapis.com; font-src https://fonts.gstatic.com")
```

La suite dans [Sécurité](/docs/security).

## Markdown

```rythme
guide = unwrap_or(read("docs/guide.md") "")

fn page_guide(req) = page({title: "Guide"} markdown(guide))
```

`markdown(texte)` rend titres (avec ancres), emphase, code (le code Rythme est coloré), liens, images, listes, citations et tableaux. Le HTML écrit dans le texte est affiché comme du texte. `toc(texte)` donne la liste des titres pour une table des matières, `highlight(code)` colore du code Rythme.

> Un fichier lu au premier niveau de l'application (`guide = read(...)`) est lu **une fois**, au démarrage : les pages qui l'affichent restent pures et profitent du cache.

## Des modèles dans des fichiers

Les vues sont des fonctions de Rythme. Des pages déjà écrites dans le langage de Jinja, ou écrites par quelqu'un qui le connaît, peuvent rester des fichiers : `template(nom valeurs)` rend un fichier du dossier `templates/`, à côté d'`app.ry`, avec [minijinja](https://docs.rs/minijinja), le langage de Jinja.

```text
app.ry
templates/
  base.html
  taches.html
  parties/tache.html
```

```html
<!-- templates/base.html -->
<!doctype html>
<html lang="fr">
<head><title>{% block title %}{{ titre }}{% endblock %} · Tâches</title></head>
<body>{% block body %}{% endblock %}</body>
</html>
```

```html
<!-- templates/taches.html -->
{% extends "base.html" %}
{% block body %}
<h1>{{ titre }} ({{ taches|length }})</h1>
<ul>
{% for tache in taches %}  <li>{% include "parties/tache.html" %}</li>
{% endfor %}</ul>
{% endblock %}
```

```html
<!-- templates/parties/tache.html -->
{{ loop.index }}. {{ tache.titre }}{% if tache.faite %} ✓{% endif %}
```

```rythme
taches = model("taches" {titre: :text faite: field(:bool {default: false})})

fn liste(req) = template("taches.html" {titre: "Tâches" taches: db.all(taches)})

app("Tâches") |> models([taches]) |> on_get("/taches" liste)
```

- **Le langage** est celui de Jinja : `{{ valeur }}`, `{% for %}` (avec `loop.index`, `loop.first`...), `{% if %}`, `{% set %}`, des filtres (`upper`, `length`, `join`, `default`, `replace`...), `{% extends %}` et `{% block %}`, `{% include %}`, `{% macro %}` et `{% import %}`. Les noms sont ceux des fichiers, depuis `templates/` : `"parties/tache.html"`.
- **Les valeurs** sont un enregistrement : des textes, des nombres, `true` et `false` (écrits `True` et `False`, comme dans Jinja), des listes, des enregistrements (`tache.titre`), `Some(x)` est `x`, `None` est rien (`{% if note is none %}`). Une vue donnée est écrite en HTML : `template("carte.html" {badge: strong("admin")})`.
- **Échappées.** Dans les fichiers dont le nom finit par `.html`, `.htm` ou `.xml`, chaque valeur est échappée (`<`, `>`, `&`, les guillemets, `/`) : `"<script>"` est affiché, jamais exécuté. `{{ html|safe }}` écrit tel quel du HTML de confiance. Les autres fichiers (`.txt`) sont écrits tels quels.
- **Le résultat est une vue.** Un handler qui la renvoie répond du HTML (`text/html`) ; une page peut la contenir, et lui donne alors son `<head>`, son SEO et sa Content-Security-Policy : `page({title: "Tâches"} [template("parties/liste.html" {taches: lignes})])`. Un document entier écrit par un modèle et renvoyé par un handler reçoit la politique du bouclier telle quelle : gardez ses scripts dans des fichiers d'`assets`.
- **Lus une fois.** Chaque fichier de `templates/`, sous-dossiers compris, est lu et compilé au chargement de l'application ; les workers les partagent. Une erreur du langage arrête `facile check`, `facile serve` et `facile dev` avec le fichier et la ligne (`templates/base.html, ligne 2 : syntax error: ...`). Une erreur pendant qu'une page est faite (le champ d'une valeur indéfinie, un nom qui n'est pas un fichier) répond `500` avec le fichier et la ligne. `facile dev` redémarre quand un fichier de `templates/` change, est ajouté ou supprimé.
- **Gardées comme toute page.** Le rendu ne lit aucun fichier : une page faite d'un modèle est gardée par le [cache des réponses pures](/docs/requests) quand ses valeurs viennent du chemin et de la requête seulement, et calculée à chaque requête quand elles viennent de la requête, de la session, de la base ou de l'horloge, comme toute réponse.

Comme dans Jinja, le dernier retour à la ligne d'un fichier n'est pas écrit ; un fichier qui n'est pas du texte UTF-8 (une image rangée là) est laissé de côté. minijinja est dans `facile` par défaut (la fonctionnalité `templates`, environ 1,4 Mo du binaire) ; un `facile` compilé avec `--no-default-features` sans elle ne lit aucun dossier, et `template` dit comment l'installer.
