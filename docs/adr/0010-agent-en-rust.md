# ADR-0010 : Agent de supervision en Rust

- **Statut :** Accepté
- **Date :** 2026-12-02
- **Remplace :** [ADR-0002](0002-agent-en-go.md)

## Contexte

L'agent tourne en service léger sous Linux, en root, sur chaque poste supervisé. Il doit écouter inotify, udev et /proc, fonctionner en continu et être livré par la CI sous forme de binaire ou de paquet. L'ADR-0002 avait proposé Go ; la décision est revue avant l'écriture du premier code.

## Options envisagées

- **Rust** : sûreté mémoire garantie à la compilation, pas de ramasse-miettes, empreinte mémoire et CPU minimale, binaire statique unique (cible musl). Bonnes bibliothèques : `notify` (inotify), `procfs`, `tokio`. Courbe d'apprentissage plus forte.
- **Go** : binaire statique, concurrence simple, même langage que le serveur (ADR-0003), mais runtime et GC embarqués.
- **Python** : rapide à écrire, mais nécessite un interpréteur sur le poste et consomme plus.

## Décision

L'agent est écrit en **Rust** et tourne comme service **systemd**. Il est compilé en binaire statique pour la cible `x86_64-unknown-linux-musl`.

## Conséquences

- Un agent qui tourne en root sur chaque poste profite directement de la sûreté mémoire : pas de dépassement de tampon ni d'use-after-free dans le code sûr.
- Déploiement simple : un seul binaire statique à copier et à lancer.
- Deux langages côté back (Rust pour l'agent, Go pour le serveur) : la conséquence « code partagé entre agent et serveur » de l'ADR-0003 ne s'applique plus. Le protocole agent ↔ serveur (ADR-0007) doit être décrit dans un contrat écrit (spec ou doc d'API) et implémenté des deux côtés.
- La CI (ADR-0009) doit ajouter une chaîne Rust pour l'agent : `cargo fmt --check`, `cargo clippy`, `cargo test`, `cargo build --release`.
- Pour garder un binaire statique, on évite les crates qui dépendent d'une bibliothèque C système (OpenSSL, libudev) : TLS via `rustls`, uevents USB lus directement par netlink. SQLite peut être compilé dans le binaire (feature `bundled` de `rusqlite`).
- Les accès système (udev, inotify, /proc) restent isolés derrière des traits pour pouvoir les mocker dans les tests.
