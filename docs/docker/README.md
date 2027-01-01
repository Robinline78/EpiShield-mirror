# Docker — EpiShield

Cette documentation explique comment lancer EpiShield en local avec Docker Compose, comment les images sont construites et comment résoudre les problèmes courants.

Choix d'architecture liés : [ADR-0010](../adr/0010-agent-en-rust.md) (agent Rust), [ADR-0003](../adr/0003-backend-go.md) (backend Go), [ADR-0004](../adr/0004-base-postgresql.md) (PostgreSQL), [ADR-0007](../adr/0007-communication-agent-serveur.md) (communication agent ↔ serveur), [ADR-0009](../adr/0009-ci-cd-github-actions-docker.md) (CI/CD et Docker).

## Sommaire

- [Prérequis](#prérequis)
- [Démarrage rapide](#démarrage-rapide)
- [Fichiers](#fichiers)
- [Architecture](#architecture)
- [Configuration (`.env`)](#configuration-env)
- [Services](#services)
- [Images Docker](#images-docker)
- [Volumes et données](#volumes-et-données)
- [Commandes utiles](#commandes-utiles)
- [Dépannage](#dépannage)
- [Limites actuelles](#limites-actuelles)

## Prérequis

- Docker Engine 24+ avec le plugin Compose v2 (commande `docker compose`, sans tiret).
- Sous Windows : Docker Desktop avec l'intégration WSL 2 activée, ou Docker installé directement dans la distribution WSL.
- Le port `8080` (API) et le port `5432` (PostgreSQL) doivent être libres sur la machine.

Vérifier l'installation :

```sh
docker --version
docker compose version
```

## Démarrage rapide

```sh
cp .env.example .env
```

Modifier ensuite `.env` : au minimum `POSTGRES_PASSWORD` et `JWT_SECRET`. Un secret aléatoire peut être généré avec :

```sh
openssl rand -base64 48
```

Puis lancer :

```sh
docker compose up -d --build
```

| Commande | Ce qui démarre |
|---|---|
| `docker compose up -d --build` | Base + serveur |
| `docker compose --profile agent up -d --build` | Base + serveur + agent de dev, à [appairer](#appairer-lagent) au premier démarrage |
| `docker compose up -d db` | Base seule |

L'API répond sur <http://localhost:8080>.

> Tant que le code n'existe pas dans `src/server/` (Go) et `src/agent/` (Rust), seul `docker compose up -d db` fonctionne : la construction des images échoue faute de `go.mod` ou de `Cargo.toml`/`Cargo.lock`.

## Fichiers

| Fichier | Rôle | Versionné |
|---|---|---|
| `docker-compose.yml` | Définition des services, volumes et dépendances | Oui |
| `.env.example` | Modèle des variables d'environnement | Oui |
| `.env` | Valeurs réelles (mots de passe, secrets) | **Non** (`.gitignore`) |
| `src/server/Dockerfile` | Construction de l'image du serveur | Oui |
| `src/agent/Dockerfile` | Construction de l'image de dev de l'agent | Oui |
| `src/server/.dockerignore`, `src/agent/.dockerignore` | Fichiers exclus du contexte de build | Oui |

## Architecture

```
                 Machine hôte
 ┌───────────────────────────────────────────────────┐
 │                                                   │
 │  localhost:8080            127.0.0.1:5432         │
 │        │                          │               │
 │  ┌─────┼──────── réseau Docker ───┼────────────┐  │
 │  │     ▼                          ▼            │  │
 │  │ ┌────────┐  DATABASE_URL  ┌────────┐        │  │
 │  │ │ server │ ─────────────► │   db   │        │  │
 │  │ └────────┘                └────────┘        │  │
 │  │     ▲                          │            │  │
 │  │     │ HTTP                     ▼            │  │
 │  │ ┌────────┐                [db-data]         │  │
 │  │ │ agent  │ (profil agent)                   │  │
 │  │ └────────┘                                  │  │
 │  │     │                                       │  │
 │  │     ▼                                       │  │
 │  │ [agent-cache]                               │  │
 │  └─────────────────────────────────────────────┘  │
 └───────────────────────────────────────────────────┘
```

Compose crée un réseau privé pour le projet. Chaque service y est joignable par son nom : le serveur contacte la base sur `db:5432`, l'agent contacte le serveur sur `server:8080`. Depuis la machine hôte, on passe par `localhost`.

Ordre de démarrage :

1. `db` démarre et son healthcheck passe à l'état `healthy`.
2. `server` démarre seulement à ce moment-là.
3. `agent` (si le profil est activé) démarre après `server`.

## Configuration (`.env`)

Compose lit automatiquement le fichier `.env` à la racine du projet et remplace les `${...}` du `docker-compose.yml`.

| Variable | Défaut | Obligatoire | Utilisée par | Description |
|---|---|---|---|---|
| `POSTGRES_DB` | `epishield` | Non | db, server | Nom de la base |
| `POSTGRES_USER` | `epishield` | Non | db, server | Utilisateur PostgreSQL |
| `POSTGRES_PASSWORD` | — | **Oui** | db, server | Mot de passe PostgreSQL |
| `JWT_SECRET` | — | **Oui** | server | Clé de signature des JWT de session ([ADR-0008](../adr/0008-authentification.md)) |
| `EPISHIELD_PAIRING_TOKEN` | vide | Non | agent | Jeton d'appairage à usage unique ([ADR-0007](../adr/0007-communication-agent-serveur.md)) |

Syntaxes utilisées :

- `${VAR:-defaut}` : valeur de `.env`, sinon `defaut`.
- `${VAR:?message}` : Compose refuse de démarrer et affiche `message` si la variable est absente ou vide.
- `$${VAR}` : le `$` est échappé ; la variable est lue dans le conteneur, pas par Compose.

Variables passées au serveur (à lire dans le code Go) :

| Variable | Valeur |
|---|---|
| `DATABASE_URL` | `postgres://<user>:<password>@db:5432/<db>?sslmode=disable` |
| `JWT_SECRET` | Valeur de `.env` |
| `LISTEN_ADDR` | `:8080` |

Variables passées à l'agent :

| Variable | Valeur |
|---|---|
| `EPISHIELD_SERVER_URL` | `http://server:8080` |
| `EPISHIELD_PAIRING_TOKEN` | Valeur de `.env` |
| `EPISHIELD_PROC_PATH` | `/host/proc` |
| `EPISHIELD_STATE_DIR` | `/var/lib/epishield` |
| `EPISHIELD_WATCH_PATHS` | `/watched` |

Hors conteneur (`make run` dans `src/agent/`), l'agent lit ces variables dans l'environnement, puis dans `src/agent/.env` s'il existe ; une variable d'environnement l'emporte toujours sur le fichier. Une variable vide compte comme absente. Valeurs par défaut :

| Variable | Défaut |
|---|---|
| `EPISHIELD_SERVER_URL` | `http://localhost:8080` (doit commencer par `http://` ou `https://`) |
| `EPISHIELD_PAIRING_TOKEN` | aucun |
| `EPISHIELD_PROC_PATH` | `/proc` |
| `EPISHIELD_STATE_DIR` | `/var/lib/epishield` |
| `EPISHIELD_WATCH_PATHS` | aucun : la sonde fichiers ne démarre pas. Dossiers séparés par `:`, comme `PATH` (`/etc:/home/alice/docs`) |
| `EPISHIELD_WATCH_RECURSIVE` | `true` : surveille aussi les sous-dossiers. Accepte `true`/`false`, `1`/`0`, `yes`/`no` ; toute autre valeur arrête l'agent |

> Le mot de passe est inséré tel quel dans `DATABASE_URL`. Éviter les caractères `@`, `:`, `/`, `?` et `#`, ou les encoder (`%40` pour `@`, etc.).

## Services

### `db` — PostgreSQL

| Clé | Valeur | Explication |
|---|---|---|
| `image` | `postgres:17-alpine` | Image officielle PostgreSQL 17, variante légère |
| `restart` | `unless-stopped` | Redémarre en cas de crash, sauf arrêt manuel |
| `volumes` | `db-data:/var/lib/postgresql/data` | Données persistantes |
| `ports` | `127.0.0.1:5432:5432` | Accessible depuis la machine hôte uniquement, pas depuis le réseau |
| `healthcheck` | `pg_isready` toutes les 5 s, 10 essais | Indique quand la base accepte les connexions |

Au premier démarrage (volume vide), l'image crée la base `POSTGRES_DB` et l'utilisateur `POSTGRES_USER`. Si le volume existe déjà, ces variables sont **ignorées** : changer le mot de passe dans `.env` ne change pas celui de la base (voir [Dépannage](#dépannage)).

Connexion depuis l'hôte :

```sh
psql "postgres://epishield:<mot_de_passe>@localhost:5432/epishield"
```

Ou sans client installé :

```sh
docker compose exec db psql -U epishield -d epishield
```

### `server` — backend Go

| Clé | Valeur | Explication |
|---|---|---|
| `build` | `./src/server` | Image construite depuis `src/server/Dockerfile` |
| `restart` | `unless-stopped` | Redémarre en cas de crash |
| `ports` | `8080:8080` | API disponible sur `localhost:8080` |
| `depends_on` | `db` en `service_healthy` | Attend que la base soit prête, pas seulement démarrée |

`sslmode=disable` est acceptable car le trafic entre `server` et `db` reste sur le réseau Docker interne.

### `agent` — agent Rust (dev uniquement)

En production, l'agent est un binaire installé sur chaque poste et lancé par systemd ([ADR-0010](../adr/0010-agent-en-rust.md)). Le conteneur sert uniquement à le développer et le tester avec le reste de la stack.

| Clé | Valeur | Explication |
|---|---|---|
| `build` | `./src/agent` | Image construite depuis `src/agent/Dockerfile` |
| `profiles` | `agent` | Non lancé par défaut : nécessite `--profile agent` |
| `depends_on` | `server` | Démarre après le serveur, sans attendre qu'il soit prêt : l'agent doit de toute façon gérer un serveur injoignable |

Montages :

| Source (hôte) | Cible (conteneur) | Mode | Rôle |
|---|---|---|---|
| `agent-cache` (volume) | `/var/lib/epishield` | lecture/écriture | Jeton d'agent (`agent_token`, permissions 600) et cache SQLite hors-ligne ([ADR-0007](../adr/0007-communication-agent-serveur.md)) |
| `/proc` | `/host/proc` | lecture seule | Processus et points de montage de la machine hôte (pas seulement ceux du conteneur) |
| `./src/agent/watched` | `/watched` | lecture/écriture | Dossier de test surveillé par inotify |

#### Appairer l'agent

Au premier démarrage, l'agent échange un jeton d'appairage contre son jeton d'agent ([ADR-0013](../adr/0013-appairage-des-agents.md)). Le jeton d'appairage est valable 15 minutes et ne sert qu'une fois.

```bash
docker compose up -d --build

# Une seule fois : créer un administrateur
docker compose exec -e EPISHIELD_ADMIN_PASSWORD='un-mot-de-passe-long' server /server create-admin admin@example.com

# Générer un jeton et démarrer l'agent avec
EPISHIELD_PAIRING_TOKEN=$(docker compose exec -T server /server pairing-token admin@example.com) \
  docker compose --profile agent up -d --build agent
docker compose --profile agent logs agent
# Pairing: paired as agent d2736f53-…
```

Le jeton d'agent est enregistré dans le volume `agent-cache` : les démarrages suivants n'ont plus besoin du jeton d'appairage, qui est ignoré tant que le serveur accepte le jeton d'agent.

Si le jeton d'agent est refusé (agent révoqué, base effacée), générer un nouveau jeton d'appairage et relancer l'agent avec les deux dernières commandes ci-dessus (si la base a été effacée, recréer d'abord l'administrateur). Au démarrage, il tente **un seul** nouvel appairage :

- s'il réussit, le nouveau jeton d'agent remplace l'ancien et le serveur crée un nouvel agent ;
- sinon, l'agent garde son ancien jeton et reste en marche.

Hors conteneur, `EPISHIELD_STATE_DIR` doit désigner un dossier accessible en écriture, par exemple `./state` dans `src/agent/.env` (dossier ignoré par Git).

#### Tester la sonde fichiers

Pour tester la détection de fichiers, créer ou modifier des fichiers dans `src/agent/watched/` sur la machine hôte. Ce dossier est ignoré par Git. L'agent le surveille avec ses sous-dossiers (`EPISHIELD_WATCH_PATHS=/watched`) et envoie chaque événement au serveur, qui l'enregistre dans la table `events`. Une fois l'agent appairé :

```bash
echo hello > src/agent/watched/a.txt
docker compose exec db psql -U epishield -d epishield \
  -c "SELECT occurred_at, probe, action, details FROM events ORDER BY occurred_at DESC LIMIT 10"
#  … | file | created | {"path": "/watched/a.txt", "sha256": "5891b5b5…"}
```

Un fichier créé donne un seul `created`, avec l'empreinte du contenu écrit. Une écriture dans un fichier existant donne `modified`, une suppression ou un déplacement hors du dossier donne `deleted`. Les chemins sont ceux du conteneur (`/watched/…`).

#### Tester la sonde USB

La sonde écoute les messages du noyau (uevents) et ne signale que les supports de stockage USB. Elle démarre toujours, sans configuration ni montage supplémentaire. Brancher une clé, attendre quelques secondes, la retirer, puis lire les événements avec la même requête que ci-dessus :

```
 … | usb | removed | {"name": "SanDisk Cruzer Blade", "serial": "4C53…", "vendor_id": "0781", …}
 … | usb | plugged | {"name": "SanDisk Cruzer Blade", "serial": "4C53…", "vendor_id": "0781", "product_id": "5567", "mount_point": "/run/media/alice/CLE"}
```

- `plugged` est envoyé dès que la clé est montée, ou au bout de 5 secondes avec `mount_point` à `null` si elle ne l'est pas. Une clé chiffrée (LUKS) a toujours `mount_point` à `null`.
- Une clé déjà branchée au démarrage de l'agent ne donne pas de `plugged`, mais son retrait donne bien `removed`.
- Avec Docker rootless ou Podman rootless, le conteneur ne reçoit pas les uevents : lancer l'agent hors conteneur.

#### Envoi des événements

L'agent n'écrit rien dans ses logs quand un envoi réussit, seulement les problèmes et le retour à la normale.

| Situation | Comportement |
|---|---|
| Serveur injoignable | Les événements restent en mémoire et sont renvoyés dans l'ordre. Nouvel essai après 2 s, puis de plus en plus espacé, jusqu'à 60 s |
| Jeton d'agent refusé (`401`) | Les événements restent en mémoire. Le heartbeat passe de 30 secondes à 5 minutes, et les événements partent dès qu'il est accepté |
| File pleine (16 Mio, environ 50 000 événements) | Les plus anciens sont perdus, leur nombre est écrit dans les logs |
| Arrêt de l'agent | Il a 5 secondes pour envoyer les derniers événements. Ce qui reste est perdu |

#### Chemins de l'hôte

Dans le conteneur, l'agent lit `/host/proc` (et non `/proc`) grâce à `EPISHIELD_PROC_PATH`, et écrit son état dans le volume `agent-cache` via `EPISHIELD_STATE_DIR`.

## Images Docker

Les deux Dockerfiles utilisent un **build multi-étapes** :

1. **Étape `build`** : compile le binaire (`golang:1.25-alpine` pour le serveur, `rust:1-alpine` pour l'agent).
2. **Étape finale** (`distroless/static-debian12`) : ne contient que le binaire. Pas de shell, pas de gestionnaire de paquets, ce qui réduit la taille de l'image et la surface d'attaque.

### Serveur (Go)

| Élément | Rôle |
|---|---|
| `COPY go.mod go.sum* ./` puis `go mod download` | Les dépendances sont mises en cache par Docker : elles ne sont retéléchargées que si `go.mod` ou `go.sum` change |
| `CGO_ENABLED=0` | Binaire statique, sans dépendance à la libc |
| `-trimpath` | Retire les chemins locaux du binaire |
| `-ldflags="-s -w"` | Retire les symboles de debug, binaire plus petit |

### Agent (Rust)

| Élément | Rôle |
|---|---|
| `rust:1-alpine` | Alpine utilise musl : la cible par défaut est `x86_64-unknown-linux-musl`, qui produit un binaire **statique** compatible avec l'image `distroless/static` |
| `apk add musl-dev` | En-têtes C nécessaires aux crates qui compilent du C (par exemple SQLite avec `rusqlite` + feature `bundled`) |
| `--mount=type=cache` | Garde le registre Cargo et le dossier `target/` entre deux builds (BuildKit, activé par défaut avec Compose v2) : seules les crates modifiées sont recompilées |
| `cargo build --release --locked` | Build optimisé ; `--locked` refuse de construire si `Cargo.lock` n'est pas à jour. `Cargo.lock` doit donc être versionné |
| `target/release/epishield-agent` | Nom du binaire : le paquet dans `Cargo.toml` doit s'appeler `epishield-agent` (sinon adapter le Dockerfile) |

Pour un binaire plus petit, ajouter dans `src/agent/Cargo.toml` :

```toml
[profile.release]
strip = true
lto = true
codegen-units = 1
```

Pour rester statique, éviter les crates qui lient une bibliothèque C système :

| À éviter | Raison | Alternative |
|---|---|---|
| `native-tls` / `openssl` | Lie OpenSSL | `rustls` (par exemple `reqwest` avec la feature `rustls-tls`, sans les features par défaut) |
| `udev`, `tokio-udev` | Lient libudev | Lire les uevents directement par socket netlink (`netlink-sys`, `kobject-uevent`) |
| `rusqlite` sans `bundled` | Lie la libsqlite3 du système | `rusqlite` avec la feature `bundled` |

### Structure attendue du code

```
src/server/
├── Dockerfile
├── go.mod
└── cmd/server/main.go

src/agent/
├── Dockerfile
├── Cargo.toml        # [package] name = "epishield-agent"
├── Cargo.lock        # versionné
└── src/main.rs
```

### Différences entre les deux images

| | server | agent |
|---|---|---|
| Langage | Go | Rust |
| Image finale | `distroless/static-debian12:nonroot` | `distroless/static-debian12` |
| Utilisateur | non-root | root (nécessaire pour lire tout le `/proc` de l'hôte) |
| Port exposé | 8080 | aucun |

## Volumes et données

| Volume | Contenu | Supprimé par |
|---|---|---|
| `db-data` | Données PostgreSQL | `docker compose down -v` |
| `agent-cache` | Jeton d'agent et cache SQLite de l'agent. Sans lui, l'agent doit être appairé à nouveau | `docker compose down -v` |

Les volumes sont gérés par Docker, en dehors du dossier du projet. `docker compose down` les conserve.

Sauvegarder la base :

```sh
docker compose exec db pg_dump -U epishield epishield > backup.sql
```

Restaurer :

```sh
docker compose exec -T db psql -U epishield -d epishield < backup.sql
```

## Commandes utiles

| Commande | Effet |
|---|---|
| `docker compose up -d --build` | Construit et lance en arrière-plan |
| `docker compose ps` | État des services (dont `healthy`) |
| `docker compose logs -f server` | Suit les logs du serveur |
| `docker compose logs -f` | Suit les logs de tous les services |
| `docker compose restart server` | Redémarre le serveur |
| `docker compose up -d --build server` | Reconstruit et relance le serveur après une modification du code |
| `docker compose exec db psql -U epishield -d epishield` | Ouvre un shell SQL |
| `docker compose down` | Arrête tout, conserve les données |
| `docker compose down -v` | Arrête tout et **efface** les données |
| `docker compose config` | Affiche la configuration finale, variables remplacées |

Avec le profil agent, ajouter `--profile agent` aux commandes (`up`, `down`, `logs`…), sinon Compose ignore le service `agent`.

## Dépannage

**`required variable POSTGRES_PASSWORD is missing a value`**
Le fichier `.env` n'existe pas ou la variable est vide. Faire `cp .env.example .env` puis la remplir.

**`password authentication failed for user "epishield"`**
Le mot de passe a été changé dans `.env` après la création du volume. PostgreSQL garde l'ancien. Solutions : remettre l'ancien mot de passe, ou effacer la base avec `docker compose down -v` (toutes les données sont perdues).

**`bind: address already in use` sur 5432 ou 8080**
Un autre programme utilise le port (souvent un PostgreSQL installé localement). L'arrêter, ou changer le port côté hôte dans `docker-compose.yml`, par exemple `"127.0.0.1:5433:5432"`.

**`go.mod: no such file or directory` pendant le build du serveur**
Le module Go n'est pas encore créé dans `src/server/`. Lancer `go mod init` dans ce dossier.

**`could not find Cargo.toml` pendant le build de l'agent**
Le projet Rust n'est pas encore créé dans `src/agent/`. Lancer `cargo init --name epishield-agent` dans ce dossier.

**`the lock file needs to be updated but --locked was passed`**
`Cargo.lock` est absent ou pas à jour. Lancer `cargo build` en local, puis versionner `Cargo.lock`.

**`cp: can't stat 'target/release/epishield-agent'`**
Le paquet Rust ne s'appelle pas `epishield-agent`. Corriger `name` dans `src/agent/Cargo.toml` ou le chemin dans `src/agent/Dockerfile`.

**Le serveur reste en attente au démarrage**
Il attend que `db` soit `healthy`. Vérifier avec `docker compose ps` et `docker compose logs db`.

**L'agent ne voit pas le serveur**
Utiliser l'URL `http://server:8080` (nom du service), pas `localhost`, qui désigne le conteneur de l'agent lui-même.

**L'agent redémarre en boucle**
Lire ses logs : `docker compose --profile agent logs agent`. `this machine is not paired` : aucun jeton n'est configuré. `pairing token invalid, expired or already used` : le jeton a plus de 15 minutes ou a déjà servi. Dans les deux cas, [appairer l'agent](#appairer-lagent) avec un nouveau jeton. Si le serveur est seulement injoignable, l'agent ne s'arrête pas : il réessaie avec un délai croissant, jusqu'à 60 secondes.

**Les événements n'apparaissent pas dans la base**
Lire les logs de l'agent. `cannot reach the server` : le serveur est arrêté ou l'URL est fausse. `Agent token refused by the server` : l'agent a été révoqué ou la base a été effacée, l'[appairer à nouveau](#appairer-lagent). `rejected by the server` : l'événement est invalide, la raison est indiquée.

**Aucun shell dans les conteneurs server/agent**
C'est normal avec les images distroless. Pour déboguer, utiliser les logs ou construire temporairement l'étape `build` : `docker build --target build -t epishield-server-debug src/server/`.

## Limites actuelles

- **HTTP au lieu de HTTPS** entre l'agent et le serveur : l'[ADR-0007](../adr/0007-communication-agent-serveur.md) impose HTTPS. Il faudra ajouter TLS au serveur ou un reverse proxy (Caddy, Traefik, Nginx) avant la production.
- **Pas de dashboard** : le service Angular ([ADR-0012](../adr/0012-dashboard-angular.md)) reste à ajouter.
- **Pas de migrations automatiques** : le schéma versionné ([ADR-0004](../adr/0004-base-postgresql.md)) devra être appliqué au démarrage du serveur ou par un service dédié.
- **USB sous WSL** : WSL ne remonte pas les périphériques USB par défaut ; la sonde USB démarre, mais ne détecte rien. La tester sur une machine Linux.
- **Configuration de dev** : les ports exposés et `sslmode=disable` conviennent au local. Une configuration de production séparée sera nécessaire.
