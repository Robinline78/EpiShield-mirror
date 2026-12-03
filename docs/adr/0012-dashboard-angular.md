# ADR-0012 : Dashboard web en Angular

- **Statut :** Accepté
- **Date :** 2026-12-03
- **Remplace :** [ADR-0005](0005-dashboard-react.md)

## Contexte

Le dashboard doit être responsive (PC et smartphone), mis à jour en temps réel par WebSocket ([ADR-0006](0006-temps-reel-websocket.md)), protégé par authentification avec deux rôles (Administrateur, Analyste) et conforme aux WCAG 2.2 AA. Il affiche des données remontées par les agents (chemins de fichiers, noms de périphériques, noms de processus) qui doivent être traitées comme non fiables (XSS, OWASP Top 10). L'ADR-0005 avait proposé React ; la décision est revue avant l'écriture du premier code du dashboard.

## Options envisagées

- **Angular** : framework complet et structuré (routage, formulaires, client HTTP, injection de dépendances, tests intégrés), TypeScript natif. Le CDK fournit des outils d'accessibilité prêts à l'emploi (`LiveAnnouncer` pour `aria-live`, gestion du focus, `FocusTrap`). RxJS intégré, adapté aux flux WebSocket. Échappement et assainissement automatiques des données affichées dans les templates. Plus verbeux, courbe d'apprentissage plus forte.
- **React + Vite** : écosystème très large, mais une bibliothèque à choisir pour chaque besoin (routage, formulaires, état, requêtes), donc plus de décisions et d'hétérogénéité.
- **Vue** : plus simple à prendre en main, écosystème un peu plus réduit.

## Décision

Le dashboard est une application **Angular + TypeScript**, générée et construite avec l'**Angular CLI**.

- Composants **standalone** et **signals** pour l'état local.
- **Angular CDK** (`@angular/cdk/a11y`) pour l'accessibilité.
- Flux temps réel exposés sous forme d'`Observable` RxJS par un service dédié.

## Conséquences

- Structure imposée par le framework (modules de fonctionnalités, services, guards de route) : code homogène entre les deux membres du binôme et facile à relire en PR.
- Les rôles sont appliqués côté client par des **guards de route** et un **intercepteur HTTP** qui ajoute le jeton ; la vérification réelle des droits reste faite par le serveur.
- Les templates Angular échappent par défaut les valeurs interpolées : les données des agents ne sont jamais injectées via `innerHTML` ni `bypassSecurityTrust*`.
- Les alertes critiques sont annoncées via `LiveAnnouncer` ; chaque composant respecte les règles d'accessibilité (HTML sémantique, focus visible, information jamais portée uniquement par la couleur).
- La reconnexion WebSocket automatique est gérée dans le service temps réel (opérateurs RxJS `retry` avec délai).
- La CI (ADR-0009) ajoute une chaîne Node pour le dashboard : `ng lint` (angular-eslint), `ng test`, `ng build`, et un audit d'accessibilité automatique (axe / Lighthouse). Les dépendances sont verrouillées par `package-lock.json`.
- Bundle initial plus lourd qu'avec React : à surveiller avec les budgets de build d'Angular et le chargement différé des routes.
- Pas d'application mobile native : un seul code responsive.
