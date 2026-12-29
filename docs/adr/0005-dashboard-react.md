# ADR-0005 : Dashboard web en React

- **Statut :** Remplacé par [ADR-0012](0012-dashboard-angular.md)
- **Date :** 2026-11-19

## Contexte

Le dashboard doit être responsive (PC et smartphone), mis à jour en temps réel et conforme aux WCAG 2.2 AA.

## Options envisagées

- **React + Vite** : écosystème large, bonnes bibliothèques de composants accessibles.
- **Vue** : plus simple à prendre en main, écosystème un peu plus réduit.
- **Rendu serveur classique** : moins adapté aux mises à jour en direct.

## Décision

Le dashboard est une application **React + TypeScript**, construite avec **Vite**.

## Conséquences

- Chaque composant doit respecter les règles d'accessibilité (HTML sémantique, focus visible, aria-live pour les alertes critiques).
- Un audit automatique (axe / Lighthouse) est ajouté à la CI.
- Pas d'application mobile native : un seul code responsive.
