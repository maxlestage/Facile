# Îlots WebAssembly

Un **îlot** est un composant interactif écrit en Rythme. Le serveur calcule sa première vue et l'envoie en HTML (rapide à afficher, lisible par les moteurs de recherche) ; puis l'interpréteur Rythme, **compilé en WebAssembly**, le fait vivre dans le navigateur. Le reste de la page n'envoie aucun code.

## Un composant

Un composant est un fichier de `client/` qui se termine par `component = {name init update view}` :

```rythme
# client/compteur.ry

fn init(props) = {n: props.depart}

fn update(etat message) = match message
  :plus -> {..etat n: etat.n + 1}
  :moins -> {..etat n: etat.n - 1}
end

fn view(etat) = div({class: "compteur"} [
  button({on_click: :moins} "−")
  strong([etat.n])
  button({on_click: :plus} "+")
])

component = {name: "compteur" init update view}
```

C'est l'architecture d'Elm : un **état** (une valeur), des **messages**, `update` qui calcule le nouvel état, `view` qui le montre. Rien ne change en place.

## Le placer dans une page

```rythme
use client/compteur

fn accueil(req) = page({title: "Compteur"} [
  h1("Un compteur")
  island(compteur.component {depart: 10})
])
```

`island(composant props)` appelle `init(props)` et `view` sur le serveur, et pose un élément `<facile-island>` avec les props en JSON. Dans le navigateur, `facile.js` charge `facile.wasm` (une fois pour toute la page, mis en cache), le fichier du composant, et prend la main quand l'îlot va devenir visible.

## Les événements

| Attribut | Message donné à `update` |
|---|---|
| `on_click: :plus` | `:plus` |
| `on_input: Saisie` | `Saisie(texte)` : la fonction reçoit la valeur du champ |
| `on_change: Choix` | `Choix(valeur)` (une case à cocher donne `"true"` ou `"false"`) |
| `on_submit: Envoyer` | `Envoyer` ; avec une fonction, elle reçoit les champs du formulaire en enregistrement |
| `on_keydown: Touche` | `Touche("Enter")` |

Les messages peuvent être des symboles, des listes, ou les valeurs d'un type à vous :

```rythme
type Message = Saisie(texte) | Ajouter | Retirer(id)
```

Après chaque message, Facile compare la nouvelle vue à l'ancienne et ne change dans la page que ce qui a changé.

## Les effets

`init` et `update` peuvent demander des effets au navigateur avec `with_effects(etat effets)`, où `effets` est une liste. Le résultat d'un effet revient à `update` comme un message.

```rythme
type Message = Chargees(resultat) | Ajouter | Ajoutee(resultat) | Tic

fn init(props) = with_effects({taches: [] erreur: None} [fetch_json("/api/taches" Chargees)])

fn update(etat message) = match message
  Chargees(Ok(taches)) -> {..etat taches: taches}
  Chargees(Err(e)) -> {..etat erreur: Some(e)}
  Ajouter -> with_effects(etat [send_json(:post "/api/taches" {titre: "Nouvelle"} Ajoutee)])
  Ajoutee(Ok(t)) -> {..etat taches: [t] + etat.taches}
  Ajoutee(Err(e)) -> {..etat erreur: Some(e)}
  Tic -> with_effects(etat [after(1000 Tic)])
end
```

| Effet | Ce qu'il fait |
|---|---|
| `fetch_json(url F)` | `GET` ; puis `F(Ok(valeur))` ou `F(Err(message))` |
| `send_json(:post url corps F)` | `POST`, `PUT`, `PATCH`, `DELETE` avec un corps JSON |
| `after(ms message)` | le message après ce délai |
| `save(cle valeur)` | garde une valeur dans le navigateur (`localStorage`) |
| `load(cle F)` | `F(Some(valeur))` ou `F(None)` |
| `navigate(url)` | va sur une autre page |
| `focus("#champ")` | met le focus sur un élément |
| `ws_open(url F)` | ouvre le WebSocket de l'îlot ; puis `F({type text code reason})` à chaque événement |
| `ws_send(message)` | envoie un message sur ce socket : un texte tel quel, toute autre valeur en JSON |
| `ws_close()` | le ferme pour de bon |

Sur le serveur, au premier rendu, les effets sont ignorés : seul l'état compte.

## Vivre sur un socket

Avec `ws_open`, un îlot reçoit ce que le serveur envoie, quand il l'envoie : les messages d'une discussion, un prix qui bouge, une notification. Chaque événement du socket arrive à `update` par la fonction donnée à `ws_open`, sous la forme d'un enregistrement `{type text code reason}` où `type` vaut `:open`, `:message` ou `:close` :

```rythme
# client/discussion.ry
type Message = Socket(event) | Saisie(texte) | Envoyer

fn init(props) = with_effects({lignes: [] saisie: "" en_ligne: false} [ws_open("/chat/{props.nom}" Socket)])

fn update(etat message) = match message
  Socket(event) -> match event.type
    :open -> {..etat en_ligne: true}
    :message -> {..etat lignes: etat.lignes + [event.text]}
    _ -> {..etat en_ligne: false}
  end
  Saisie(texte) -> {..etat saisie: texte}
  Envoyer -> with_effects({..etat saisie: ""} [ws_send(etat.saisie)])
end

fn view(etat) = div([
  p(if etat.en_ligne then "en ligne" else "connexion…")
  ul(etat.lignes.map(fn(ligne) = li(ligne)))
  form({on_submit: Envoyer} [
    h("input" {name: "message" value: etat.saisie on_input: Saisie})
    button("Envoyer")
  ])
])

component = {name: "discussion" init update view}
```

- L'adresse est un chemin du site (`"/chat/ada"`, ouvert en `wss://` quand la page est venue par `https://`) ou une adresse `ws://` ou `wss://` entière.
- Une connexion qui tombe est **rouverte toute seule**, en attendant plus longtemps à chaque fois (environ 1 s, 2 s, 4 s... jusqu'à 30 s) : l'îlot reçoit `:close` (avec le `code` et la `reason`), puis `:open` quand il est revenu. `ws_close()` ferme pour de bon.
- Un `ws_send` avant l'ouverture du socket n'est pas perdu : le message part à l'ouverture. Un message JSON se lit avec `parse_json(event.text)`.
- Un îlot a un socket : un nouveau `ws_open` ferme le premier.

Le côté serveur (`on_ws`, les salons, qui peut se connecter) est sur la page [WebSocket](/docs/websocket).

## Ce qui tourne dans le navigateur

Un composant s'exécute dans le même Rythme que le serveur : les mêmes fonctions de la bibliothèque, les vues, les effets, et `evaluate(code)` (qui lance un programme Rythme à part : c'est ainsi que fonctionne l'essai de la page d'accueil). Ce qui n'a de sens que sur le serveur (`db`, les routes) n'y est pas : `facile check` le signale avant de lancer quoi que ce soit.

Un composant tient en un fichier. Le module WebAssembly pèse environ 1 Mo compressé : c'est l'interpréteur complet de Rythme, avec ses messages d'erreur en six langues, chargé une fois et gardé en cache.
