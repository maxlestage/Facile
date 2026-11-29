# Flux et Server-Sent Events

La plupart des réponses sont entières quand le handler rend la main. Certaines ne le sont pas : un fil des commandes en direct, l'avancement d'un long travail, les lignes d'un rapport envoyées à mesure qu'elles sont faites. Facile a deux façons d'envoyer un corps au fil du temps, en HTTP/1.1, en HTTPS, en HTTP/2 et en HTTP/3 de la même manière : les **Server-Sent Events**, les événements qu'un navigateur écoute avec `EventSource`, et les **flux** d'octets quelconques.

## Des Server-Sent Events dans un salon

```rythme
## Qui se connecte rejoint le salon de sa boutique, et le sait.
fn direct(req) = [sse.join("commandes:{req.params.boutique}") sse.send({event: "hello" data: "connecté"})]

## Une route ordinaire dit au salon ce qui vient de se passer.
fn payer(req) = do
  commande = db.update(commandes req.params.id {payee: true})?
  sse.publish("commandes:{commande.boutique}" {event: "paid" data: commande id: "{commande.id}"})
  json(commande)
end

app("Boutique")
  |> on_sse("/boutiques/:boutique/direct" direct)
  |> on_post("/commandes/:id/payer" payer)
```

`on_sse(app chemin handler options)` déclare une route `GET` (`facile routes` la montre comme `SSE`). Son handler reçoit la requête, avec ses paramètres, ses en-têtes, ses cookies et sa session, et renvoie la **liste de ce qu'il faut faire** quand un client se connecte, construite avec `sse` :

| Action | Effet |
|---|---|
| `sse.join(salon)` | met le client dans un salon : il reçoit ce qui y est publié |
| `sse.send(événement)` | envoie un événement à ce client, tout de suite |

La connexion reste alors ouverte. `sse.publish(salon événement)`, depuis n'importe quel handler de n'importe quel worker (une route après un `POST`, `on_start`, une `async fn`), envoie un événement à chaque client du salon, tout de suite, et renvoie combien l'ont reçu ; `sse.count(salon)` dit combien de clients a un salon.

Pour refuser un client, le handler renvoie une réponse au lieu d'une liste : `Err(:forbidden)`, `problem(401 "connectez-vous d'abord")`. Les middlewares de l'application et ceux de la route (`{middlewares: [auth.login_required]}`) passent d'abord, comme pour toute route.

### Les événements

