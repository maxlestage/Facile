# Exploitation

Ce dont une application qui tourne a besoin en plus de ses pages : un bilan de santé, des métriques, et la documentation de son API. Chacun tient en une ligne sur l'application.

```rythme
app("Tâches")
  |> resource("/api/taches" taches)
  |> health()                    # GET /health
  |> metrics()                   # GET /metrics
  |> api_docs("API des tâches")  # GET /openapi.json, GET /docs
```

Ils appartiennent à l'application qui est servie : une application montée dans une autre avec `mount` ne les apporte pas. `facile routes` liste les routes qu'ils ajoutent, et montre le `summary` de chaque route que vous décrivez.

## Bilan de santé

```rythme
app("Tâches") |> health()            # GET /health
app("Tâches") |> health("/healthz")  # un autre chemin
```

`GET /health` répond `200` avec

```json
{"status": "ok", "database": {"kind": "postgres", "ok": true}, "uptime_seconds": 42, "facile": "0.8.1"}
```

et `503`, avec `"status": "error"` et `"ok": false`, quand la base ne répond pas : le worker qui reçoit la requête interroge sa propre connexion (`SELECT 1` sur SQLite, PostgreSQL, MySQL et Nuage DB dans un dossier, `PING` sur Redis, `ping` sur MongoDB, `GET /v1/ping` sur un serveur Nuage DB). `kind` vaut `memory`, `sqlite`, `postgres`, `mysql`, `redis`, `mongodb` ou `nuage`. Sans base, ou avec celle en mémoire (gardée dans un fichier ou non), rien ne peut échouer : `"kind": "memory"`, `"ok": true`.

Pointez dessus les répartiteurs de charge, les sondes de Kubernetes ou les moniteurs de disponibilité. La réponse n'est jamais gardée par le cache des réponses pures, et elle dit aux navigateurs et aux proxys de ne pas la garder non plus (`Cache-Control: no-store`). `HEAD /health` répond le statut seul.

## Métriques

```rythme
app("Tâches") |> metrics()                      # GET /metrics
app("Tâches") |> metrics("/interne/metriques")  # un autre chemin
```

Chaque requête est comptée, par classe de statut, avec un histogramme des durées, et `GET /metrics` sert les compteurs au format texte de Prometheus :

