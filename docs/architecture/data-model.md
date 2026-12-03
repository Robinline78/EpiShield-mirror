# Modèle de données — EpiShield

Ce document décrit le schéma PostgreSQL du serveur EpiShield ([ADR-0004](../adr/0004-base-postgresql.md)).

## Principes

- **Tous les événements bruts sont conservés.** Une alerte n'est créée que lorsqu'une règle se déclenche.
- **Une alerte peut regrouper plusieurs événements**, ce qui permet la corrélation (ex. : clé USB inconnue puis copie d'un fichier sensible).
- **Les listes blanches s'appliquent avant les règles** : un événement autorisé est enregistré mais ne crée jamais d'alerte.
- **La configuration est globale**, avec des entrées propres à une machine en complément.
- **Rien n'est supprimé physiquement**, sauf les événements expirés (voir [Rétention](#rétention)) : comptes et agents sont désactivés, ce qui garde l'historique cohérent.

## Vue d'ensemble

```
            ┌─────────┐
            │  users  │───────────────┬───────────────┬──────────────┐
            └────┬────┘               │               │              │
                 │ crée               │ écrit         │ assigné      │ auteur
                 ▼                    ▼               ▼              ▼
        ┌────────────────┐     ┌─────────────┐  ┌──────────┐   ┌───────────┐
        │ pairing_tokens │     │ alert_notes │─►│  alerts  │   │ audit_log │
        └───────┬────────┘     └─────────────┘  └────┬─────┘   └───────────┘
                │ appaire                            │  ▲
                ▼                                    │  │ déclenche
           ┌─────────┐                               │ ┌┴──────┐
           │ agents  │◄──────────────────────────────┘ │ rules │
           └────┬────┘                                 └───────┘
                │ envoie                    ┌──────────────┐
                ▼                           │ alert_events │
           ┌─────────┐◄────────────────────►└──────────────┘
           │ events  │
           └─────────┘

   Configuration envoyée à l'agent : watched_paths, whitelist_entries
   Paramètres du serveur : settings
```

## Tables

### Acteurs

#### `users` — comptes du dashboard

| Colonne | Type | Contraintes | Description |
|---|---|---|---|
| `id` | `uuid` | PK | |
| `email` | `text` | unique, non nul | Identifiant de connexion |
| `password_hash` | `text` | non nul | Argon2id ([ADR-0008](../adr/0008-authentification.md)) |
| `role` | `text` | `admin` ou `analyst` | Rôle |
| `created_at` | `timestamptz` | non nul | |
| `disabled_at` | `timestamptz` | | Compte désactivé si renseigné |

#### `pairing_tokens` — jetons d'appairage

| Colonne | Type | Contraintes | Description |
|---|---|---|---|
| `id` | `uuid` | PK | |
| `token_hash` | `text` | unique, non nul | Jeton haché, jamais stocké en clair |
| `created_by` | `uuid` | FK `users` | Administrateur qui l'a généré |
| `expires_at` | `timestamptz` | non nul | |
| `used_at` | `timestamptz` | | Renseigné à l'utilisation (usage unique) |
| `agent_id` | `uuid` | FK `agents` | Agent appairé avec ce jeton |

#### `agents` — machines surveillées

| Colonne | Type | Contraintes | Description |
|---|---|---|---|
| `id` | `uuid` | PK | |
| `hostname` | `text` | non nul | |
| `os` | `text` | | Distribution et version |
| `agent_version` | `text` | | |
| `token_hash` | `text` | unique, non nul | Jeton d'agent haché ([ADR-0007](../adr/0007-communication-agent-serveur.md)) |
| `last_seen_at` | `timestamptz` | | Dernier heartbeat |
| `enrolled_at` | `timestamptz` | non nul | |
| `revoked_at` | `timestamptz` | | Agent révoqué si renseigné |

L'état **En ligne / Hors ligne** n'est pas stocké : une machine est hors ligne si `last_seen_at` date de plus de 90 secondes.

### Configuration

#### `watched_paths` — dossiers sensibles

| Colonne | Type | Contraintes | Description |
|---|---|---|---|
| `id` | `uuid` | PK | |
| `path` | `text` | non nul | Chemin absolu |
| `recursive` | `boolean` | non nul | Inclut les sous-dossiers |
| `agent_id` | `uuid` | FK `agents`, nullable | `NULL` = toutes les machines |
| `created_by` | `uuid` | FK `users` | |
| `created_at` | `timestamptz` | non nul | |

#### `whitelist_entries` — clés USB et programmes autorisés

| Colonne | Type | Contraintes | Description |
|---|---|---|---|
| `id` | `uuid` | PK | |
| `kind` | `text` | `usb_serial` ou `executable` | |
| `value` | `text` | non nul | Numéro de série ou chemin d'exécutable |
| `description` | `text` | | |
| `agent_id` | `uuid` | FK `agents`, nullable | `NULL` = toutes les machines |
| `created_by` | `uuid` | FK `users` | |
| `created_at` | `timestamptz` | non nul | |

Contrainte d'unicité sur (`kind`, `value`, `agent_id`).

**Globales avec exception par machine** : la configuration effective d'un agent est l'union des entrées globales (`agent_id IS NULL`) et de ses entrées propres (`agent_id = <son id>`). Ce fonctionnement vaut pour `watched_paths` et `whitelist_entries`.

#### `rules` — règles d'alerte

| Colonne | Type | Contraintes | Description |
|---|---|---|---|
| `id` | `uuid` | PK | |
| `name` | `text` | non nul | |
| `enabled` | `boolean` | non nul | |
| `kind` | `text` | `severity` ou `correlation` | |
| `severity` | `text` | `low`, `medium` ou `critical` | Niveau de l'alerte créée |
| `match` | `jsonb` | non nul | Condition sur le premier événement |
| `then_match` | `jsonb` | | Condition sur le second événement (corrélation) |
| `window_seconds` | `integer` | | Délai maximal entre les deux événements (corrélation) |
| `created_by` | `uuid` | FK `users` | |
| `created_at`, `updated_at` | `timestamptz` | non nul | |

Exemples de `match` :

```json
{ "probe": "file", "action": "deleted", "path_prefix": "/etc" }
```

Règle de corrélation du cahier des charges (exfiltration) :

| Champ | Valeur |
|---|---|
| `match` | `{ "probe": "usb", "action": "plugged", "whitelisted": false }` |
| `then_match` | `{ "probe": "file", "action": "copied_to_usb" }` |
| `window_seconds` | `120` |
| `severity` | `critical` |

#### `settings` — paramètres du serveur

| Colonne | Type | Contraintes | Description |
|---|---|---|---|
| `key` | `text` | PK | |
| `value` | `jsonb` | non nul | |
| `updated_by` | `uuid` | FK `users` | |
| `updated_at` | `timestamptz` | non nul | |

Paramètres prévus :

| Clé | Défaut | Description |
|---|---|---|
| `event_retention_days` | `null` | Durée de conservation des événements. `null` = conservation illimitée |

### Activité

#### `events` — événements bruts

| Colonne | Type | Contraintes | Description |
|---|---|---|---|
| `id` | `uuid` | PK | UUID v7 généré par l'agent |
| `agent_id` | `uuid` | FK `agents`, non nul | |
| `probe` | `text` | `usb`, `file` ou `process` | Sonde d'origine |
| `action` | `text` | non nul | Voir tableau ci-dessous |
| `occurred_at` | `timestamptz` | non nul | Heure sur le poste |
| `received_at` | `timestamptz` | non nul | Heure de réception par le serveur |
| `username` | `text` | | Utilisateur du poste |
| `whitelisted` | `boolean` | non nul | Résultat du filtrage par liste blanche |
| `details` | `jsonb` | non nul | Champs propres à la sonde |

L'identifiant étant généré par l'agent, un événement renvoyé après une coupure réseau est rejeté comme doublon par la clé primaire ([ADR-0007](../adr/0007-communication-agent-serveur.md)).

| Sonde | Actions | Contenu de `details` |
|---|---|---|
| `usb` | `plugged`, `removed` | `vendor_id`, `product_id`, `serial`, `name`, `mount_point` |
| `file` | `created`, `modified`, `deleted`, `copied_to_usb` | `path`, `sha256`, `destination` |
| `process` | `executed`, `package_installed` | `executable`, `pid`, `args`, `package`, `version` |

`details` est stocké tel que reçu et **échappé à l'affichage** (protection XSS sur les logs remontés).

#### `alerts` — alertes

| Colonne | Type | Contraintes | Description |
|---|---|---|---|
| `id` | `uuid` | PK | |
| `rule_id` | `uuid` | FK `rules` | Règle déclenchée |
| `agent_id` | `uuid` | FK `agents`, non nul | |
| `severity` | `text` | `low`, `medium` ou `critical` | Copiée depuis la règle au moment du déclenchement |
| `status` | `text` | voir ci-dessous | |
| `title` | `text` | non nul | |
| `assigned_to` | `uuid` | FK `users`, nullable | Analyste en charge |
| `created_at`, `updated_at` | `timestamptz` | non nul | |

Cycle de vie d'une alerte :

```
              prise en charge
   new ──────────────────────────► in_progress ──────► resolved
    │        (assigned_to = analyste)     │
    │                                     └──────────► false_positive
    └────────────────────────────────────────────────► false_positive
```

- Passer en `in_progress` renseigne `assigned_to` avec l'analyste qui prend l'alerte.
- Une alerte peut être réassignée à un autre analyste sans changer de statut.
- Chaque changement de statut ou d'assignation est enregistré dans `audit_log`.

La sévérité est copiée dans l'alerte pour qu'une modification ultérieure de la règle ne change pas les alertes passées.

#### `alert_events` — lien alertes ↔ événements

| Colonne | Type | Contraintes |
|---|---|---|
| `alert_id` | `uuid` | FK `alerts`, PK composite |
| `event_id` | `uuid` | FK `events`, PK composite |

Une alerte simple a un événement, une alerte de corrélation en a deux.

#### `alert_notes` — notes d'analyse

| Colonne | Type | Contraintes |
|---|---|---|
| `id` | `uuid` | PK |
| `alert_id` | `uuid` | FK `alerts`, non nul |
| `author_id` | `uuid` | FK `users`, non nul |
| `body` | `text` | non nul |
| `created_at` | `timestamptz` | non nul |

#### `audit_log` — journal d'audit

| Colonne | Type | Contraintes | Description |
|---|---|---|---|
| `id` | `bigint` | PK, auto-incrémenté | |
| `actor_id` | `uuid` | FK `users`, nullable | `NULL` = action du système |
| `action` | `text` | non nul | Ex. : `rule.update`, `alert.status_change`, `agent.revoke` |
| `entity_type` | `text` | non nul | Table concernée |
| `entity_id` | `text` | non nul | |
| `before` | `jsonb` | | État avant modification |
| `after` | `jsonb` | | État après modification |
| `created_at` | `timestamptz` | non nul | |

Table en ajout seul : aucune ligne n'est modifiée ni supprimée.

## Index

| Index | Usage |
|---|---|
| `events (agent_id, occurred_at DESC)` | Historique par poste |
| `events (probe, occurred_at DESC)` | Filtre par type de sonde |
| `events (occurred_at)` | Recherche par date, purge de rétention |
| `alerts (status, severity, created_at DESC)` | Liste des alertes du dashboard |
| `alerts (agent_id, created_at DESC)` | Alertes par poste |
| `alerts (assigned_to)` | Alertes d'un analyste |
| `alert_events (event_id)` | Retrouver les alertes d'un événement |
| `audit_log (entity_type, entity_id)` | Historique d'un objet |

## Rétention

- **Actuellement** : tous les événements sont conservés (`event_retention_days = null`).
- **Prévu** : une tâche périodique du serveur supprimera les événements plus anciens que `event_retention_days`, avec une valeur cible de 90 jours, modifiable par un administrateur depuis le dashboard.
- Les événements liés à une alerte (`alert_events`) ne sont pas purgés, pour garder le contexte des incidents.
- Toute modification de la durée de rétention est tracée dans `audit_log`.

## Conventions

- **Identifiants** : `uuid` partout, UUID v7 pour les événements. Exception : `audit_log` en `bigint`, pour garder un ordre strict.
- **Dates** : `timestamptz`, stockées en UTC.
- **Valeurs fixes** : `text` avec contrainte `CHECK` plutôt que des types `ENUM`, plus simples à faire évoluer dans les migrations.
- **Secrets** : mots de passe et jetons uniquement hachés.
- **Migrations** : versionnées dans `server/migrations/`.
