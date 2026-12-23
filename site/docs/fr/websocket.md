# WebSocket

Un WebSocket garde une connexion ouverte dans les deux sens : le serveur peut envoyer des messages à tout moment. Discussions, notifications, tableaux de bord en direct, jeux à plusieurs. Le moteur de Facile parle ce protocole lui-même : `on_ws(app chemin handler)` déclare la route, et le handler dit quoi faire de chaque événement. Cette page construit un serveur d'écho, puis un salon de discussion, et couvre le côté navigateur, la sécurité, les limites, le déploiement et les tests.

## Un serveur d'écho

```rythme
fn echo(event) = match event.type
  :message -> [ws.send("écho : {event.text}")]
  _ -> []
end

app("Écho")
  |> on_ws("/echo" echo)
```

Le handler d'un socket est une fonction d'un **événement**. Il ne change rien lui-même : il renvoie la **liste de ce qu'il faut faire**, construite avec les fonctions de `ws`, et le serveur le fait, dans l'ordre. `[]` : rien à faire.

Pour l'essayer, utilisez [websocat](https://github.com/vi/websocat), un client WebSocket pour le terminal :

```sh
facile dev
websocat ws://localhost:3000/echo
```

Tapez une ligne : le serveur répond `écho : ...`.

`on_ws` déclare une route `GET`, avec des paramètres comme toute route (`"/chat/:nom"`), et `facile routes` la montre comme `WS`. Une requête HTTP ordinaire sur ce chemin (un navigateur qui ouvre l'adresse) reçoit `426 Upgrade Required`.

## Événements et actions

Un événement est un enregistrement :

| Champ | Contenu |
|---|---|
| `event.type` | `:open` (le socket vient de s'ouvrir), `:message` (un message est arrivé) ou `:close` (le socket est terminé) |
| `event.text` | le texte d'un message (`""` sinon) |
| `event.json()` | ce texte lu comme du JSON : `Ok(valeur)` ou `Err(message)` |
| `event.binary`, `event.data` | `true` et les octets (une liste de nombres de 0 à 255) pour un message binaire |
| `event.req` | la requête de la poignée de main : `event.req.params`, `event.req.query`, `event.req.header("...")`, `event.req.cookie("...")`, `event.req.session()`, `event.req.user()`, `event.req.ip()` |
| `event.id` | le numéro du socket : aucun autre socket du serveur ne le porte |
| `event.rooms` | les salons où se trouve le socket |
| `event.code`, `event.reason` | pour `:close`, pourquoi : le code donné par le client (`1000` terminé, `1001` la page a été quittée, `1005` aucun), celui qui lui a été envoyé, ou `1006` quand la connexion a été perdue |

Chaque socket reçoit un `:open`, puis ses messages, puis un `:close`, quel que soit celui qui l'a fermé.

Ce que le handler renvoie est une liste de ces actions :

| Action | Effet |
|---|---|
| `ws.send(message)` | envoie un message au socket de l'événement : un texte tel quel, toute autre valeur en JSON |
| `ws.send_json(valeur)` | pareil, toujours en JSON (un texte part avec ses guillemets) |
| `ws.send_binary(octets)` | envoie un message binaire : `bytes("texte")`, `[137 80 78 71]` |
| `ws.join(salon)`, `ws.leave(salon)` | met le socket dans un salon, l'en sort |
| `ws.broadcast(salon message)` | envoie un message à tous les sockets d'un salon |
| `ws.close(code raison)` | ferme le socket : `ws.close()`, `ws.close(4001 "exclu")` |

Le serveur répond lui-même aux pings, et les messages envoyés en plusieurs trames arrivent entiers : le handler ne voit que des messages.

### Messages JSON

Les messages sont souvent du JSON. `event.json()` en lit un, et un enregistrement donné à `ws.send` part en JSON :

```rythme
fn jeu(event) = match event.type
  :message -> match event.json()
    Ok(coup) -> [ws.send({ok: true x: coup.x y: coup.y})]
    Err(e) -> [ws.send({ok: false error: e})]
  end
  _ -> []
end
```

## Un salon de discussion

Chaque message envoyé par un client est envoyé à tous les autres. Un **salon** est un nom : des sockets y entrent, et ce qui y est diffusé les atteint tous.

```rythme
fn chat(event)
  nom = event.req.params.nom
  match event.type
    :open -> [ws.join("chat") ws.broadcast("chat" "* {nom} est arrivé")]
    :message -> [ws.broadcast("chat" "{nom} : {event.text}")]
    :close -> [ws.broadcast("chat" "* {nom} est parti")]
  end
end

app("Chat")
  |> on_ws("/chat/:nom" chat)
```

Essayez avec deux terminaux : `websocat ws://localhost:3000/chat/ada` et `websocat ws://localhost:3000/chat/grace`.

Comment marchent les salons :

- Un salon existe tant qu'un socket s'y trouve ; rien à créer ni à supprimer. Nommez-les comme vous voulez : `"chat"`, `"commande:42"`, `"utilisateur:7"`.
- Les actions sont faites dans l'ordre : après `ws.join("chat")`, la diffusion de la même liste atteint aussi le nouveau venu.
- Une diffusion atteint l'émetteur quand il est dans le salon. `ws.broadcast("chat" texte {except: event.id})` envoie à tous les autres.
- Un socket quitte ses salons quand il se ferme. Dans son événement `:close` il y est encore, pour dire au revoir, mais lui-même ne reçoit plus rien.
- **Les salons sont partagés entre les workers.** Un socket vit sur le worker qui l'a accepté ; une diffusion atteint les sockets de tous les workers, et tous les sockets d'un salon reçoivent ses messages dans le même ordre.

## Depuis une route ordinaire : `ws.publish`

Une page a été enregistrée, une commande payée : une route ordinaire prévient les sockets qui la suivent. `ws.publish(salon message)` envoie tout de suite, depuis n'importe quel handler, et renvoie le nombre de sockets du salon :

```rythme
fn suivre(event) = match event.type
  :open -> [ws.join("commande:{event.req.params.id}")]
  _ -> []
end

fn payee(req)
  ws.publish("commande:{req.params.id}" {id: req.params.id etat: "payee"})
  {ok: true}
end

app("Boutique")
  |> on_ws("/commandes/:id" suivre)
  |> on_post("/commandes/:id/payee" payee)
```

`ws.count(salon)` dit combien de sockets sont dans un salon, sur tous les workers (`{en_ligne: ws.count("chat")}`). Une réponse qui publie ou qui compte n'est jamais gardée par le cache des réponses pures.

`ws.broadcast` et `ws.publish` prennent le même message et les mêmes options (`{except: id}`, `{binary: true}` pour une liste d'octets). La première est une action, pour la liste que renvoie le handler d'un socket ; la seconde agit tout de suite, pour tout le reste (`on_start`, une tâche, une route).

## Se connecter depuis une page

### Depuis un îlot

Un [îlot](/docs/islands) vit sur un socket avec trois effets : `ws_open(url vers_message)`, `ws_send(message)` et `ws_close()`. Les événements arrivent dans `update`, par la fonction donnée à `ws_open` :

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

```rythme
use client/discussion

fn accueil(req) = page({title: "Chat"} [
  h1("Chat")
  island(discussion.component {nom: "invité"})
])
```

- L'événement est `{type text code reason}`, avec les trois mêmes types que sur le serveur.
- `"/chat/invité"` est sur le site de la page, en `wss://` quand la page est venue par `https://` ; une adresse `wss://...` entière marche aussi.
- **Une connexion qui tombe est rouverte**, en attendant plus longtemps à chaque fois (environ 1 s, 2 s, 4 s... jusqu'à 30 s). L'îlot reçoit `:close`, puis `:open` quand il est revenu : c'est le moment de redemander ce qu'il a manqué. `ws_close()` ferme pour de bon.
- `ws_send` prend un texte, ou toute autre valeur envoyée en JSON (lue sur le serveur avec `event.json()`, et dans l'îlot avec `parse_json(event.text)`). Ce qui est envoyé avant l'ouverture du socket part à son ouverture.
- Un îlot a un socket ; les messages binaires sont pour le serveur et les autres clients.

### Depuis un script

Le `WebSocket` du navigateur marche comme partout, depuis un fichier de votre dossier `public/` :

```rythme
fn accueil(req) = page({title: "Chat" head: [h("script" {type: "module" src: "/chat.js"})]} [
  h1("Chat")
  ul({id: "journal"})
  form({id: "envoi"} [h("input" {name: "message" autocomplete: "off"}) button("Envoyer")])
])

app("Chat")
  |> on_get("/" accueil)
  |> on_ws("/chat/:nom" chat)
  |> assets("/" "public")
```

```js
// public/chat.js
const journal = document.querySelector("#journal");
const envoi = document.querySelector("#envoi");
const protocole = location.protocol === "https:" ? "wss" : "ws";
const socket = new WebSocket(`${protocole}://${location.host}/chat/invité`);

socket.onmessage = (event) => {
  const ligne = document.createElement("li");
  ligne.textContent = event.data;
  journal.append(ligne);
};

envoi.onsubmit = (event) => {
  event.preventDefault();
  socket.send(envoi.message.value);
  envoi.message.value = "";
};
```

### La politique de la page

Avec `mw.shield()` ou `mw.security_headers()`, la Content-Security-Policy dit `connect-src 'self'` : une page peut ouvrir des sockets vers son propre site, et il n'y a rien d'autre à écrire. Pour un socket sur un autre site, ajoutez-le à la politique de la page qui l'ouvre :

```rythme
fn tableau(req) = page({title: "Cours"} [h1("Cours") p("En direct.")])
  |> with_csp("connect-src wss://cours.example.com")
```

(Quelques vieux navigateurs, d'anciennes versions de Safari entre autres, ne lisent pas `'self'` comme l'adresse `wss://` du site lui-même : nommez-la de la même façon si vous devez les servir.)

## Sécurité

La poignée de main est une requête `GET` ordinaire : tout ce qui garde les requêtes la garde aussi. Le bouclier (pare-feu, robots, limite de débit, bannissements), les middlewares de `mw`, les vôtres, ceux d'un groupe fait avec `mount`. Un middleware qui répond sans appeler `next` refuse la connexion :

```rythme
fn membres_seulement(req next) = match req.user()
  Some(_) -> next(req)
  None -> Err(:unauthorized)
end

direct = app("Direct")
  |> middleware(membres_seulement)
  |> on_ws("/notifications" prevenir)

app("Site")
  |> mount("/direct" direct)      # ws://.../direct/notifications
```

Pour une seule route, donnez-les dans ses options : `on_ws(app "/moi" moi {middlewares: [auth.login_required mw.rate_limit(30)]})`. Ce qu'un middleware ajoute à la requête (`next({..req membre: m})`) se retrouve dans `event.req` à chaque événement.

### La page qui demande

Les navigateurs envoient les cookies du site avec une poignée de main **depuis n'importe quelle page**, et les règles de même origine qui protègent les requêtes ordinaires ne valent pas pour WebSocket. Facile vérifie donc lui-même l'en-tête `Origin` : **par défaut, seules les pages de l'adresse de l'application peuvent ouvrir un socket** (`403` pour les autres). Les programmes qui ne sont pas des navigateurs (websocat, un autre serveur) n'envoient pas d'`Origin` et ne sont pas concernés.

```rythme
app("Boutique")
  |> on_ws("/chat/:nom" chat)                                                    # les pages de l'application
  |> on_ws("/widget" widget {origins: ["https://boutique.example.com" :same]})   # celles d'un partenaire aussi
  |> on_ws("/public" flux {origins: :any})                                       # tous les sites : rien de privé ici
```

L'adresse comparée est celle de l'en-tête `Host` : derrière un proxy qui la change, nommez votre site dans `origins`.

### Qui est là

`event.req` est la requête de la poignée de main, relue à chaque événement : avec les [comptes](/docs/authentication), `event.req.user()` est l'utilisateur connecté, et `event.req.session()` la session.

```rythme
fn moi(event) = match event.type
  :open -> match event.req.user()
    Some(utilisateur) -> [ws.join("utilisateur:{utilisateur.id}") ws.send("bonjour {utilisateur.name}")]
    None -> [ws.close(4401 "connectez-vous d'abord")]
  end
  _ -> []
end
```

Un salon par utilisateur (`"utilisateur:7"`) est la façon d'envoyer quelque chose à une personne depuis une route, sur tous ses onglets : `ws.publish("utilisateur:{id}" avis)`. Les navigateurs ne peuvent pas ajouter d'en-tête `Authorization` à un WebSocket : identifiez par le cookie de session, ou par un jeton de courte durée dans la requête (`/direct?token=...`, lu avec `event.req.query.token`).

### Ce que les handlers doivent encore faire

Les messages viennent des clients : vérifiez-les comme le corps de n'importe quelle requête (`event.json()` donne `Err` pour ce qui n'est pas du JSON ; les règles d'un [modèle](/docs/orm) vérifient un enregistrement). Un handler qui s'arrête sur une erreur ferme son socket avec le code `1011`, et les autres continuent.

## Limites

| Option de `on_ws` | Effet | Par défaut |
|---|---|---|
| `max_message: 65536` | le plus grand message, en octets ; un plus grand ferme le socket avec `1009`, sans être lu | 1 Mio |
| `idle: 120` | un socket dont rien n'est arrivé pendant ce nombre de secondes est fermé (`1001`) ; `0` pour jamais | 90 |
| `ping: 20` | un socket silencieux reçoit un ping à cet intervalle ; les navigateurs y répondent d'eux-mêmes, et la réponse compte comme un signe de vie ; `0` pour jamais | 30 |
| `max_connections: 500` | le nombre maximal de sockets ouverts à la fois sur la route ; `503` au-delà | 10 000 |
| `origins: [...]` | les sites dont les pages peuvent se connecter (voir plus haut) | l'adresse de l'application |
| `protocols: ["chat.v1"]` | les sous-protocoles que la route parle : le premier que le client propose est choisi | aucun |
| `middlewares: [...]` | des middlewares pour cette route seulement | aucun |

```rythme
app("Cours")
  |> on_ws("/cours" cours {max_message: 65536 idle: 120 ping: 20 max_connections: 500})
```

Et aussi :

- Un socket est dans 256 salons au plus, chacun nommé par 200 octets au plus.
- **Un client qui ne lit pas** n'est pas lu non plus : ses messages attendent dans sa propre connexion, pas dans la mémoire du serveur. Celui qui laisse attendre plus de 4 Mio des messages d'un salon est fermé.
- Ce qu'un client n'a pas le droit d'envoyer (des trames non masquées, des textes qui ne sont pas de l'UTF-8, des trames inconnues) ferme son socket avec le code que donne le protocole (`1002`, `1007`).

## En production

- **Sur le HTTPS du serveur** (`settings(app {tls: ...})`, voir [Déployer](/docs/deploy#https-sans-proxy)), les sockets s'ouvrent en `wss://` sur le même port, tels quels. Un navigateur qui parle HTTP/2 avec le serveur ouvre de lui-même un WebSocket sur une seconde connexion, en HTTP/1.1.
- **Le proxy de votre hébergeur** doit accepter WebSocket (utilisez `wss://` avec l'adresse HTTPS de votre application). Beaucoup de proxys ferment une connexion restée silencieuse une minute : les pings de toutes les 30 secondes la gardent ouverte, sans rien écrire.
- **Derrière Nginx**, le proxy doit transmettre le changement de protocole, et l'en-tête `Host` pour la vérification de l'origine : `proxy_http_version 1.1; proxy_set_header Upgrade $http_upgrade; proxy_set_header Connection "upgrade"; proxy_set_header Host $host;`. Caddy le fait de lui-même.
- **Redémarrages** : quand le serveur s'arrête (un déploiement, `SIGTERM`), chaque socket reçoit son événement `:close` et est fermé avec le code `1001`. Les îlots se reconnectent d'eux-mêmes ; faites-le faire à vos propres scripts, qui en ont besoin de toute façon pour les coupures du réseau.
- **Plusieurs serveurs** : les salons vivent dans la mémoire d'un serveur, partagés par ses workers. Avec plusieurs conteneurs ou machines, une diffusion atteint les sockets du serveur où elle a été faite : gardez une telle application sur un serveur, ou faites passer ce qui doit atteindre tout le monde par chaque serveur (une route appelée sur chacun, une file qu'ils lisent tous).
- Un WebSocket utilise HTTP/1.1.

## Tester

Un handler est une fonction, et les actions sont des valeurs : ce qu'il renvoie pour un événement se lit et se compare (`echo({type: :message text: "salut"}) == [ws.send("écho : salut")]`). Un test écrit en Rythme, lancé par `facile test` (voir [Tests](/docs/testing)), fait exactement cela :

```rythme
# tests/echo_test.ry
use ../app as chat

test "l'écho répond à un message"
  assert_eq(chat.echo({type: :message text: "salut"}) [ws.send("écho : salut")])
  assert_eq(chat.echo({type: :open}) [])
end

test "une requête simple est invitée à changer de protocole" = assert_eq(client.get("/echo").status 426)
```

`client` envoie des requêtes, pas des trames : il voit la poignée de main refusée (`426`), et ce qu'une route répond après `ws.publish`.

Pour une conversation entière, lancez l'application et parlez-lui :

```sh
facile dev
websocat ws://localhost:3000/chat/ada              # un socket dans le terminal
curl -i http://localhost:3000/chat/ada             # 426 : pas une poignée de main
curl -i -H "Origin: https://mechant.example" -H "Connection: Upgrade" -H "Upgrade: websocket" \
  -H "Sec-WebSocket-Version: 13" -H "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==" \
  http://localhost:3000/chat/ada                   # 403 : une page d'un autre site
```

Dans un navigateur, la console le fait aussi : `new WebSocket("ws://localhost:3000/echo")`.

## Pour continuer

- [Îlots WebAssembly](/docs/islands) : les effets d'un composant.
- [Authentification](/docs/authentication) : `req.user()`, `auth.login_required`.
- [Sécurité](/docs/security) : le bouclier devant chaque poignée de main.
- [Déployer](/docs/deploy) : Docker, un serveur à vous, un proxy devant.
