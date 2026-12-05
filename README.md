# Padeck

Stream deck perso et auto-hébergé : un petit agent tourne sur le PC Windows, le téléphone (iPhone, Android, tablette) affiche une grille de boutons dans le navigateur et pilote le PC sur le réseau local. Pas de compte, pas de cloud, pas de licence.

## Installation (Windows)

1. Copier `padeck.exe` où on veut (ex. `%LOCALAPPDATA%\Padeck\`) et le lancer.
   Au premier lancement : `padeck.exe --editor` ouvre directement l'éditeur.
2. Une icône apparaît dans la zone de notification (près de l'horloge) :
   clic gauche = éditeur, clic droit = menu (lancer avec Windows, dossier de données, quitter).
3. Si l'éditeur affiche la bannière orange **pare-feu**, cliquer sur « Autoriser » et accepter la demande Windows.
   Si elle signale un réseau **Public**, passer la connexion en « Réseau privé » dans les paramètres Windows.

## Appairer l'iPhone

1. Éditeur → **Appareils** → **Appairer un appareil** : un QR code + un code à 6 chiffres (valable 5 min, usage unique).
2. Scanner le QR avec l'appareil photo → Safari s'ouvre → **Appairer**.
3. Bouton **Partager** → **Sur l'écran d'accueil** : Padeck s'ouvre ensuite en plein écran comme une appli.
   (L'adresse ajoutée contient la clé de l'appareil : ne pas la partager.)

Un appareil se révoque à tout moment depuis l'onglet Appareils.

## Boutons et actions

Clic sur une case pour l'éditer, glisser-déposer pour déplacer. Chaque bouton enchaîne une ou plusieurs actions :

| Action | Détail |
|---|---|
| Raccourci clavier | `ctrl+shift+m`, `win+l`, `alt+f4`, `f13`… (bouton « Capturer » pour l'enregistrer au clavier) |
| Taper du texte | Unicode complet (accents, emojis), retours à la ligne = Entrée |
| Média / volume | lecture/pause, piste suivante/précédente, volume ±, couper le son |
| Lancer un programme / fichier | `.exe`, `.lnk`, document, dossier ; arguments facultatifs |
| Ouvrir une adresse web | navigateur par défaut (marche aussi pour `steam://`, `spotify:`…) |
| Script PowerShell | lancé sans fenêtre |
| Pause | entre deux actions (ms) |
| Discord | micro / casque on-off, quitter / rejoindre un salon vocal (voir ci-dessous) |
| Aller à la page / Retour | dossiers de boutons |

**Boutons à bascule** : deux apparences (ex. micro vert / rouge). L'état bascule à chaque appui ; seul Discord en connexion directe renvoie son état réel.

### Discord

Deux modes, au choix dans **Réglages → Discord** :

**Connexion directe (recommandé)** : Padeck parle au client Discord du PC. Micro et casque basculent pour de vrai, les boutons suivent l'état réel (même si on coupe le micro depuis Discord), et on peut quitter ou rejoindre un salon vocal.
Discord n'ouvre cette connexion qu'au propriétaire de l'appli : chacun crée la sienne (5 min, une seule fois).

1. <https://discord.com/developers/applications> → **New Application** → « Padeck ».
2. **OAuth2** → *Redirects* → **Add Redirect** → `http://localhost` → **Save Changes**.
3. Copier le **Client ID**, puis **Reset Secret** et copier le **Client Secret** ; les coller dans Padeck et enregistrer.
4. Discord affiche « Padeck veut accéder à… » → **Autoriser**. L'autorisation est mémorisée (et renouvelée automatiquement).

Le secret et les jetons restent dans `config.json` sur le PC ; l'éditeur ne les renvoie jamais.

**Raccourcis clavier** : Discord → Paramètres → Raccourcis clavier → *Ajouter un raccourci* → « Activer/désactiver le micro », cliquer dans la case du raccourci puis appuyer sur le bouton **Micro** du téléphone. Même chose pour « Activer/désactiver le son » avec **Casque**. Par défaut `ctrl+shift+f13` / `ctrl+shift+f14` (aucun clavier physique n'a ces touches). Pas de retour d'état dans ce mode.

### Voicemod

Réglages → **Voicemod** : coche « Piloter Voicemod » et colle ta clé *Control API* (gratuite : formulaire sur <https://control-api.voicemod.net/getting-started/>, la clé arrive par e-mail ; chacun la sienne). Padeck récupère alors tes voix et tes sons : action **Voicemod** → *Choisir une voix* (avec son image), *Jouer un son*, changeur de voix / m'entendre / effets de fond / micro on-off, voix au hasard, arrêter les sons. Les boutons suivent l'état réel de Voicemod.

Sans clé : **+ Page modèle… → Voicemod** crée une page en raccourcis clavier (`ctrl+alt+f13` à `f24`) à associer dans Voicemod → Paramètres → Raccourcis (pas de retour d'état).

### Spotify

- **Sans compte** : touches média + information en direct **Lecture en cours** (titre, artiste, pochette lus dans Windows : marche aussi avec YouTube, Deezer…).
- **Compte connecté** (Spotify exige Premium pour le propriétaire de l'appli depuis 2026) : Réglages → Spotify, crée une appli sur <https://developer.spotify.com/dashboard> avec l'adresse de redirection affichée (`http://127.0.0.1:8787/spotify/callback`), colle le Client ID puis **Connecter Spotify**. Actions : j'aime, lecture/pause, suivant/précédent, aléatoire, répétition, lancer une playlist/album/titre (lien « Partager »). États relus toutes les 3 s.

### OBS Studio

OBS → Outils → **Paramètres du serveur WebSocket** → activer, puis copier le mot de passe dans Réglages → OBS. Actions : changer de scène, enregistrement (et pause), stream, caméra virtuelle, sauvegarder le replay, transition en mode studio, couper une source audio, afficher/masquer une source. Les boutons s'allument selon l'état réel (scène à l'antenne, REC, en direct…). **+ Page modèle… → OBS** crée un bouton par scène.

### Informations en direct

Sur n'importe quel bouton : **Information en direct** → processeur, mémoire, carte graphique, température GPU (NVIDIA), débit réseau, lecture en cours, heure, date. Jauge colorée, mise à jour chaque seconde. Modèle **Système et musique** prêt à l'emploi.

### Deck complet

Pages → **+ Page modèle… → ⭐ Deck complet** remplace tout le deck par une disposition prête à l'emploi (5 × 3) : micro et casque Discord, voix Voicemod on/off, lecture en cours, heure, contrôles média, puis des dossiers Voicemod, Spotify, OBS, Système et Outils. Les pages sont construites d'après les applis connectées (tes voix Voicemod, tes scènes OBS) ; le deck précédent est téléchargé en sauvegarde avant d'être remplacé.

### Partager un deck entre potes

Réglages → **Exporter le profil** produit un `.json` à envoyer ; l'autre fait **Importer un profil**. Les images importées ne sont pas incluses (les emojis, si).

## Sécurité

- L'éditeur et l'API d'administration ne répondent qu'au PC lui-même (127.0.0.1).
- Les téléphones utilisent un jeton par appareil (stocké haché côté PC), obtenu via un code à usage unique (5 essais max).
- Le trafic est en HTTP clair sur le réseau local : à réserver au réseau de la maison.

## Mises à jour

L'éditeur vérifie les nouvelles versions publiées sur GitHub et affiche une bannière ; le bouton **Mettre à jour** télécharge l'exe, vérifie son empreinte SHA-256, le remplace et redémarre Padeck (les téléphones se reconnectent seuls). Vérification manuelle : Réglages → Mises à jour.

## Données

`%APPDATA%\Padeck\` : `config.json` (réglages, appareils), `profile.json` (pages et boutons), `icons\`, `padeck.log`.

## Développement

```sh
cargo run                       # agent sous Linux : les touches sont simulées dans le journal
cargo test
cargo zigbuild --release --target x86_64-pc-windows-gnu   # padeck.exe
```

Variables : `PADECK_DIR` (dossier de données). Le client (`web/client`) et l'éditeur (`web/editor`) sont du HTML/JS sans build, intégrés au binaire.

## Feuille de route

- Twitch (marqueur, clip, chat)
- Changement de page automatique selon le jeu au premier plan
- Boîtier Raspberry Pi (écran tactile en kiosque, puis boutons physiques)
