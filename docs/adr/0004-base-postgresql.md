# ADR-0004 : Base de données PostgreSQL

- **Statut :** Proposé
- **Date :** 2026-11-19

## Contexte

Il faut stocker les utilisateurs, les agents, les événements, les alertes, les règles, les listes blanches et le journal d'audit. L'historique doit pouvoir être filtré (poste, sonde, sévérité, date, statut).

## Options envisagées

- **PostgreSQL** : relationnel, fiable, index performants, type JSONB pour les détails d'événements.
- **MongoDB** : souple, mais les relations (alerte ↔ agent ↔ notes) sont moins naturelles.
- **SQLite** : simple, mais limité pour plusieurs agents qui écrivent en même temps.

## Décision

Nous utilisons **PostgreSQL**, lancé dans un conteneur Docker.

## Conséquences

- Les détails variables d'un événement (USB, fichier, processus) sont stockés en JSONB.
- Les migrations de schéma sont versionnées dans le dépôt.
- Des index sur `created_at`, `severity`, `status` et `agent_id` sont nécessaires pour les filtres.
