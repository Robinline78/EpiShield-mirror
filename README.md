# EpiShield

Outil de supervision de sécurité en temps réel pour postes de travail Linux.
Un agent installé sur chaque machine surveille les actions sensibles (clés USB, fichiers critiques, programmes) et remonte les alertes vers un dashboard web sécurisé.


## Sommaire

- [Fonctionnalités](#fonctionnalités)
- [Architecture](#architecture)
- [Stack technique](#stack-technique)
- [Structure du dépôt](#structure-du-dépôt)
- [Démarrage rapide](#démarrage-rapide)
- [Développement](#développement)
- [Documentation](#documentation)
- [Contribuer](#contribuer)
- [Usage de l'IA](#usage-de-lia)
- [Équipe](#équipe)

## Fonctionnalités

**Agent (poste surveillé)** : service Linux léger, sans module noyau, basé sur inotify, udev et `/proc`.

- Détection du branchement et du retrait de supports USB (identifiant, numéro de série, nom, point de montage).
- Surveillance des dossiers sensibles (création, modification, suppression, copie vers une clé USB) avec empreinte SHA-256.
- Détection de l'installation de paquets et de l'exécution de programmes hors liste blanche.
- Appairage par jeton, heartbeat et cache hors-ligne synchronisé au retour du réseau.

**Serveur** : API REST authentifiée et moteur de règles configurable sans toucher au code.

- Listes blanches (clés USB, exécutables).
- Règles de sévérité (Faible, Moyen, Critique).
- Corrélation d'événements (ex. : clé USB inconnue puis copie d'un fichier sensible dans les 2 minutes → alerte d'exfiltration).
- Journal d'audit des modifications de règles et d'alertes.

**Dashboard web** : responsive (PC et mobile), conforme WCAG 2.2 AA.

- Alertes en direct, état des machines (en ligne / hors ligne), compteurs par sévérité.
- Recherche et filtres (poste, sonde, sévérité, date, statut), détail complet d'une alerte.
- Traitement des incidents : statut (Nouvelle, En cours, Résolue, Faux positif) et notes d'analyse.
- Deux rôles : **Administrateur** (machines, règles, listes blanches, comptes) et **Analyste** (consultation et traitement des alertes).

> EpiShield est un outil de défense **visible**, jamais un logiciel espion : pas de keylogger, pas de capture d'écran, pas de contournement de sécurité. Il n'est exécuté que sur nos machines, des conteneurs ou des VM dédiés, avec des données fictives.

## Architecture

```
┌──────────────────┐   HTTPS + jeton   ┌──────────────────┐    WebSocket    ┌──────────────────┐
│   AGENT (Rust)   │ ────────────────► │  SERVEUR (Go)    │ ──────────────► │ DASHBOARD        │
│ USB · FIM · Proc │                   │ API REST · règles│                 │ (Angular)        │
│ cache SQLite     │                   │ auth · audit     │                 │ alertes en direct│
└──────────────────┘                   └────────┬─────────┘                 └──────────────────┘
                                                │
                                         ┌──────▼──────┐
                                         │ PostgreSQL  │
                                         └─────────────┘
```

## Stack technique

Chaque choix est justifié dans un ADR ([index](docs/adr/README.md)).

| Composant | Technologie | ADR |
|---|---|---|
| Agent | Rust, service systemd, binaire statique musl | [0010](docs/adr/0010-agent-en-rust.md) |
| Serveur | Go | [0003](docs/adr/0003-backend-go.md) |
| Base de données | PostgreSQL, migrations goose | [0004](docs/adr/0004-base-postgresql.md), [0011](docs/adr/0011-migrations-goose.md) |
| Dashboard | Angular + TypeScript | [0012](docs/adr/0012-dashboard-angular.md) |
| Temps réel | WebSocket | [0006](docs/adr/0006-temps-reel-websocket.md) |
| Agent ↔ serveur | HTTPS, jeton d'appairage, heartbeat | [0007](docs/adr/0007-communication-agent-serveur.md) |
| Authentification | Argon2id, JWT en cookie `HttpOnly` | [0008](docs/adr/0008-authentification.md) |
| CI/CD | GitHub Actions, Docker Compose | [0009](docs/adr/0009-ci-cd-github-actions-docker.md) |

## Structure du dépôt

```
.
├── src/
│   ├── agent/          # Agent de supervision (Rust)
│   └── server/         # API et moteur de règles (Go)
│       ├── internal/   # config, database, httpapi, token
│       └── migrations/ # Migrations SQL (goose), intégrées au binaire
├── docs/
│   ├── adr/            # Décisions d'architecture
│   ├── architecture/   # Modèle de données
│   └── docker/         # Guide Docker
├── .github/workflows/  # CI
├── docker-compose.yml
└── .env.example
```

## Démarrage rapide

Prérequis : Docker Engine 24+ avec Compose v2.

```sh
cp .env.example .env
# Renseigner au minimum POSTGRES_PASSWORD et JWT_SECRET :
openssl rand -base64 48

docker compose up -d --build                    # base + serveur
```

L'agent de dev doit être appairé à son premier démarrage : voir [Appairer l'agent](docs/docker/README.md#appairer-lagent).

L'API répond sur <http://localhost:8080>. Vérifier son état :

```sh
curl http://localhost:8080/health
```

Le détail des services, volumes et du dépannage est dans le [guide Docker](docs/docker/README.md).

## Développement

**Serveur (Go)**

```sh
cd src/server
make test    # démarre un PostgreSQL de test (Docker), puis lance les tests
```

**Agent (Rust)**

```sh
cd src/agent
cargo fmt --check
cargo clippy
cargo test
cargo build --release
```

**Dashboard (Angular)** : à venir dans `src/dashboard/`.

## Documentation

- [Décisions d'architecture (ADR)](docs/adr/README.md)
- [Modèle de données](docs/architecture/data-model.md)
- [Contrat d'API agent ↔ serveur](docs/api/agent-serveur.md)
- [Guide Docker](docs/docker/README.md)

## Contribuer

- **Branches** : `main` (stable, versions taguées), `dev` (intégration, cible des PR), et une branche par sujet (`feat/…`, `fix/…`, `docs/…`, `adr/…`).
- **Commits** : [Conventional Commits](https://www.conventionalcommits.org/fr/) (`feat:`, `fix:`, `docs:`, `build:`, `ci:`…).
- **Pull requests** : relues par l'autre membre du binôme, fusion bloquée si la CI échoue.
- **Versions** : versionnage sémantique (`vX.Y.Z`).
- Le suivi des tâches se fait sur GitHub Projects.

## Usage de l'IA

Conformément au cahier des charges, l'usage d'outils d'IA est déclaré ici.

| Outil | Usage |
|---|---|
| Claude Code (Anthropic) | Aide à la rédaction de la documentation et des ADR, relecture et assistance au code |

Chaque contribution générée avec l'aide de l'IA est relue, comprise et validée par un membre du binôme avant d'être fusionnée.

## Équipe

- Gabriel Witkiewicz
- Robin Wipff
