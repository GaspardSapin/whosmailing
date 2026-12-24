[English](README.md)

<img src="app/src-tauri/icons/128x128.png" width="96" alt="Icône de WhosMailing">

# WhosMailing

WhosMailing montre qui remplit votre boîte Gmail, sous forme de carte : plus la case est grande, plus un expéditeur prend de
place. Vous regroupez par adresse ou par domaine, filtrez par année ou par libellé, et envoyez à la corbeille de Gmail les
messages que vous choisissez. Le programme tourne sur votre propre ordinateur.

![La carte de WhosMailing, dessinée à partir de données de démonstration inventées](docs/images/map-fr.png)

## Ce qu’il fait, et ne fait jamais

- Il lit, pour chaque message, l’expéditeur, le destinataire, la taille, la date, les libellés et les marques de lecture.
  L’analyse ne marque rien comme lu.
- Il ne déplace des messages que si vous le demandez, après une fenêtre de confirmation, et seulement vers la corbeille de
  Gmail. Gmail les y garde 30 jours, puis les supprime définitivement.
- Il ne supprime jamais lui-même un message définitivement, et ne vide jamais la corbeille de Gmail.
- Il ne télécharge ni le texte de vos messages ni le contenu des pièces jointes, et ne garde aucun objet.
- L’analyse facultative des pièces jointes reçoit de Gmail les noms des fichiers joints, ainsi que l’objet d’un message
  lui-même joint à un autre. WhosMailing les écarte sans les enregistrer.

## Télécharger

Pour **Windows 11**, sur la [page des versions](../../releases/latest) (*Releases*) :

| Fichier | Pour qui |
|---|---|
| `WhosMailing_<version>_x64-setup.exe` | **recommandé** : l’installateur, pour votre seul utilisateur, sans droits d’administrateur |
| `WhosMailing-<version>-windows-x86_64.zip` | portable : on décompresse et on lance, sans installer ; contient aussi la ligne de commande |

La même page contient `SHA256SUMS` et le code source de la version. Il n’y a pas de version Linux ni macOS.

## Installer

1. Téléchargez l’installateur depuis la [page des versions](../../releases/latest).
2. Vérifiez le fichier (conseillé). Dans un terminal ouvert dans le dossier de téléchargement, tapez
   `certutil -hashfile <nom du fichier> SHA256` et comparez le résultat avec la ligne de ce fichier dans `SHA256SUMS`. Cela
   montre que le fichier est arrivé intact ; cela ne prouve pas qui l’a fait.
3. Lancez l’installateur. Windows peut afficher **« Windows a protégé votre ordinateur »** : le programme n’est **pas
   signé** avec un certificat payant, Windows ne connaît donc pas son auteur. Si vous l’avez téléchargé depuis la page
   ci-dessus et que la vérification concorde, choisissez *Informations complémentaires*, puis *Exécuter quand même*. En cas
   de doute, ne le lancez pas.
4. Démarrez WhosMailing depuis le menu Démarrer. Tant qu’aucun compte n’est connecté, il montre des données de
   démonstration inventées.

Il n’y a pas de mise à jour automatique : pour mettre à jour, téléchargez et lancez le nouvel installateur.

## Connecter votre Gmail

WhosMailing demande un **mot de passe d’application** : 16 lettres que Google crée pour un seul programme. Ne saisissez
jamais votre mot de passe Google habituel.

1. Activez la validation en deux étapes de votre compte Google.
2. Dans WhosMailing, cliquez sur *Ajouter un compte*. Dans l’onglet *Mot de passe d’application*, cliquez sur *Ouvrir la
   page Google*, nommez le mot de passe d’application `WhosMailing` et créez-le.
3. Collez les 16 lettres avec votre adresse Gmail, cliquez sur *Ajouter le compte*, puis *Analyser ma boîte*.

À savoir avant :

