# ADR-0006 : Temps réel via WebSocket

- **Statut :** Accepté
- **Date :** 2026-11-19

## Contexte

Les alertes doivent s'afficher sur le dashboard sans recharger la page, en moins de 500 ms après l'événement sur le poste.

## Options envisagées

- **WebSocket** : bidirectionnel, faible latence.
- **SSE (Server-Sent Events)** : plus simple, mais uniquement serveur → client.
- **Polling** : simple, mais trop lent et coûteux pour garantir 500 ms.

## Décision

Le serveur pousse les alertes et l'état des machines au dashboard par **WebSocket** (connexion authentifiée).

## Conséquences

- Le canal bidirectionnel permettra d'ajouter les actions de réponse à distance (bonus).
- Il faut gérer la reconnexion automatique côté client.
- La latence de bout en bout sera mesurée pendant les tests de charge.