| Écrit | Envoyé |
|---|---|
| `"texte"` | `data: texte` (un texte de plusieurs lignes fait plusieurs lignes `data:` ; le navigateur les réunit) |
| `{event: "paid" data: commande id: "42"}` | `event: paid`, `data: {"id":42,...}` (une `data` qui n'est pas un texte part en JSON), `id: 42` |
| `{retry: 5000}` | combien de temps le navigateur attend avant de se reconnecter, en millisecondes |
| `{comment: "salut"}` | `: salut`, que le navigateur ignore |
| toute autre valeur (une liste, un enregistrement avec d'autres champs) | son JSON, comme donnée |

Un `id` est renvoyé par le navigateur quand il se reconnecte, dans l'en-tête `Last-Event-ID` : `req.header("last-event-id")` dans le handler dit où le client s'est arrêté, pour lui envoyer ce qu'il a manqué.

### Options

| Option | Effet |
|---|---|
| `{keep_alive: 15}` | un client qui ne reçoit rien pendant ce nombre de secondes reçoit un commentaire, pour que les proxys gardent la connexion ouverte (15 par défaut ; `0` : jamais) |
| `{retry: 5000}` | envoyé à chaque client quand il se connecte : le navigateur attend ce temps avant de se reconnecter |
| `{max_connections: 10000}` | les clients de la route, sur tous les workers ; au-delà, `503` avec `Retry-After` |
| `{middlewares: [...]}` | des middlewares pour cette route seulement |

## Dans le navigateur

```js
const source = new EventSource("/boutiques/7/direct");
source.addEventListener("paid", (e) => montrer(JSON.parse(e.data)));
```

Un îlot écoute avec l'effet `sse_open(url to_message options)` : chaque événement arrive à `update` comme `to_message({type event data id})`, où `type` vaut `:open`, `:message` ou `:error`. Les événements sans nom arrivent toujours ; ceux qui en ont un, quand les options les nomment :

```rythme
type Message = Direct(evenement)

fn init(props) = with_effects({payees: []} [sse_open("/boutiques/{props.boutique}/direct" Direct {events: ["paid"]})])

fn update(state message) = match message
  Direct(evenement) -> match evenement.type
    :message -> {..state payees: state.payees + [evenement.data]}
    _ -> state
  end
end
```

Le navigateur se reconnecte de lui-même quand la connexion tombe (`:error` le dit une fois), en envoyant l'`id` du dernier événement. `sse_close()` arrête l'écoute. Voir [Îlots](/docs/islands).

## Des événements faits par une fonction : `sse.stream`

Quand les événements viennent de la requête elle-même (un compte à rebours, les étapes d'un travail), une fonction les fait l'un après l'autre :

```rythme
fn tic(n) = if n <= 10 then Some([{event: "tick" data: n} n + 1]) else None

fn rebours(req) = sse.stream(1 tic {every: 1000})

app("Horloge") |> on_get("/rebours" rebours)
```

`sse.stream(état pas options)` : `pas(état)` donne `Some([événement état_suivant])`, ou `None` pour terminer la réponse. Le worker l'appelle quand le client a pris l'événement d'avant, et `{every: 1000}` attend au moins ce nombre de millisecondes entre deux pas. N'importe quelle route peut le renvoyer, après ses middlewares, comme toute réponse.

## Des flux d'octets : `stream`

```rythme
fn rangees(page) = match db.all(commandes |> order_by(:id) |> offset((page - 1) * 500) |> limit(500))
  [] -> None
  lignes -> Some([lignes.map(fn(r) = to_json(r) + "\n").join("") page + 1])
end

fn exporter(req) = stream(1 rangees {content_type: "application/x-ndjson"})
```

`stream(état pas options)` est la même chose pour n'importe quel corps : chaque morceau est un texte ou des octets (une liste de nombres entiers de 0 à 255). `{content_type: ...}` (du texte par défaut) et `{every: millisecondes}`. En HTTP/1.1, le corps part en morceaux (`Transfer-Encoding: chunked`) ; en HTTP/2 et HTTP/3, en trames.

Le pas tourne quand la requête est terminée : ce dont il a besoin va dans l'état (`stream({utilisateur: req.user() page: 1} pas)`). Un pas qui échoue termine le corps, et le journal du serveur dit pourquoi ; le premier pas tourne avant que la réponse ne parte, si bien qu'une fonction qui échoue tout de suite reçoit une réponse d'erreur (`on_error` la voit).

## Limites et ressources

- **Le client donne le rythme.** Un pas ne tourne que quand moins de 64 ko attendent le client ; un événement publié dans un salon attend le client de chaque flux. Un client qui laisse attendre plus de 4 Mio est abandonné : sa connexion se termine, et `EventSource` se reconnecte.
- **Un client qui s'en va libère tout ce qu'il tenait** : sa place dans ses salons, son compte dans `max_connections`, la fonction de son flux. `sse.publish` ne l'atteint plus.
- **Les connexions inactives** : une connexion qui n'écrit rien pendant 75 s est fermée, comme toute connexion. Les commentaires de `keep_alive` gardent en vie les clients de `on_sse` et de `sse.stream` ; un `stream` silencieux plus longtemps doit envoyer quelque chose.
- **Quand le serveur s'arrête** (SIGTERM), chaque flux se termine avec son dernier morceau, et les navigateurs se reconnectent ailleurs.
- **HTTP/1.1** : un navigateur ouvre au plus six connexions vers un site, et un `EventSource` en garde une. En HTTP/2 et HTTP/3, ce sont des flux d'une seule connexion, sans cette limite.
- **Derrière un proxy** : le routeur de Heroku passe les événements à mesure qu'ils arrivent, et ferme une connexion silencieuse pendant 55 s : `keep_alive` (15 s) reste en dessous. Nginx demande `proxy_buffering off` (les réponses disent `X-Accel-Buffering: no`, que Nginx suit).
- **La compression** : `mw.compress` laisse ces corps tels quels.

## Dans les tests

```rythme
test "le compte à rebours"
  evenements = client.get("/rebours").body
  assert(evenements.contains("event: tick\ndata: 10\n\n") "il arrive à 10")
end

test "le salon dit bonjour"
  assert_eq(client.get("/boutiques/7/direct").body "event: hello\ndata: connecté\n\n")
end
```

Dans `facile test`, `client.get` sur un flux donne son corps entier (sa fonction appelée jusqu'au bout, sans attendre `every`), et sur une route de `on_sse`, ce que le client reçoit quand il se connecte.
