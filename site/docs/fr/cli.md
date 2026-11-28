# La commande facile

| Commande | Effet |
|---|---|
| `facile new NOM` | crée une application complète dans le dossier `NOM` |
| `facile dev [APP]` | sert avec rechargement à chaque modification d'un `.ry`, et erreurs détaillées |
| `facile serve [APP]` | sert pour la production |
| `facile check [APP]` | vérifie toute l'application (le vérificateur de Rythme) sans la servir |
| `facile routes [APP]` | liste les routes (une route WebSocket est notée `WS`) |
| `facile db:migrate [APP]` | exécute les migrations qui ne sont pas encore passées, puis crée ou complète les tables des modèles |
| `facile db:status [APP]` | liste les migrations : passée (et quand) ou en attente |
| `facile db:seed [APP]` | exécute les fonctions données à `seed(app ...)` (après les migrations et les tables) |
| `facile nuage create [NOM] [DESCRIPTION]` | crée une application sur un serveur Nuage DB et écrit ses `NUAGE_URL` et `NUAGE_TOKEN` dans `.env` (`--print` les affiche à la place) |
| `facile nuage list` | liste les applications de ce serveur |
| `facile reference` | toutes les fonctions que Facile ajoute à Rythme, en Markdown |
| `facile version` | les versions de Facile et de Rythme |

`APP` est un dossier qui contient `app.ry`, ou un fichier `.ry` ; par défaut, le dossier actuel. Les chemins écrits dans l'application (`read`, `write`, `read_file`, `sqlite://app.db`, `memory://app.facile`, `assets`) partent de son dossier ; une adresse web donnée à `read` reste une adresse web.

Options : `--port N`, `--workers N`, `--lang fr|en|es|de|pt|zh` (la langue des messages ; `settings(app {lang: "fr"})` la fixe pour l'application).

`dev`, `serve`, `check`, `routes` et les commandes `db:` lisent d'abord le fichier `.env` du dossier de l'application, s'il y en a un : des lignes `CLE=valeur`, des commentaires `#`, un `export` facultatif, des guillemets. Une variable que l'environnement a déjà garde sa valeur.

## La base de données

`db:migrate`, `db:status` et `db:seed` chargent l'application comme le serveur, ouvrent sa base (`NUAGE_URL`, puis `DATABASE_URL`, puis ce que dit l'application), disent laquelle sur leur première ligne, et ne servent rien :

```sh
facile db:status
# base de données : sqlite
#   1  creer_articles  passée 2026-11-28T08:30:00Z
#   2  index_titres    en attente
facile db:migrate
# base de données : sqlite
# ✓ 2 index_titres
# 1 migration exécutée(s)
facile db:seed
# base de données : sqlite
# 2 fonctions `seed` exécutée(s)
```

`on_start` ne s'exécute pas avec ces commandes. Une migration ou une fonction `seed` qui échoue arrête la commande avec un statut différent de 0 : un script de déploiement peut compter dessus. Voir [ORM](/docs/orm#migrations).

`facile nuage create` et `facile nuage list` parlent à l'API de gestion d'un serveur Nuage DB, dans le dossier actuel : le serveur est `NUAGE_URL` (l'environnement, ou `.env`), son jeton de gestion `NUAGE_ADMIN_TOKEN`, lu dans l'environnement seulement. Sans nom, l'application porte celui du dossier. Voir [Nuage DB](/docs/nuage#relier-votre-application).

## Le rechargement

`facile dev` relance le serveur dès qu'un fichier `.ry`, ou le fichier `.env`, change. Si l'application a une erreur, le message s'affiche et `facile dev` attend la correction suivante. Les fichiers statiques sont relus à chaque requête : une feuille de style modifiée se voit en rechargeant la page.
