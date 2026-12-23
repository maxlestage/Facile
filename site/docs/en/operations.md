# Operations

What a running application needs besides its pages: a health check, metrics, and the documentation of its API. Each is one line on the application.

```rythme
app("Tasks")
  |> resource("/api/tasks" tasks)
  |> health()               # GET /health
  |> metrics()              # GET /metrics
  |> api_docs("Tasks API")  # GET /openapi.json, GET /docs
```

They belong to the application that is served: an application mounted in another one with `mount` does not bring them. `facile routes` lists the routes they add, and shows the `summary` of each route you describe.

## Health checks

```rythme
app("Tasks") |> health()            # GET /health
app("Tasks") |> health("/healthz")  # another path
```

`GET /health` answers `200` with

```json
{"status": "ok", "database": {"kind": "postgres", "ok": true}, "uptime_seconds": 42, "facile": "0.8.0"}
```

and `503`, with `"status": "error"` and `"ok": false`, when the database does not answer: the worker that receives the request asks its own connection (`SELECT 1` on SQLite, PostgreSQL, MySQL and Nuage DB in a folder, `PING` on Redis, `ping` on MongoDB, `GET /v1/ping` on a Nuage DB server). `kind` is `memory`, `sqlite`, `postgres`, `mysql`, `redis`, `mongodb` or `nuage`. Without a database, or with the one in memory (kept in a file or not), nothing can fail: `"kind": "memory"`, `"ok": true`.

Point load balancers, Kubernetes probes or uptime monitors at it. The response is never kept by the cache of pure responses, and it tells browsers and proxies not to keep it either (`Cache-Control: no-store`). `HEAD /health` answers the status alone.

## Metrics

```rythme
app("Tasks") |> metrics()                     # GET /metrics
app("Tasks") |> metrics("/internal/metrics")  # another path
```

Every request is counted, by status class, with a duration histogram, and `GET /metrics` serves the counts in Prometheus' text format:

