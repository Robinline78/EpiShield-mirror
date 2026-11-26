# ADR-0003 : Backend en TypeScript avec Fastify

- **Statut :** Proposé
- **Date :** 2026-11-19

## Contexte

Le serveur expose une API REST sécurisée, gère l'authentification, le moteur de règles, l'audit et la diffusion temps réel vers le dashboard.

## Options envisagées

- **TypeScript + Fastify** : même langage que le front, rapide, validation des schémas intégrée.
- **TypeScript + NestJS** : très structuré, mais plus lourd à mettre en place.
- **Go** : même langage que l'agent, mais moins pratique pour partager des types avec le front.

## Décision

Le backend est écrit en **TypeScript** avec **Fastify**.

## Conséquences

- Les types (alertes, événements) peuvent être partagés entre le serveur et le dashboard.
- La validation des entrées par schéma aide contre les injections (OWASP).
- Deux langages dans le projet (Go et TypeScript), donc deux chaînes de lint et de tests dans la CI.
