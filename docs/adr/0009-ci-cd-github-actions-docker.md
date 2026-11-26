# ADR-0009 : CI/CD avec GitHub Actions et Docker

- **Statut :** Accepté
- **Date :** 2026-11-19

## Contexte

Le cahier des charges impose : lint, tests et build à chaque pull request, fusion bloquée en cas d'échec, binaire de l'agent produit par la CI et déploiement automatique du serveur.

## Décision

- **GitHub Actions** pour la CI : lint, tests et build de l'agent et du serveur (Go) et du dashboard (TypeScript) à chaque PR.
- **Protection de `main`** : fusion impossible si la CI échoue ou sans relecture.
- **Docker Compose** pour lancer serveur, base et dashboard en local comme en déploiement.
- Le binaire de l'agent est publié comme **artefact de CI**, puis attaché aux versions taguées.

## Conséquences

- Les tests doivent pouvoir se lancer en une commande (`make test`).
- Un environnement de déploiement (VM ou serveur) est à prévoir pour le déploiement continu.