| Métrique | Type | Ce qu'elle compte |
|---|---|---|
| `facile_requests_total{status="2xx"}` | compteur | les requêtes répondues, par classe de statut (`1xx` à `5xx`) |
| `facile_request_duration_seconds` | histogramme | le temps pour y répondre : des tranches de 5 ms, 25 ms, 100 ms, 500 ms et 2,5 s, leur somme et leur nombre |
| `facile_requests_in_flight` | jauge | les requêtes en cours |
| `facile_uptime_seconds` | jauge | le temps depuis le démarrage du serveur |
| `facile_refusals_total{guard="waf",mode="refused"}` | compteur | les requêtes qu'un middleware de `mw` a refusées, par middleware ; `mode="monitored"` pour ce qu'un bouclier a seulement observé (voir [Sécurité](/docs/security#essayer-une-protection-sans-refuser)). Affiché dès qu'il y en a une |

Toutes les réponses comptent : les pages, les fichiers statiques, les réponses données depuis le cache, les requêtes refusées par un middleware. Lire les métriques n'est pas compté.

### Qui peut les lire

Les métriques disent à quel point l'application est occupée : elles ne sont pas pour tout le monde.

- Sans jeton, `/metrics` ne répond qu'à **cette machine** : aux requêtes qui viennent d'une adresse locale (`127.0.0.1`, `::1`) et qu'aucun proxy n'a relayées (pas d'en-tête `X-Forwarded-For`, `Forwarded` ni `X-Real-IP`). Les autres reçoivent un `403`.
- Quand la variable d'environnement `METRICS_TOKEN` est définie, il répond aux requêtes qui le portent, d'où qu'elles viennent, et à aucune autre : `Authorization: Bearer <jeton>`. Le jeton est comparé en temps constant.

Derrière un proxy (Nginx, un répartiteur de charge), toutes les requêtes sont relayées : définissez `METRICS_TOKEN`.

```sh
METRICS_TOKEN=un-long-texte-au-hasard facile serve
curl -H "Authorization: Bearer un-long-texte-au-hasard" https://taches.example.com/metrics
```

```yaml
# prometheus.yml
scrape_configs:
  - job_name: taches
    scheme: https
    authorization:
      credentials: un-long-texte-au-hasard
    static_configs:
      - targets: ["taches.example.com"]
```

Le jeton peut aussi se donner dans l'application, lu là où vous gardez vos secrets : `metrics("/metrics" {token: env("JETON_DES_METRIQUES")})`.

### Ce que cela coûte

Rien quand l'application ne demande pas de métriques : le serveur le décide en chargeant l'application. Avec elles, chaque worker compte dans ses propres compteurs, qu'il ne partage avec aucun autre cœur ; lire les métriques les additionne.

## Documentation de l'API

```rythme
taches = model("taches" {
  titre: field(:text {required: true max: 120})
  fait: field(:bool {default: false})
})

app("Tâches")
  |> resource("/api/taches" taches)
  |> api_docs("API des tâches")  # GET /openapi.json, GET /docs
```

`/openapi.json` est un document OpenAPI 3.1, construit à partir des routes au démarrage de l'application. `/docs` le montre avec Swagger UI, pour lire et essayer l'API dans un navigateur ; Swagger UI est chargé depuis jsDelivr, et la page porte sa propre Content-Security-Policy, qui permet exactement cela (voir [Sécurité](/docs/security)).

Les options :

```rythme
app("Tâches") |> api_docs("API des tâches" {
  version: "2.0.0"  # "1.0.0" sans elle
  description: "Les tâches, en JSON."
  path: "/api/openapi.json"  # "/openapi.json" sans elle
  docs: "/api/docs"          # "/docs" sans elle ; `false` pour ne pas avoir de page
})
```

Sans titre, le document prend le nom de l'application.

### Ce que dit le document

Les six routes de chaque `resource` sont décrites avec un schéma JSON de leur modèle, écrit à partir de ses champs et de leurs règles :

| Champ | Dans le schéma |
|---|---|
| `:text`, `:int`, `:float`, `:bool` | `string`, `integer`, `number`, `boolean` |
| `:date`, `:datetime` | `string` au format `date` ou `date-time` |
| `:json` | n'importe quelle valeur |
| `required: true` | parmi les propriétés `required` (sauf s'il a un `default`) |
| pas obligatoire, sans valeur par défaut | peut valoir `null` |
| `min`, `max` | `minLength` et `maxLength` pour un texte, `minimum` et `maximum` pour un nombre |
| `email: true` | le format `email` |
| `one_of: [...]` | `enum` |
| `default` | `default` |
| `id`, `created_at`, `updated_at` | en lecture seule |

La route de liste documente aussi sa requête : `limit`, `offset`, `order`, `q`, `page`, `per_page`, et un filtre par champ. Les routes qui écrivent décrivent leur réponse `422`.

Les autres routes apparaissent avec leurs paramètres de chemin (`/utilisateurs/:id` s'écrit `/utilisateurs/{id}`). Une route pour toutes les méthodes (`:any`), les routes `HEAD` et `OPTIONS` et celles qui prennent le reste d'un chemin (`/fichiers/*chemin`) sont laissées de côté tant que vous ne les décrivez pas. Le bilan de santé et les métriques sont dans le document ; la documentation elle-même n'y est pas.

### Décrire une route

```rythme
fn chiffres(req) = {taches: db.count(taches)}
fn recherche(req) = db.all(taches |> search(["titre"] unwrap_or(get(req.query "q") "")))

app("Tâches")
  |> on_get("/chiffres" chiffres)
  |> on_get("/recherche" recherche)
  |> describe(:get "/chiffres" {summary: "Statistiques" tags: ["chiffres"]})
  |> describe(:get "/recherche" {
    summary: "Chercher des tâches"
    query: {q: "Les mots à chercher"}
    returns: [taches]
  })
  |> api_docs("API des tâches")
```

`describe(app method path description)` décrit une route que l'application a déjà (elle vient après la route) :

| Dans la description | Effet |
|---|---|
| `summary`, `description` | le texte court et le texte long de la route |
| `tags: ["chiffres"]` | là où Swagger UI la range |
| `query: {q: "Les mots à chercher"}` | les paramètres de sa requête, avec ce qu'ils sont |
| `body: taches` | le corps qu'elle lit : un modèle (son schéma), ou `true` pour n'importe quel objet JSON |
| `returns: taches`, `returns: [taches]` | ce qu'elle répond : une ligne d'un modèle, ou une liste |
| `responses: {"404": "Pas de tâche à cette adresse"}` | ses autres réponses, par statut |
| `deprecated: true` | montrée comme dépréciée |
| `hidden: true` | laissée hors du document |

Un texte seul est le résumé : `describe(app :get "/chiffres" "Statistiques")`. Décrire une route d'une `resource` change ce que le document en dit (`describe(app :delete "/api/taches/:id" {summary: "Oublier une tâche"})`).

## Pour continuer

- [Vues et SEO](/docs/views) : le thème intégré, des changements de page plus rapides, une application installable.
- [Sécurité](/docs/security) : le bouclier et la Content-Security-Policy.
- [Déployer](/docs/deploy) : Docker, un serveur à vous, GitHub Actions.
