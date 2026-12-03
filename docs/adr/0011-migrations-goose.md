# ADR-0010 : Migrations de base de données avec goose

- **Statut :** Proposé
- **Date :** 2026-11-29

## Contexte

Le schéma PostgreSQL ([modèle de données](../architecture/data-model.md)) doit être versionné dans le dépôt ([ADR-0004](0004-base-postgresql.md)) et appliqué de la même façon en local, en CI et en déploiement continu, sans étape manuelle.

## Options envisagées

- **goose** : migrations en fichiers `.sql` simples (montée et descente dans le même fichier), utilisable en CLI ou comme bibliothèque Go, compatible pgx.
- **golang-migrate** : très répandu, mais deux fichiers par migration (`up` et `down`) et une intégration comme bibliothèque moins directe.
- **Atlas** : approche déclarative (on décrit le schéma voulu, l'outil calcule les différences), puissant mais plus complexe à prendre en main.
- **SQL à la main** : aucune dépendance, mais pas de suivi des migrations déjà appliquées.

## Décision

Les migrations sont gérées avec **goose**, utilisé comme bibliothèque dans le serveur.

- Les fichiers sont dans `server/migrations/`, nommés `NNNNN_description.sql` (numérotation séquentielle).
- Les migrations sont intégrées au binaire du serveur (`embed`) et appliquées automatiquement au démarrage.
- La CLI `goose` reste disponible en développement pour créer une migration ou revenir en arrière.

## Conséquences

- Le schéma est écrit en SQL pur, lisible et relu en PR comme le reste du code.
- Aucune commande à lancer au déploiement : le serveur met la base à jour avant d'accepter des requêtes.
- goose enregistre les migrations appliquées dans la table `goose_db_version`.
- Une migration déjà fusionnée sur `main` n'est jamais modifiée : toute correction passe par une nouvelle migration.
- La numérotation séquentielle peut créer des conflits si deux branches ajoutent une migration en même temps : le second à fusionner renumérote la sienne.
