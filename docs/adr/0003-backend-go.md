# ADR-0003 : Backend en Go

- **Statut :** Accepté
- **Date :** 2026-11-26

## Contexte

Le serveur expose une API REST sécurisée, gère l'authentification, le moteur de règles, l'audit et la diffusion temps réel vers le dashboard.

## Options envisagées

- **Go** : même langage que l'agent, binaire unique, bonnes performances et concurrence native (goroutines) pour les WebSockets et l'ingestion d'événements.
- **TypeScript + Fastify** : même langage que le front, validation des schémas intégrée, mais un langage de plus côté serveur.
- **TypeScript + NestJS** : très structuré, mais plus lourd à mettre en place.

## Performances

Le serveur reçoit en continu les événements et heartbeats de nombreux agents, évalue les règles et pousse les alertes en WebSocket : la charge est à la fois I/O (réseau, base) et CPU (moteur de règles).

- **Parallélisme** : le runtime Go répartit les goroutines sur tous les cœurs par défaut (`GOMAXPROCS`). Node.js exécute le JavaScript sur un seul thread (event loop) : un traitement CPU long bloque toutes les requêtes, sauf à passer par des `worker_threads` ou plusieurs processus ([Encore, *Node.js vs Go*](https://encore.dev/articles/nodejs-vs-go-backend)).
- **Concurrence** : une goroutine par connexion (WebSocket, agent) reste un modèle simple et peu coûteux, plus léger qu'un thread système même s'il n'est pas gratuit ([matklad, *Goroutines Are Not Significantly Smaller Than Threads*](https://matklad.github.io/2021/03/12/goroutines-are-not-significantly-smaller-than-threads.html)).
- **Latence du GC** : le ramasse-miettes de Go est concurrent, avec des pauses très courtes, ce qui limite les pics de latence sur le temps réel ([Go Blog, *Go GC: Prioritizing low latency and simplicity*](https://go.dev/blog/go15gc) ; [golang-dev, *Sub-millisecond GC pauses*](https://groups.google.com/g/golang-dev/c/Ab1sFeoZg_8)).
- **Débit HTTP brut** : Go et Fastify sont tous deux parmi les options rapides de leur écosystème. Les micro-benchmarks mesurent surtout le coût du framework et ne représentent pas une charge réelle ([Fastify benchmarks](https://github.com/fastify/benchmarks) ; [TechEmpower Framework Benchmarks](https://www.techempower.com/benchmarks/)). Pour une API surtout I/O, l'écart reste modéré ; il se creuse quand le travail CPU augmente.

Ces éléments viennent de sources externes : les performances réelles d'EpiShield seront vérifiées par nos propres tests de charge (voir ADR-0006).

## Décision

Le backend est écrit en **Go**, avec la bibliothèque standard `net/http` (routeur de Go 1.22+).

## Conséquences

- Un seul langage pour l'agent et le serveur : code partagé possible (types des événements, protocole agent ↔ serveur) et une seule chaîne de lint/tests côté back.
- Le serveur est livré sous forme d'un binaire unique, simple à mettre dans une image Docker légère.
- Les types ne sont pas partagés automatiquement avec le dashboard : il faudra les maintenir à la main ou les générer (par exemple depuis une spec OpenAPI).
- La validation des entrées (OWASP) doit être faite explicitement, sans schémas intégrés au framework.
