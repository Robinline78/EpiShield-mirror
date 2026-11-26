# ADR-0007 : Communication agent ↔ serveur

- **Statut :** Accepté
- **Date :** 2026-11-19

## Contexte

L'agent doit s'appairer au serveur, envoyer ses événements et un heartbeat, et continuer à fonctionner hors ligne.

## Décision

- L'agent communique avec l'API REST en **HTTPS**.
- **Appairage** : l'administrateur génère un jeton à usage unique depuis le dashboard. L'agent l'échange contre un jeton d'agent propre, qui peut être révoqué.
- **Heartbeat** : un appel toutes les 30 secondes. Au-delà de 90 secondes sans signal, la machine passe « Hors ligne ».
- **Cache hors-ligne** : si le serveur est injoignable, l'agent stocke les événements dans un fichier SQLite local et les renvoie dans l'ordre au retour de la connexion.

## Conséquences

- Les jetons sont stockés hachés côté serveur.
- Le fichier de configuration de l'agent est lisible uniquement par root (permissions 600).
- Le serveur doit ignorer les doublons lors d'une resynchronisation (identifiant unique par événement).