| Metric | Type | What it counts |
|---|---|---|
| `facile_requests_total{status="2xx"}` | counter | the requests answered, by status class (`1xx` to `5xx`) |
| `facile_request_duration_seconds` | histogram | the time to answer them: buckets of 5 ms, 25 ms, 100 ms, 500 ms and 2.5 s, their sum and their count |
| `facile_requests_in_flight` | gauge | the requests being answered |
| `facile_uptime_seconds` | gauge | the time since the server started |
| `facile_refusals_total{guard="waf",mode="refused"}` | counter | the requests a middleware of `mw` refused, by middleware; `mode="monitored"` for what a shield only watched (see [Security](/en/docs/security#trying-a-protection-without-refusing)). Shown once there is one |

Every response counts: pages, static files, responses given from the cache, requests refused by a middleware. Reading the metrics is not counted.

### Who may read them

The metrics tell how busy the application is: they are not for everyone.

- Without a token, `/metrics` answers **this machine only**: the requests that come from a local address (`127.0.0.1`, `::1`) and were not relayed by a proxy (no `X-Forwarded-For`, `Forwarded` or `X-Real-IP` header). The others get a `403`.
- When the `METRICS_TOKEN` environment variable is set, it answers the requests that carry it, wherever they come from, and no other: `Authorization: Bearer <token>`. The token is compared in constant time.

Behind a proxy (Nginx, a load balancer), every request is relayed: set `METRICS_TOKEN`.

```sh
METRICS_TOKEN=a-long-random-text facile serve
curl -H "Authorization: Bearer a-long-random-text" https://tasks.example.com/metrics
```

```yaml
# prometheus.yml
scrape_configs:
  - job_name: tasks
    scheme: https
    authorization:
      credentials: a-long-random-text
    static_configs:
      - targets: ["tasks.example.com"]
```

The token can also be given in the application, read from wherever you keep your secrets: `metrics("/metrics" {token: env("TASKS_METRICS_TOKEN")})`.

### What it costs

Nothing when the application does not ask for metrics: the server decides when it loads the application. With them, each worker counts in its own counters, which it shares with no other core; reading the metrics adds them up.

## API documentation

```rythme
tasks = model("tasks" {
  title: field(:text {required: true max: 120})
  done: field(:bool {default: false})
})

app("Tasks")
  |> resource("/api/tasks" tasks)
  |> api_docs("Tasks API")  # GET /openapi.json, GET /docs
```

`/openapi.json` is an OpenAPI 3.1 document, built from the routes when the application starts. `/docs` shows it with Swagger UI, to read and try the API in a browser; Swagger UI is loaded from jsDelivr, and the page carries its own Content-Security-Policy, which allows exactly that (see [Security](/en/docs/security)).

Options:

```rythme
app("Tasks") |> api_docs("Tasks API" {
  version: "2.0.0"  # "1.0.0" without it
  description: "The tasks, as JSON."
  path: "/api/openapi.json"  # "/openapi.json" without it
  docs: "/api/docs"          # "/docs" without it; `false` for no page
})
```

Without a title, the document takes the name of the application.

### What the document says

The six routes of each `resource` are described with a JSON Schema of their model, written from its fields and their rules:

| Field | In the schema |
|---|---|
| `:text`, `:int`, `:float`, `:bool` | `string`, `integer`, `number`, `boolean` |
| `:date`, `:datetime` | `string` with the format `date` or `date-time` |
| `:json` | any value |
| `required: true` | among the `required` properties (unless it has a `default`) |
| not required, without a default | may be `null` |
| `min`, `max` | `minLength` and `maxLength` for a text, `minimum` and `maximum` for a number |
| `email: true` | the format `email` |
| `one_of: [...]` | `enum` |
| `default` | `default` |
| `id`, `created_at`, `updated_at` | read-only |

The list route also documents its query: `limit`, `offset`, `order`, `q`, `page`, `per_page`, and a filter per field. The routes that write describe their `422` response.

The other routes appear with their path parameters (`/users/:id` is `/users/{id}`). A route for every method (`:any`), `HEAD` and `OPTIONS` routes and the routes that take the rest of a path (`/files/*path`) are left out until you describe them. The health check and the metrics are in the document; the documentation itself is not.

### Describing a route

```rythme
fn task_stats(req) = {tasks: db.count(tasks)}
fn task_search(req) = db.all(tasks |> search(["title"] unwrap_or(get(req.query "q") "")))

app("Tasks")
  |> on_get("/stats" task_stats)
  |> on_get("/search" task_search)
  |> describe(:get "/stats" {summary: "Statistics" tags: ["stats"]})
  |> describe(:get "/search" {
    summary: "Search the tasks"
    query: {q: "The words to search"}
    returns: [tasks]
  })
  |> api_docs("Tasks API")
```

`describe(app method path description)` describes a route that the application already has (it comes after the route):

| In the description | Effect |
|---|---|
| `summary`, `description` | the short and the long text of the route |
| `tags: ["stats"]` | where Swagger UI groups it |
| `query: {q: "The words to search"}` | its query parameters, with what they are |
| `body: tasks` | the body it reads: a model (its schema), or `true` for any JSON object |
| `returns: tasks`, `returns: [tasks]` | what it answers: a row of a model, or a list of them |
| `responses: {"404": "No such task"}` | its other responses, by status |
| `deprecated: true` | shown as deprecated |
| `hidden: true` | left out of the document |

A text alone is the summary: `describe(app :get "/stats" "Statistics")`. Describing a route of a `resource` changes what the document says of it (`describe(app :delete "/api/tasks/:id" {summary: "Forget a task"})`).

## Next steps

- [Views and SEO](/en/docs/views): the built-in theme, faster page changes, an installable application.
- [Security](/en/docs/security): the shield and the Content-Security-Policy.
- [Deploying](/en/docs/deploy): Docker, a server of yours, GitHub Actions.
