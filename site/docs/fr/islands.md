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

Rythme a sa propre fonction `update` (`update(enregistrement clé défaut fonction)`, pour les enregistrements et les dictionnaires). Dans le fichier d'un composant, `update` est celle du composant : `facile check` n'en dit rien.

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
| `save(cle valeur)` | garde une valeur dans le navigateur (`localStorage` ; `{storage: :session}` pour le `sessionStorage` de l'onglet) |
| `load(cle F)` | `F(Some(valeur))` ou `F(None)` |
| `navigate(url)` | va sur une autre page ; `navigate(url {reload: false})` change l'adresse sans en charger une (voir [Une application dans un îlot](#une-application-dans-un-ilot)) |
| `location(F)` | suit l'adresse de la page : `F({path query hash url})` maintenant, et à chaque changement fait sans charger de page |
| `focus("#champ")` | met le focus sur un élément |
| `ws_open(url F)` | ouvre le WebSocket de l'îlot ; puis `F({type text code reason})` à chaque événement |
| `ws_send(message)` | envoie un message sur ce socket : un texte tel quel, toute autre valeur en JSON |
| `ws_close()` | le ferme pour de bon |
| `sse_open(url F options)` | écoute des Server-Sent Events ; puis `F({type event data id})` à chaque événement (`{events: ["paid"]}` pour les événements qui ont un nom) |
| `sse_close()` | arrête l'écoute |
| `query(cle url F options)` | des données partagées par les îlots de la page, sous une clé : `F(Ok(valeur))` tout de suite quand la page les a, puis à chaque fois qu'elles changent (voir [Partager des données](#partager-des-donnees-entre-les-ilots)) |
| `mutate(:post url corps F options)` | envoie un changement comme `send_json`, puis cherche à nouveau les requêtes nommées par `{invalidates: [...]}` |
| `invalidate(cles)` | cherche à nouveau les requêtes dont la clé commence par une clé (ou l'une d'une liste) |
| `set_query(cle valeur)` | remplace tout de suite les données d'une requête, dans tous les îlots qui les montrent |
| `drop_query(cle)` | l'îlot cesse de montrer les données d'une clé |
| `watch(cle F)` | suit une valeur gardée par `save` : `F(Some(valeur))` ou `F(None)` maintenant, puis à chaque enregistrement (voir [Un état gardé dans le navigateur](#un-etat-garde-dans-le-navigateur)) |
| `browser.save(collection enregistrement F)`, `browser.find`, `browser.all`, `browser.watch`, `browser.delete`, `browser.clear` | des enregistrements gardés dans le navigateur, dans IndexedDB (voir [Des enregistrements gardés dans le navigateur](#des-enregistrements-gardes-dans-le-navigateur)) |
| `push3d(id impulsion)` | pousse un corps de la scène 3D de l'îlot (voir [La 3D dans un îlot](/docs/3d)) |

Sur le serveur, au premier rendu, les effets sont ignorés : seul l'état compte.

Rythme lit d'abord ce qui est entre parenthèses ou crochets comme s'il y avait des virgules : là, une liste d'un seul élément juste après une valeur est un index de cette valeur (`etat [x]` est `etat[x]`). Dès qu'autre chose entre les mêmes parenthèses est écrit sans virgule (`f(a b)`, un enregistrement de deux champs), il lit tout sans virgules, et la liste est l'argument suivant. Ainsi `with_effects(etat, [navigate("/fini")])` demande sa virgule, et `with_effects(etat [after(500 Tic)])` non : `rythme fmt` garde la virgule là où elle est nécessaire et l'enlève ailleurs. `facile check` signale une liste lue comme un index (ici aussi parce que `with_effects` recevrait 1 argument au lieu de 2).

## Partager des données entre les îlots

Chaque îlot a son état. Quand deux îlots montrent les mêmes données (une liste et le nombre de ses lignes, un panier et son compteur), `query` leur en donne un seul exemplaire, gardé dans la page sous une **clé** : une seule requête pour tous les îlots qui demandent cette clé, et la même valeur partout.

```rythme
# client/taches.ry
type Message = Chargees(resultat) | Saisie(texte) | Ajouter | Ajoutee(resultat)

fn init(props) = with_effects({taches: [] saisie: "" erreur: ""} [query("taches" "/api/taches" Chargees)])

fn update(etat message) = match message
  Chargees(Ok(taches)) -> {..etat taches: taches erreur: ""}
  Chargees(Err(e)) -> {..etat erreur: e}
  Saisie(texte) -> {..etat saisie: texte}
  Ajouter -> with_effects({..etat saisie: ""} [mutate(:post "/api/taches" {titre: etat.saisie} Ajoutee {invalidates: ["taches"]})])
  Ajoutee(Ok(_)) -> etat
  Ajoutee(Err(e)) -> {..etat erreur: e}
end

fn view(etat) = section([
  form({on_submit: Ajouter} [
    h("input" {name: "titre" value: etat.saisie on_input: Saisie})
    button("Ajouter")
  ])
  p({class: "erreur"} etat.erreur)
  ul(etat.taches.map(fn(tache) = li(tache.titre)))
])

component = {name: "taches" init update view}
```

```rythme
# client/compte.ry : les mêmes données, sous la même clé, dans un autre îlot.
type Message = Chargees(resultat)

fn init(props) = with_effects({compte: "…"} [query("taches" "/api/taches" Chargees {stale: 30})])

fn update(etat message) = match message
  Chargees(Ok(taches)) -> {compte: "{taches.size}"}
  Chargees(Err(_)) -> {compte: "?"}
end

fn view(etat) = span({class: "badge"} etat.compte)

component = {name: "compte" init update view}
```

Les deux îlots sont dans la page ; le navigateur envoie **un seul** `GET /api/taches`, et tous deux reçoivent `Chargees(Ok(taches))`. Quand le formulaire ajoute une tâche, `mutate` l'envoie ; une fois que le serveur l'a acceptée, les requêtes dont la clé commence par `"taches"` sont cherchées à nouveau, et les deux îlots reçoivent la nouvelle liste. Rien à faire passer d'un îlot à l'autre.

- **La fonction reste.** `Chargees` est appelée à chaque fois que les données de la clé changent : la première réponse, une nouvelle réponse après un changement, `set_query`. Une requête qui échoue donne `Chargees(Err(message))` à tous les îlots qui montrent la clé ; les données déjà là sont gardées.
- **Le cache d'abord.** Un îlot qui demande une clé que la page a déjà (il s'est réveillé plus tard, ou un autre îlot a demandé avant lui) reçoit les données tout de suite, puis la page les cherche à nouveau derrière et prévient tout le monde. Avec `{stale: 30}`, des données de moins de 30 secondes suffisent : pas de requête.
- **Les clés s'écrivent comme des chemins** : `"taches"`, `"taches/7"`, `"utilisateurs/7/articles"`. `invalidate("taches")` et `{invalidates: ["taches"]}` touchent toutes les clés qui commencent par `"taches"` : un préfixe nomme une famille. Seules les requêtes qu'un îlot montre encore sont cherchées à nouveau ; les autres le seront la prochaine fois qu'on les demandera.
- **L'adresse va avec la clé** : une clé, une adresse. Deux listes filtrées autrement sont deux clés (`"taches?fait=true"`).
- **Un îlot montre une clé jusqu'à ce qu'il dise le contraire.** Un îlot qui passe d'une clé à une autre (les pages d'une liste, un filtre) lâche la première, pour ne plus être prévenu à son sujet, ni la faire chercher à nouveau : `[drop_query("taches?page=1") query("taches?page=2" "/api/taches?page=2" Chargees)]`.

| Effet | Pour |
|---|---|
| `query(cle url F)` | montrer des données partagées ; `{stale: secondes}` en quatrième argument les garde ce temps-là sans redemander |
| `mutate(methode url corps F {invalidates: [cles]})` | envoyer un changement (`:post`, `:put`, `:patch`, `:delete`) ; `F(Ok(reponse))` ou `F(Err(message))`, puis les requêtes périmées sont cherchées à nouveau. Un changement qui échoue ne périme rien |
| `invalidate(cles)` | chercher à nouveau maintenant : un bouton « Actualiser », un message d'un [socket](#vivre-sur-un-socket) qui dit que les données ont changé |
| `set_query(cle valeur)` | mettre des données en place tout de suite partout, avant la réponse du serveur : une mise à jour optimiste, suivie du `mutate` qui la rend vraie |
| `drop_query(cle)` | cesser de montrer une clé : cet îlot n'est plus prévenu quand ses données changent |

```rythme
  Actualiser -> with_effects(etat, [invalidate("taches")])
  Ajouter -> with_effects({..etat saisie: ""} [
    set_query("taches" etat.taches + [{id: 0 titre: etat.saisie}])
    mutate(:post "/api/taches" {titre: etat.saisie} Ajoutee {invalidates: ["taches"]})
  ])
```

Les données vivent dans la page : elles partent quand le visiteur la quitte. `fetch_json` et `send_json` restent ce qu'ils étaient, pour des données qu'un seul îlot lit.

## Un état gardé dans le navigateur

`save(cle valeur)` garde une valeur dans le navigateur (`localStorage`, en JSON) ; `load(cle F)` la lit une fois. `watch(cle F)` la **suit** : `F(Some(valeur))` ou `F(None)` maintenant, puis à chaque fois qu'un îlot de la page enregistre cette clé, et à chaque fois qu'un autre onglet du même site le fait. Un panier, un thème, un brouillon : un état partagé par plusieurs îlots, qui survit à la page.

```rythme
# client/panier.ry : le bouton d'une page produit.
type Message = Panier(garde) | Ajouter

fn init(props) = with_effects({articles: [] produit: props.produit} [watch("panier" Panier)])

fn update(etat message) = match message
  Panier(Some(articles)) -> {..etat articles: articles}
  Panier(None) -> {..etat articles: []}
  Ajouter -> with_effects(etat [save("panier" etat.articles + [etat.produit])])
end

fn view(etat) = button({on_click: Ajouter} "Ajouter au panier")

component = {name: "panier" init update view}
```

```rythme
# client/compteur_panier.ry : le nombre d'articles du panier, dans le menu.
type Message = Panier(garde)

fn init(props) = with_effects({compte: 0} [watch("panier" Panier)])

fn update(etat message) = match message
  Panier(Some(articles)) -> {compte: articles.size}
  Panier(None) -> {compte: 0}
end

fn view(etat) = span({class: "badge"} "{etat.compte}")

component = {name: "compteur_panier" init update view}
```

L'îlot qui enregistre ne change pas son propre état : `save` écrit, et `watch` prévient tous les îlots qui suivent la clé, celui-ci compris. La valeur reste dans le navigateur : le serveur ne la voit jamais, sauf si un îlot la lui envoie (`send_json`, `mutate`). Sur le serveur, au premier rendu, le panier est ce que dit `init` (vide ici) : une valeur gardée dans le navigateur n'est connue que là.

**Pour l'onglet seulement.** Avec `{storage: :session}` en dernier argument, `save`, `load` et `watch` utilisent le `sessionStorage` de l'onglet : la valeur survit à un rechargement, et part quand l'onglet se ferme ; un autre onglet du site commence sans elle. Un brouillon, une étape d'un formulaire, un filtre :

```rythme
# client/brouillon.ry
type Message = Garde(valeur) | Tape(texte)

fn init(props) = with_effects({texte: ""} [watch("brouillon" Garde {storage: :session})])

fn update(etat message) = match message
  Garde(Some(texte)) -> {texte: texte}
  Garde(None) -> {texte: ""}
  Tape(texte) -> with_effects({texte: texte} [save("brouillon" texte {storage: :session})])
end

fn view(etat) = h("input" {name: "brouillon" value: etat.texte on_input: Tape})

component = {name: "brouillon" init update view}
```

La clé `"brouillon"` de l'onglet et la clé `"brouillon"` du site (`localStorage`, par défaut, `{storage: :local}`) sont deux valeurs différentes.

## Des enregistrements gardés dans le navigateur

Pour plus que quelques valeurs (des notes, une liste à lire hors ligne, un panier de centaines de lignes), `browser` garde des **enregistrements** dans des **collections**, dans l'IndexedDB du navigateur : une base de données du visiteur, bien plus grande que `localStorage`, qui marche sans le réseau. Chaque enregistrement d'une collection a un `id`, donné par le navigateur quand il n'en a pas : 1, 2, 3... dans chaque collection.

```rythme
# client/notes.ry
type Message = Tape(texte) | Ajouter | Gardee(resultat) | Listees(resultat) | Basculer(note) | Supprimer(id)

fn init(props) = with_effects({notes: [] brouillon: "" erreur: ""} [browser.watch("notes" Listees {order_by: [:id :desc]})])

fn update(etat message) = match message
  Tape(texte) -> {..etat brouillon: texte}
  Ajouter -> with_effects({..etat brouillon: ""} [browser.save("notes" {texte: etat.brouillon faite: false} Gardee)])
  Gardee(Ok(_)) -> etat
  Gardee(Err(e)) -> {..etat erreur: e}
  Listees(Ok(notes)) -> {..etat notes: notes}
  Listees(Err(e)) -> {..etat erreur: e}
  Basculer(note) -> with_effects(etat [browser.save("notes" {..note faite: not note.faite})])
  Supprimer(id) -> with_effects(etat [browser.delete("notes" id)])
end

fn ligne(note) = li({class: if note.faite then "faite" else "ouverte"} [
  span(note.texte)
  button({on_click: Basculer(note)} "Faite")
  button({on_click: Supprimer(note.id)} "Supprimer")
])

fn view(etat) = section([
  form({on_submit: Ajouter} [
    h("input" {name: "texte" value: etat.brouillon on_input: Tape})
    button("Ajouter")
  ])
  p({class: "erreur"} etat.erreur)
  ul(etat.notes.map(ligne))
])

component = {name: "notes" init update view}
```

```rythme
# client/a_faire.ry : combien ne sont pas faites, dans un autre îlot.
type Message = Listees(resultat)

fn init(props) = with_effects({compte: 0} [browser.watch("notes" Listees {where: {faite: false}})])

fn update(etat message) = match message
  Listees(Ok(notes)) -> {compte: notes.size}
  Listees(Err(_)) -> etat
end

fn view(etat) = span({class: "badge"} "{etat.compte}")

component = {name: "a_faire" init update view}
```

| Effet | Ce qu'il fait |
|---|---|
| `browser.save(collection enregistrement F)` | garde un enregistrement : un nouveau sans `id` (il reçoit le suivant), celui de son `id` remplacé sinon. Puis `F(Ok(enregistrement avec son id))` ou `F(Err(message))` ; `F` est facultatif |
| `browser.find(collection id F)` | `F(Some(enregistrement))` ou `F(None)` |
| `browser.all(collection F options)` | `F(Ok(liste))` ou `F(Err(message))`, une fois |
| `browser.watch(collection F options)` | la même chose, maintenant et à nouveau chaque fois que la collection change, dans cette page ou dans un autre onglet du site |
| `browser.delete(collection id F)` | supprime un enregistrement ; puis `F(Ok(true))`, ou `F(Ok(false))` s'il n'était pas là ; `F` est facultatif |
| `browser.clear(collection F)` | supprime tous les enregistrements de la collection ; puis `F(Ok(combien))` ; `F` est facultatif |

- **Les options** de `all` et `watch` : `{where: {faite: false}}` garde les enregistrements qui ont ces valeurs, `order_by: :titre` ou `order_by: [:echeance :desc]` les trie (les champs vides en dernier), `limit: 20` et `offset: 40` coupent la liste.
- **Partagés.** Chaque îlot qui suit une collection est prévenu quand elle change, quel que soit celui qui l'a changée : les deux îlots ci-dessus, et un autre onglet du même site (le navigateur les prévient, avec un `BroadcastChannel`). Un `watch` par collection et par îlot : redemander remplace les options.
- **Hors ligne.** Rien ne va au serveur : avec [`pwa`](/docs/views) l'application s'installe, sa page et ses composants sont gardés par le service worker, et les notes sont toujours là, et toujours écrites, sans le réseau.
- **Les id** sont des nombres entiers ou des textes (`{id: "2024-05-01"}`) : un enregistrement gardé avec son propre id le garde, et les nombres donnés ensuite viennent après le plus grand donné.
- **Ce qui est gardé** est ce que JSON contient, comme pour `save`. Les enregistrements appartiennent au navigateur du visiteur et au site : le serveur ne les voit jamais, sauf si un îlot les lui envoie (`send_json`, `mutate`), et sur le serveur, au premier rendu, la collection est inconnue (`init` dit quoi montrer en attendant).
- **Quand le navigateur refuse** (une fenêtre privée de certains navigateurs, un disque plein), `F(Err(message))` dit pourquoi ; `browser.find` donne `F(None)`, et la raison est écrite dans la console.

## Une application dans un îlot

Un îlot peut être toute une petite application, dont les écrans changent sans charger de page : `location(F)` suit l'adresse, et les liens de l'îlot la changent.

```rythme
# client/ecrans.ry
type Message = Deplace(ou) | Ouvrir(onglet)

fn ecran(chemin) = match chemin
  "/app/reglages" -> "reglages"
  "/app/a-propos" -> "a-propos"
  _ -> "accueil"
end

fn init(props) = with_effects({ecran: ecran(props.chemin) onglet: props.onglet} [location(Deplace)])

fn update(etat message) = match message
  Deplace(ou) -> {ecran: ecran(ou.path) onglet: unwrap_or(get(ou.query "onglet") "")}
  Ouvrir(onglet) -> with_effects(etat [navigate("/app/a-propos?onglet={onglet}" {reload: false})])
end

fn corps(etat) = match etat.ecran
  "reglages" -> section(h2("Réglages"))
  "a-propos" -> section([h2("À propos") p(etat.onglet) button({on_click: Ouvrir("equipe")} "L'équipe")])
  _ -> section(h2("Accueil"))
end

fn view(etat) = div([
  nav([
    a({href: "/app"} "Accueil")
    a({href: "/app/reglages"} "Réglages")
    a({href: "/app/a-propos"} "À propos")
  ])
  corps(etat)
])

component = {name: "ecrans" init update view}
```

```rythme
use client/ecrans

# La même page pour chaque écran : le serveur montre celui de l'adresse.
fn coquille(req) = page({title: "Mon appli"} [
  island(ecrans.component {chemin: req.path onglet: unwrap_or(get(req.query "onglet") "")})
])

app("Mon appli")
  |> on_get("/app" coquille)
  |> on_get("/app/*reste" coquille)
```

- **`location(F)`** donne `F({path query hash url})` tout de suite, puis à chaque changement d'adresse fait sans charger de page. `query` est un enregistrement de textes (`get(ou.query "onglet")` donne `Some("equipe")` ou `None`), `hash` vaut `"#partie"` ou `""`, `url` est le chemin, la requête et le fragment.
- **Les liens de l'îlot** (un simple `a({href: ...})`) changent l'adresse sans charger de page, dès que l'îlot la suit. Restent au navigateur : un lien vers un autre site, un lien qui a `target`, `download` ou `rel: "external"` (une page que le serveur fait lui-même, un fichier), une ancre de la même page, et un clic avec une touche tenue (Ctrl, ⌘, Maj, Alt) ou un autre bouton que le premier.
- **`navigate(url {reload: false})`** fait la même chose depuis `update` : après l'envoi d'un formulaire, un choix fait. `{replace: true}` remplace l'adresse actuelle dans l'historique au lieu d'en ajouter une (après une redirection, ou pour garder un filtre dans l'adresse sans remplir l'historique). Sans `{reload: false}`, `navigate` charge la page, comme avant ; une adresse d'un autre site est toujours chargée.
- **Précédent et suivant** donnent à l'îlot l'adresse où ils vont : les écrans suivent l'historique.
- **La page est une page du serveur.** Chaque adresse que l'îlot montre doit être servie (ici `/app/*reste`) : un rechargement, un lien partagé, un moteur de recherche la reçoit du serveur, calculée avec l'écran de l'adresse (les props), et l'îlot prend le relais. Chaque nouvelle adresse remonte en haut, ou à l'élément de son `#partie`.

## La 3D

La vue d'un îlot peut contenir un `scene3d({camera lights meshes})` : une scène 3D décrite comme des données, dessinée dans un `<canvas>` avec WebGL 2, avec de la physique pour les maillages qui ont une masse. Elle a sa page : [La 3D dans un îlot](/docs/3d).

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

Quand l'îlot ne fait qu'écouter, les Server-Sent Events sont plus simples : `sse_open("/nouvelles" Recu)` reçoit chaque événement que le serveur publie comme `Recu({type event data id})`, le navigateur se reconnectant de lui-même, en HTTP/2 et HTTP/3 aussi (voir [Flux et Server-Sent Events](/docs/streaming#dans-le-navigateur)).

## Ce qui tourne dans le navigateur

Un composant s'exécute dans le même Rythme que le serveur : les mêmes fonctions de la bibliothèque, les vues, les effets, et `evaluate(code)` (qui lance un programme Rythme à part : c'est ainsi que fonctionne l'essai de la page d'accueil). Ce qui n'a de sens que sur le serveur (`db`, les routes) n'y est pas : `facile check` le signale avant de lancer quoi que ce soit.

Un composant tient en un fichier. Le module WebAssembly pèse environ 2,0 Mo compressé avec gzip, 1,5 Mo avec Brotli, que reçoivent les navigateurs actuels (5,4 Mo avant compression ; moins quand il est construit avec `wasm-opt`, dont `scripts/build-wasm.sh` se sert quand il est installé) : c'est l'interpréteur complet de Rythme, avec ses messages d'erreur en huit langues, chargé une fois et gardé en cache. La 3D de `scene3d` est un second module (environ 0,7 Mo compressé avec gzip, 0,6 Mo avec Brotli), chargé seulement par les pages qui ont une scène.
