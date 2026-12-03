# ADR-0002 : Agent de supervision en Go

- **Statut :** Remplacé par [ADR-0010](0010-agent-en-rust.md)
- **Date :** 2026-11-19

## Contexte

L'agent tourne en service léger sous Linux. Il doit écouter inotify, udev et /proc, fonctionner en continu et être livré par la CI sous forme de binaire ou de paquet.

## Options envisagées

- **Go** : binaire statique unique, concurrence simple (goroutines), bonnes bibliothèques (fsnotify, accès udev).
- **Rust** : très performant et sûr, mais courbe d'apprentissage plus forte.
- **Python** : rapide à écrire, mais nécessite un interpréteur sur le poste et consomme plus.

## Décision

L'agent est écrit en **Go** et tourne comme service **systemd**.

## Conséquences

- Déploiement simple : un seul binaire à copier et à lancer.
- Cross-compilation facile dans la CI.
- Les accès système (udev, inotify) doivent être isolés derrière des interfaces pour pouvoir les mocker dans les tests.
