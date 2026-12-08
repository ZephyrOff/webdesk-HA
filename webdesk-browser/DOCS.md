# Webdesk Browser

Un navigateur web à onglets dans le panneau latéral de Home Assistant, pour accéder à vos sites
et applications internes (domotique, NAS, hyperviseur, outils maison…) depuis n'importe où où vous
accédez à Home Assistant.

## Utilisation

1. Démarrez l'add-on (option « Démarrer au boot » conseillée).
2. Cliquez sur **Navigateur** dans le panneau latéral de Home Assistant.
3. Saisissez une adresse dans la barre (`192.168.1.10:8080`, `nas.local`, `https://exemple.fr`…)
   ou cliquez sur un favori de la page d'accueil.

Sans schéma (`http://`/`https://`), `http://` est ajouté pour les adresses locales (IP, nom sans
point, port explicite) et `https://` pour les autres.

### Page d'accueil et favoris

Un nouvel onglet (bouton **+**) ou le bouton **⌂** affiche la page d'accueil avec vos favoris :

- **+ Ajouter** crée un favori (nom + adresse) ;
- **☆** dans la barre d'outils ajoute (ou retire) la page courante ;
- survolez une tuile pour la **modifier** (✎) ou la **supprimer** (✕) ;
- clic du milieu ou Ctrl+clic : ouvre dans un nouvel onglet.

Les favoris sont enregistrés dans le stockage de l'add-on (`/data/favorites.json`) : ils survivent
aux redémarrages et aux mises à jour, et sont inclus dans les sauvegardes de Home Assistant.
Les onglets ouverts et l'historique de saisie sont mémorisés dans le navigateur.

## Option

| Option | Défaut | Rôle |
|---|---|---|
| `allow_invalid_certs` | `false` | Accepte les certificats HTTPS invalides (auto-signés) pour **tous** les sites ouverts. À n'activer que si nécessaire. |
| `dns_primary` | *(vide)* | Adresse IP du serveur DNS interrogé **en premier** pour résoudre les noms des sites. |
| `dns_secondary` | *(vide)* | Adresse IP du serveur DNS interrogé si le primaire ne répond pas. |
| `log_level` | `info` | `debug` journalise chaque requête relayée (onglet **Journal** de l'add-on). |

### DNS

Par défaut, l'add-on résout les noms avec le résolveur de Home Assistant. Si celui-ci ne connaît
pas vos noms internes (par exemple parce que Home Assistant est lui-même votre serveur DNS, ou
qu'un add-on DNS comme AdGuard/Pi-hole n'est pas joignable de cette façon), renseignez
`dns_primary` (et au besoin `dns_secondary`) avec l'IP de votre serveur DNS, par exemple
`192.168.1.1`.

- Les serveurs sont interrogés **dans l'ordre**, sur le port 53 (UDP puis TCP).
- Le résolveur de Home Assistant reste un **repli** : les noms propres à Home Assistant
  (`homeassistant.local.hass.io`…) restent utilisables.
- Seules les adresses IP sont acceptées (IPv4 ou IPv6) ; une valeur invalide est ignorée et
  signalée dans le Journal et dans le rapport **ⓘ**.
- Vous pouvez aussi saisir directement l'adresse IP du site (`192.168.1.20:8080`) : aucune
  résolution n'est alors nécessaire.

## Une page ne s'affiche pas ?

0. Si le site est injoignable, la page affichée indique la cause (nom non résolu, certificat refusé,
   délai dépassé…).
1. Cliquez sur **ⓘ** dans la barre d'outils : le rapport indique la réponse du site (code HTTP,
   début du contenu), l'état de la page affichée et les erreurs JavaScript. Copiez-le pour le partager.
2. Passez `log_level` à `debug`, rechargez la page, puis ouvrez l'onglet **Journal** de l'add-on : on y
   voit chaque requête relayée avec son code HTTP.
3. Ouvrez les outils de développement du navigateur (F12) : la console et l'onglet Réseau de la page
   montrent les ressources bloquées.

## Fonctionnement et limites

Les pages sont relayées par un proxy intégré à l'add-on (les sites ne sont pas contactés par votre
navigateur) : cela permet d'afficher des sites qui interdisent l'intégration en iframe et d'atteindre
des services qui ne sont joignables que depuis le réseau de Home Assistant.

- Les cookies des sites sont conservés **dans l'add-on**, jamais envoyés au navigateur ni mélangés
  avec ceux de Home Assistant. Le cookie de session de Home Assistant n'est jamais transmis aux sites.
- Les WebSocket sont relayés (interfaces temps réel).
- Limites : les sites qui bloquent les requêtes venant d'un serveur (anti-bot), les très grosses
  applications, et les pages qui chargent un module JavaScript par un chemin absolu
  (`import('/chemin.js')`) peuvent ne pas s'afficher correctement.

## Sécurité

L'add-on ne répond qu'à la passerelle ingress de Home Assistant (`172.30.32.2`) : l'authentification
est celle de Home Assistant, et le panneau est réservé aux administrateurs. Comme tout navigateur,
il peut atteindre toute adresse joignable depuis l'hôte Home Assistant ; n'exposez donc pas Home
Assistant à des utilisateurs que vous ne souhaitez pas voir accéder à votre réseau interne.

## Version

Voir `CHANGELOG.md`. La version de l'add-on suit le [versionnement sémantique](https://semver.org/lang/fr/).
