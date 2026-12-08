<p align="center"><img src="webdesk-browser/logo.png" alt="Webdesk" width="220"></p>

# Webdesk — add-ons Home Assistant

Dépôt d'add-ons pour [Home Assistant](https://www.home-assistant.io/).

| Add-on | Version | Description |
|---|---|---|
| [**Webdesk Browser**](webdesk-browser/DOCS.md) | 0.2.0 | Navigateur web à onglets dans le panneau latéral, avec page d'accueil de favoris, pour accéder à vos sites internes. |

## Installation

1. Dans Home Assistant : **Paramètres → Add-ons → Boutique des add-ons**.
2. Menu **⋮** (en haut à droite) → **Dépôts**.
3. Ajoutez `https://github.com/ZephyrOff/webdesk-HA` puis **Ajouter**.
4. Actualisez la page : **Webdesk Browser** apparaît en bas de la boutique. Installez-le, démarrez-le
   (activez « Afficher dans la barre latérale »).

> La première installation **compile l'add-on sur votre machine** (Rust) : comptez plusieurs minutes,
> davantage sur un petit matériel ARM. Les mises à jour suivantes réutilisent le cache de dépendances.
> Si le dépôt est privé, ajoutez-le avec une URL contenant un jeton d'accès.

## Versions

Versionnement sémantique (`MAJEUR.MINEUR.CORRECTIF`), version courante : **0.2.0**.

Pour publier une nouvelle version :

1. Mettre à jour `version` dans `webdesk-browser/config.yaml` **et** `webdesk-browser/app/Cargo.toml`
   (Home Assistant détecte la mise à jour grâce à `config.yaml`).
2. Documenter les changements dans `webdesk-browser/CHANGELOG.md`.
3. Committer, puis étiqueter et pousser :

   ```sh
   git tag -a vX.Y.Z -m "vX.Y.Z"
   git push origin main --tags
   ```

## Développement

Le code Rust est dans `webdesk-browser/app/` ; l'interface (JS sans build) dans
`webdesk-browser/app/static/`. Le proxy (`src/proxy.rs`, `src/proxy_shim.js`) est partagé avec le
projet webdesk : `tools/sync-proxy.sh` le recopie depuis `../src`.

Test local (hors Home Assistant) :

```sh
cd webdesk-browser/app
ALLOWED_PEER=any DATA_DIR=./data LISTEN=127.0.0.1:8099 cargo run
```

`ALLOWED_PEER=any` désactive la restriction à l'IP de la passerelle ingress : **uniquement pour le
développement**. Hors ingress, l'interface fonctionne à `http://127.0.0.1:8099/`.
