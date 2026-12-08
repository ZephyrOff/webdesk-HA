# Changelog

Format inspiré de [Keep a Changelog](https://keepachangelog.com/fr/1.1.0/), versionnement
[SemVer](https://semver.org/lang/fr/).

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
