# ADR-0013 : Appairage et authentification des agents

- **Statut :** Proposé
- **Date :** 2026-12-29

## Contexte

L'[ADR-0007](0007-communication-agent-serveur.md) prévoit l'échange d'un jeton d'appairage à usage unique contre un jeton d'agent révocable. Il reste à fixer le comportement du serveur : usage unique garanti même en cas de requêtes simultanées, réponse à un jeton refusé et stratégie de test.

## Options envisagées

- **Réponse à un jeton refusé** : une réponse `401` unique, ou un code par cas (inconnu, expiré, déjà utilisé).
- **Tests** : PostgreSQL réel, ou base simulée (mocks).

## Décision

- L'appairage se fait dans **une seule transaction** : la ligne du jeton est verrouillée (`SELECT … FOR UPDATE`), vérifiée, l'agent est créé, puis le jeton est marqué comme utilisé.
- Un jeton refusé renvoie **toujours le même `401`**. La raison exacte est écrite uniquement dans les logs du serveur, sans le jeton.
- Le jeton d'agent est aléatoire, renvoyé **une seule fois** et stocké haché en **SHA-256**. Un hachage lent (Argon2id) est inutile ici : le jeton a au moins 128 bits d'aléa, contrairement à un mot de passe.
- Le jeton d'agent n'expire pas. Il est valable jusqu'à sa révocation (`revoked_at`).
- Le jeton d'agent est vérifié **en base à chaque requête**, sans cache : une révocation s'applique immédiatement.
- Un jeton d'agent absent, inconnu ou révoqué renvoie lui aussi **le même `401`**, avec la raison uniquement dans les logs.
- Les tests de l'API utilisent un **PostgreSQL réel**, avec un schéma isolé par test.

Le format des échanges est décrit dans le [contrat d'API](../api/agent-serveur.md).

## Conséquences

- Deux requêtes simultanées avec le même jeton ne créent qu'un seul agent.
- Le message d'erreur côté agent reste générique (« jeton invalide ou expiré ») : il faut consulter les logs du serveur pour connaître la cause.
- Si la réponse est perdue après la validation de la transaction, le jeton est consommé : il faut en générer un nouveau et révoquer l'agent inutilisé.
- Réappairer une machine crée un nouvel agent. L'ancien garde son historique.
- Lancer les tests du serveur nécessite Docker ou un PostgreSQL accessible.