- Un mot de passe d’application donne un **accès complet à vos messages** (lire, envoyer, supprimer) et n’a pas de date
  d’expiration. Google recommande *Connexion avec Google* partout où elle est disponible.
- Google ne propose pas les mots de passe d’application aux comptes professionnels ou scolaires, aux comptes sous
  Protection Avancée, ni à ceux dont la seule seconde étape est une clé de sécurité. Ces personnes pourront peut-être
  utiliser *Connexion avec Google*, qui demande une [configuration technique](docs/GOOGLE-SETUP.fr.md). Cela n’a pas été
  essayé avec un tel compte, et Google ou votre organisation peuvent le bloquer.
- Pour retirer l’accès : *Se déconnecter* dans WhosMailing, **puis supprimez le mot de passe d’application dans votre compte
  Google** (« Sécurité », « Mots de passe d’application »). WhosMailing ne peut pas le supprimer à votre place.

Plus de détails, et que faire en cas d’échec : [guide d’utilisation](docs/USER-GUIDE.fr.md).

## Confidentialité

- Rien n’est envoyé à l’auteur : pas de serveur, pas de compte, pas de télémétrie, pas de recherche de mise à jour.
- L’application elle-même ne se connecte qu’à Google, pour vous identifier et lire ou déplacer vos messages.
- Ce qu’elle garde (ni texte, ni objet, ni pièce jointe) reste dans une base de données sur votre ordinateur.
- Votre mot de passe d’application est gardé dans le Gestionnaire d’identification de Windows.
- Ce téléchargement direct ne passe pas par le Microsoft Store. Windows et son composant d’affichage web suivent vos propres
  réglages de diagnostic Windows, et pourraient envoyer un rapport de plantage à Microsoft.

Détails et limites des protections (en anglais) : [`SECURITY.md`](SECURITY.md).

## Limites

- C’est un **logiciel récent**. L’usage sur un vrai Gmail a été essayé par **un utilisateur sur un compte**, avec des
  versions précédentes ; tout le reste est testé contre un Gmail simulé. Essayez d’abord l’envoi à la corbeille sur un
  message sans importance.
- **Windows seulement.** Windows 11 ; Windows 10 n’a pas été essayé.
- Les programmes ne sont pas signés et ne se mettent pas à jour seuls.
- Les tailles des pièces jointes sont des estimations.
- Ce qui a été essayé ou non (en anglais) : [relevé de vérification](docs/VERIFICATION.md).

## Désinstaller

D’abord *Se déconnecter* de chaque compte, et supprimez le mot de passe d’application chez Google. Retirez ensuite
WhosMailing dans les Paramètres de Windows, *Applications* (ou supprimez le dossier décompressé). La désinstallation ne
supprime pas vos données : pour les retirer aussi, supprimez `%APPDATA%\WhosMailing` et
`%LOCALAPPDATA%\local.whosmailing.desktop`. Détails :
[guide d’utilisation](docs/USER-GUIDE.fr.md).

## Construire depuis les sources

Il faut Windows avec Git Bash, Rust (rustup), les outils de compilation C++ de Visual Studio, Node 24, Python 3 et GNU Make.
Dans le dossier du projet, tout étant enregistré :

```sh
make install
make dist
```

Les paquets sont écrits dans `dist/`. Plan des dossiers : voir le [README anglais](README.md#build-from-source).

## Crédits

WhosMailing est une réalisation indépendante inspirée de [Purgatorius](https://github.com/louis49/purgatorius) par
[louis49](https://github.com/louis49) (AGPL-3.0), et ne contient rien de son code.

## Licence

AGPL-3.0 uniquement ([`LICENSE`](LICENSE)). Si vous distribuez une version compilée, ou faites tourner une version modifiée
pour d’autres sur un réseau, vous devez leur donner les sources. Les licences des composants inclus sont dans
`THIRD-PARTY-NOTICES.md`.

WhosMailing **n’est ni affilié à Google, ni approuvé par Google**. Gmail est une marque de Google.
