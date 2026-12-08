# Changelog

Format inspiré de [Keep a Changelog](https://keepachangelog.com/fr/1.1.0/), versionnement
[SemVer](https://semver.org/lang/fr/).

## [0.2.0] - 2026-12-08

### Ajouté
- Options **`dns_primary`** et **`dns_secondary`** : serveurs DNS utilisés par le navigateur pour
  résoudre les noms des sites (utile quand le résolveur de Home Assistant ne connaît pas vos noms
  internes, par exemple s'il est lui-même votre serveur DNS). Les serveurs configurés sont
  interrogés dans l'ordre ; le résolveur de Home Assistant n'est qu'un repli. S'applique aussi
  aux WebSocket.
- Le rapport **ⓘ** affiche la résolution DNS du site (serveurs configurés et résolveur système).
- Quand un site est injoignable, une page explicative (cause réelle : DNS, certificat, délai…)
  remplace l'erreur JSON brute.

## [0.1.2] - 2026-12-08

### Ajouté
- Bouton **ⓘ** (diagnostic) dans la barre d'outils : rapport copiable (version, en-têtes ingress,
  requête de test, état et taille de l'iframe, erreurs JavaScript de la page) pour comprendre une
  page qui ne s'affiche pas.
- Option `log_level` (`info` / `debug`) : en `debug`, chaque requête relayée est journalisée.
  Les documents HTML et les erreurs HTTP sont journalisés dès `info`.
- Les erreurs JavaScript des pages relayées sont conservées pour le diagnostic.

### Modifié
- Les pages réécrites déclarent leur encodage (`<meta charset="utf-8">`) : la passerelle ingress de
  Home Assistant retire le paramètre `charset` de l'en-tête `Content-Type`.

## [0.1.1] - 2026-12-08

### Corrigé
- L'image pouvait embarquer un binaire vide (le cache de dépendances du `Dockerfile` n'était pas
  invalidé par les vraies sources) : l'add-on démarrait puis s'arrêtait aussitôt, sans aucun log.
  La compilation est maintenant forcée et vérifiée (`--version`) pendant la construction de l'image.

### Ajouté
- Message de démarrage dans les logs de l'add-on, option `--version`, arrêt propre sur SIGTERM.

## [0.1.0] - 2026-12-08

Première version.

### Ajouté
- Navigateur à onglets dans le panneau latéral de Home Assistant (ingress, administrateurs).
- Page d'accueil avec favoris (ajout, modification, suppression), enregistrés dans `/data`.
- Barre d'adresse libre avec historique, boutons précédent/suivant/recharger, ouverture dans un
  nouvel onglet du navigateur, mémorisation des onglets.
- Proxy inverse intégré : réécriture HTML/CSS, vrai chemin restitué aux applications JS, relais
  WebSocket, cookies conservés côté add-on, navigations JavaScript ramenées dans le proxy.
- Option `allow_invalid_certs` (désactivée par défaut) pour les certificats auto-signés.
- Accès limité à la passerelle ingress de Home Assistant (172.30.32.2).
