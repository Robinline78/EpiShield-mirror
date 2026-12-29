# Contrat d'API agent ↔ serveur

Référence commune entre l'agent (Rust) et le serveur (Go), qui ne partagent pas de code.

Décisions liées : [ADR-0007](../adr/0007-communication-agent-serveur.md), [ADR-0013](../adr/0013-appairage-des-agents.md). Champs des événements : [modèle de données](../architecture/data-model.md).

| Route | Authentification | Issue serveur |
|---|---|---|
| [`POST /api/v1/agents/pair`](#appairage) | Jeton d'appairage (corps) | #16 |
| [`POST /api/v1/agents/heartbeat`](#heartbeat) | Jeton d'agent | #18 |
| [`POST /api/v1/agents/events`](#événements) | Jeton d'agent | #17 |
| [`GET /api/v1/agents/config`](#configuration) | Jeton d'agent | #29 |

## Règles communes

- HTTPS en production, HTTP accepté uniquement en développement.
- Corps en JSON, encodé en UTF-8. Dates au format RFC 3339, en UTC (`2026-12-29T10:15:30.123Z`).
- Les champs inconnus sont ignorés, des deux côtés, pour pouvoir faire évoluer le format.
- Un champ facultatif peut être absent ou valoir `null` : les deux sont équivalents.
- Le caractère nul (`\u0000`) est refusé dans tous les textes : PostgreSQL ne peut pas le stocker.
- Après l'appairage, chaque requête porte l'en-tête `Authorization: Bearer <jeton d'agent>`.

Toutes les erreurs ont la même forme. Le texte est destiné aux logs : l'agent se base sur le code HTTP.

```json
{ "error": "invalid or expired pairing token" }
```

| Code | Signification | Réaction de l'agent |
|---|---|---|
| `400` | Requête invalide | Ne pas réessayer à l'identique, journaliser |
| `401` | Jeton refusé ou agent révoqué | Voir [Après un `401`](#après-un-401) |
| `413` | Corps trop volumineux | Réduire la taille du lot |
| `5xx` ou pas de réponse | Serveur indisponible | Réessayer avec un délai croissant |

### Après un `401`

Sur le heartbeat ou les événements, l'agent **reste en vie** : s'il s'arrêtait, systemd ou Docker le relancerait en boucle.

- Il affiche un message clair et suspend les envois d'événements. Les sondes continuent et les événements vont dans le cache.
- Il envoie un heartbeat **toutes les 5 minutes** au lieu de 30 secondes. Dès un `204`, il reprend le rythme normal et envoie son cache.
- Il **ne supprime jamais** son jeton d'agent de lui-même : la révocation peut être une erreur.

Pour réappairer la machine, l'administrateur génère un nouveau jeton d'appairage et redémarre l'agent avec. Au démarrage, si le jeton d'agent est refusé (`401`) et qu'un jeton d'appairage est configuré, l'agent tente **un seul** appairage :

- `201` : le nouveau jeton d'agent remplace l'ancien. Le serveur crée un nouvel agent, et les événements en cache lui sont rattachés.
- Sinon : l'ancien jeton est conservé et l'agent continue ses essais toutes les 5 minutes.

Si le jeton d'agent est accepté, le jeton d'appairage est ignoré.

## Appairage

`POST /api/v1/agents/pair`

Appelé au premier démarrage, ou pour réappairer une machine dont le jeton est refusé ([Après un `401`](#après-un-401)). Le jeton d'appairage est valable 15 minutes et utilisable une seule fois.

```json
{
  "pairing_token": "JETON_D_APPAIRAGE",
  "hostname": "poste-01",
  "os": "Debian GNU/Linux 12",
  "agent_version": "0.1.0"
}
```

| Champ | Obligatoire | Limite |
|---|---|---|
| `pairing_token` | Oui | 128 octets |
| `hostname` | Oui | 255 octets |
| `os` | Non | 255 octets |
| `agent_version` | Non | 64 octets |

Corps limité à 4 Kio.

Réponse `201` :

```json
{
  "agent_id": "0b8f8c1e-6c0e-4c3a-9d57-0f3f0a3f6b11",
  "agent_token": "JETON_D_AGENT"
}
```

`agent_token` n'est renvoyé qu'une fois : l'agent l'enregistre dans un fichier en permissions 600.

Erreurs : `400`, `401` (jeton inconnu, expiré ou déjà utilisé, sans distinction), `413`, `500`.

Si la réponse est perdue, le jeton peut déjà être consommé. Un nouvel essai renvoie alors `401` et il faut générer un nouveau jeton.

## Heartbeat

`POST /api/v1/agents/heartbeat`

Envoyé toutes les 30 secondes. Au-delà de 90 secondes sans signal, la machine est affichée « Hors ligne ».

```json
{
  "hostname": "poste-01",
  "os": "Debian GNU/Linux 12",
  "agent_version": "0.1.0"
}
```

Mêmes champs obligatoires et mêmes limites que pour l'appairage. Si `os` ou `agent_version` est absent ou `null`, la valeur déjà enregistrée est conservée. L'heure retenue est celle du serveur.

Réponse `204`, sans corps. Erreurs : `400`, `401`, `413`, `500`.

Un heartbeat manqué n'est pas mis en cache : l'agent attend le suivant.

## Événements

`POST /api/v1/agents/events`

De 1 à 500 événements par lot, corps limité à 1 Mio. Les événements sont envoyés du plus ancien au plus récent.

```json
{
  "events": [
    {
      "id": "019b69a4-5c1b-7d3e-8f10-2a4b6c8d0e12",
      "probe": "file",
      "action": "modified",
      "occurred_at": "2026-12-29T10:15:30.123Z",
      "username": "demo",
      "whitelisted": false,
      "details": { "path": "/watched/secret.txt", "sha256": "…" }
    }
  ]
}
```

| Champ | Obligatoire | Règle |
|---|---|---|
| `id` | Oui | UUID v7 généré par l'agent, identique à chaque renvoi |
| `probe` | Oui | `usb`, `file` ou `process` |
| `action` | Oui | Action autorisée pour la sonde (tableau ci-dessous) |
| `occurred_at` | Oui | Heure sur le poste. Toute date passée est acceptée, rejet au-delà de 24 h dans le futur |
| `username` | Non | 255 octets, `null` si inconnu |
| `whitelisted` | Non | `false` par défaut |
| `details` | Non | Objet JSON, 16 Kio maximum, `{}` par défaut. Clés non vérifiées. Nombres : 64 caractères et exposant de ±308 maximum |

| Sonde | Actions | Contenu de `details` |
|---|---|---|
| `usb` | `plugged`, `removed` | `vendor_id`, `product_id`, `serial`, `name`, `mount_point` |
| `file` | `created`, `modified`, `deleted`, `copied_to_usb` | `path`, `sha256`, `destination` |
| `process` | `executed`, `package_installed` | `executable`, `pid`, `args`, `package`, `version` |

Réponse `200` :

```json
{
  "accepted": 41,
  "duplicates": 1,
  "rejected": [{ "index": 7, "error": "invalid action for probe" }]
}
```

- `duplicates` : événements déjà reçus, à considérer comme envoyés.
- `rejected` : événements invalides, avec leur position dans le lot (à partir de 0). Un événement invalide ne bloque pas les autres.
- Après un `200`, l'agent retire **tout le lot** de son cache et journalise les rejets : les renvoyer donnerait le même résultat.

Erreurs, pour le lot entier : `400` (JSON illisible, lot vide ou trop grand), `401`, `413`, `500`. Dans ces cas, aucun événement n'est enregistré.

## Configuration

`GET /api/v1/agents/config`

Dossiers surveillés et listes blanches applicables à l'agent. Le format sera défini avec #29 et #25 (Suivi 3).
