# Architecture Decision Records (ADR)

Ce dossier trace les décisions d'architecture importantes du projet.
Chaque décision a son propre fichier, numéroté et jamais supprimé : si une décision change, on crée un nouvel ADR qui remplace l'ancien (statut « Remplacé par ADR-XXXX »).

## Index

| N°   | Titre                                         | Statut  |
|------|-----------------------------------------------|---------|
| 0001 | [Utiliser des ADR](0001-utiliser-des-adr.md)  | Accepté |
| 0002 | [Agent en Go](0002-agent-en-go.md)            | Remplacé |
| 0003 | [Backend en TypeScript (Fastify)](0003-backend-typescript-fastify.md) | Remplacé |
| 0003 | [Backend en Go](0003-backend-go.md) | Accepté |
| 0004 | [Base de données PostgreSQL](0004-base-postgresql.md) | Accepté |
| 0005 | [Dashboard en React](0005-dashboard-react.md) | Remplacé |
| 0006 | [Temps réel via WebSocket](0006-temps-reel-websocket.md) | Accepté |
| 0007 | [Communication agent ↔ serveur](0007-communication-agent-serveur.md) | Accepté |
| 0008 | [Authentification des utilisateurs](0008-authentification.md) | Proposé |
| 0009 | [CI/CD avec GitHub Actions et Docker](0009-ci-cd-github-actions-docker.md) | Accepté |
| 0010 | [Agent en Rust](0010-agent-en-rust.md) | Accepté |
| 0012 | [Dashboard en Angular](0012-dashboard-angular.md) | Accepté |
| 0013 | [Appairage et authentification des agents](0013-appairage-des-agents.md) | Proposé |

## Modèle

Copier [`template.md`](template.md) et l'enregistrer sous le prochain numéro libre (`00XX-titre-court.md`).

Statuts possibles : Proposé, Accepté, Rejeté, Remplacé.
