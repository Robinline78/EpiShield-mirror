# ADR-0008 : Authentification des utilisateurs

- **Statut :** Proposé
- **Date :** 2026-11-19

## Contexte

L'accès au dashboard est protégé par identifiant et mot de passe, avec deux rôles : Administrateur et Analyste.

## Options envisagées

- **Hachage** : Argon2id ou bcrypt.
- **Session** : cookie de session côté serveur, ou JWT.

## Décision

- Les mots de passe sont hachés avec **Argon2id**.
- La session est un **JWT de courte durée** dans un cookie `HttpOnly`, `Secure` et `SameSite=Strict`.
- Les droits sont vérifiés par rôle (admin / analyste) sur chaque route de l'API.

## Conséquences

- Le cookie `HttpOnly` limite le vol de session en cas de XSS.
- Il faut une protection contre le brute-force (limitation du nombre de tentatives).
- La 2FA (bonus) pourra être ajoutée plus tard sans changer ce choix.
