*[English](USER-GUIDE.md)*

# Guide d’utilisation

Les détails derrière le court `README.md` du projet : où se trouvent les fichiers, ce que veut dire chaque erreur, comment
retirer WhosMailing. Uniquement des faits ; ce qui n’a jamais été exécuté est signalé comme tel. Les textes de l’interface
cités ci-dessous sont ceux de la version française.

## Si vous utilisiez MailScan

WhosMailing s’appelait MailScan jusqu’à la version 0.10.0 ; le nom a changé parce que le produit de sécurité du courrier
d’une autre entreprise le porte. **WhosMailing est un nouveau programme.** Il ne lit, ne déplace et ne supprime rien de ce
que MailScan a laissé sur votre ordinateur : ni sa base de données, ni ses réglages, ni le code enregistré dans le
Gestionnaire d’identification de Windows. L’installer ne retire pas non plus MailScan. Faites le passage à la main, dans
cet ordre (personne n’a encore fait ce passage, ces étapes n’ont donc jamais été exécutées) :

1. Dans **MailScan**, terminez ou abandonnez tous les envois à la corbeille encore en attente (cet historique ne vous
   suivra pas).
2. Dans MailScan, *Se déconnecter* pour chaque compte.
3. Désinstallez MailScan.
4. Installez WhosMailing et connectez-vous. Avec un mot de passe d’application, il vous en faudra un **nouveau**, car
   Google n’affiche un code qu’une seule fois. Avec *Connexion avec Google*, importez de nouveau votre fichier client
   (`whosmailing auth client --import FILE`). Puis *Analyser ma boîte* pour refaire l’analyse, et relancez l’analyse des
   pièces jointes si vous la voulez.
5. Supprimez l’ancien code dans votre compte Google (« Sécurité », « Mots de passe d’application »).
6. Quand vous êtes satisfait, supprimez à la main l’ancien dossier `%APPDATA%\MailScan` (il contient les métadonnées de
   vos messages et, si vous avez utilisé *Connexion avec Google*, le fichier client avec son secret), un éventuel ancien
   dossier portable, et toute entrée `MailScan` restée dans le Gestionnaire d’identification.

*Pour les utilisateurs avancés, facultatif :* pour garder les données analysées au lieu de refaire l’analyse, fermez les
deux programmes et copiez `mailscan.db`, avec `mailscan.db-wal` et `mailscan.db-shm` s’ils existent, depuis
`%APPDATA%\MailScan\MailScan\data\` vers `%APPDATA%\WhosMailing\WhosMailing\data\`, en nommant les copies
`whosmailing.db`, `whosmailing.db-wal` et `whosmailing.db-shm`. Le compte indique alors que son code est absent de cet
ordinateur tant que vous ne l’avez pas saisi de nouveau. Cela a été testé sur une base d’exemple seulement, jamais sur une
vraie.

## Une version Microsoft Store (plus tard, non disponible)

Aucune version Microsoft Store n’est disponible. Un paquet est préparé pour plus tard et n’a jamais été installé :
ce qui suit vient du code et de la documentation de Microsoft, pas d’un essai.

- Windows 11 seulement. Pas de ligne de commande dans cette version. Le Store l’installe et la met à jour ; l’application ne
  cherche jamais elle-même de mises à jour. L’application elle-même n’envoie rien à son auteur ; pour une application du
  Store, Microsoft peut recueillir des données d’usage et de plantage selon vos réglages Windows et en communique une partie
  à l’éditeur.
- **Elle ne partage aucune donnée avec la version installateur ou zip.** Elle a ses propres dossiers (`WhosMailingStore`) et
  ses propres entrées dans le Gestionnaire d’identification (`WhosMailing.Store`). Elle démarre sans compte : vous vous
  reconnectez (un nouveau mot de passe d’application, ou le même code collé à nouveau). Une seule des deux versions suffit ;
  se déconnecter dans l’une ne déconnecte pas l’autre.
- *Connexion avec Google* y lit son propre fichier client,
  `%APPDATA%\WhosMailingStore\WhosMailingStore\config\oauth-client.json`, que vous y placez à la main (la commande
  `--import` écrit dans le dossier de l’autre version), ou les deux variables d’environnement.
- Pour la retirer : **déconnectez d’abord chaque compte**, puis désinstallez depuis Windows. Windows devrait supprimer ses
  fichiers ; une entrée du Gestionnaire d’identification dont vous ne vous êtes pas déconnecté reste. **Non vérifié.**

## La langue

L’application parle français et anglais. Le bouton en haut à droite montre un globe et le nom de la langue en cours ; il
ouvre un menu de toutes les langues prises en charge, chacune écrite dans sa propre langue. Le choix s’applique aussitôt
et il est retenu. Au premier démarrage, l’application prend la langue de votre système si elle la propose, sinon
l’anglais. Le bouton est désactivé pendant un envoi à la corbeille. La ligne de commande reste en anglais.

## Premier démarrage : connecter votre Gmail

Il vous faut une adresse Gmail et environ cinq minutes. WhosMailing ne vous demande jamais votre mot de passe Google
habituel : il demande un **code de 16 lettres que Google crée pour lui**, appelé *mot de passe d’application*. Traitez ce
code comme un mot de passe : l’écran indique qu’il donne accès à tous vos messages (lire, envoyer, supprimer). Sous *À
savoir sur ce code*, l’application ajoute que le code n’a pas de date d’expiration, que vous ne devez ni le partager ni le
garder ailleurs, que changer votre mot de passe Google l’annule, et que vous pouvez aussi le supprimer chez Google à tout
moment.

1. **Activez la validation en deux étapes** de votre compte Google (compte Google, « Sécurité »). Si elle est déjà
   activée, continuez.
2. **Créez le code.** Dans WhosMailing, cliquez sur *Ajouter un compte*. Le premier onglet, *Mot de passe
   d’application*, présente les trois étapes. Cliquez sur *Ouvrir la page Google* : votre navigateur habituel ouvre la
   page de Google pour les mots de passe d’application (son adresse est `myaccount.google.com/apppasswords`, tirée des
   pages d’aide de Google et pas encore vérifiée par les développeurs sur un vrai compte). Donnez au code le nom
   `WhosMailing` et créez-le. Google affiche 16 lettres, souvent en quatre groupes.
3. **Collez-le.** De retour dans WhosMailing, saisissez votre adresse Gmail, collez les 16 lettres (les espaces ne
   comptent pas, pas plus que les caractères invisibles qu’une copie depuis une page web peut emporter) et cliquez sur
   *Ajouter le compte*. Le champ est vidé aussitôt et le code n’est plus jamais affiché. Le code est peut-être encore dans
   le presse-papiers de Windows : appuyez sur Windows + V, puis « Effacer tout » (le formulaire le dit).
4. **Analysez.** Une fois le compte connecté, cliquez sur *Analyser ma boîte*. WhosMailing lit seulement l’expéditeur, la
   taille, la date et les libellés de chaque message (jamais le texte, l’objet ni les pièces jointes), et la carte se
   remplit pendant qu’il travaille. Seule l’analyse facultative des pièces jointes reçoit davantage : les noms des fichiers
   joints, ainsi que l’objet d’un message lui-même joint à un autre. WhosMailing les écarte sans les enregistrer.

Si quelque chose ne se passe pas comme écrit ici, regardez le tableau qui suit.

### Ce qui ne marche pas, et que faire

| Ce que vous voyez | Ce que cela veut dire | Que faire |
|---|---|---|
| Google n’affiche pas la page des mots de passe d’application, ou vous envoie sur une autre page | la validation en deux étapes n’est pas encore activée sur ce compte | faites d’abord l’étape 1, puis rouvrez la page |
| *Ce n’est pas un mot de passe d’application* | le texte n’est pas fait de 16 lettres minuscules (les blancs et les caractères invisibles sont ignorés, rien de visible ne l’est : un chiffre ou une lettre qui ressemble à une autre est refusé) ; un mot de passe Google ordinaire est refusé exprès, avant que quoi que ce soit ne parte chez Google | copiez de nouveau le code depuis la page de Google ; ne saisissez jamais votre mot de passe habituel |
| *Gmail a refusé ce mot de passe d’application* | Google n’a pas accepté le code. WhosMailing ne réessaie pas tant que vous n’avez pas saisi un nouveau code, exprès : des échecs répétés peuvent bloquer un compte | créez un nouveau code, vérifiez que l’IMAP est activé dans les paramètres de Gmail, collez le nouveau |
| la carte du compte indique *Mot de passe d’application refusé : saisissez-en un nouveau* | le code a été annulé chez Google (vous l’avez supprimé, ou **vous avez changé votre mot de passe Google, ce qui annule tous les mots de passe d’application**), ou Google a cessé de l’accepter | créez un nouveau code et utilisez le menu de la carte, *Saisir un nouveau mot de passe d’application* |
| la méthode n’est pas proposée pour votre compte | Google ne donne pas de mots de passe d’application aux **comptes professionnels ou scolaires**, aux comptes inscrits au **programme Protection Avancée**, ni à ceux dont la seule seconde étape est une **clé de sécurité** | vous pourrez peut-être utiliser *Connexion avec Google* (le second onglet), qui demande votre propre client OAuth Google : [`GOOGLE-SETUP.fr.md`](GOOGLE-SETUP.fr.md). Jamais essayé avec un tel compte ; Google ou votre organisation peuvent le bloquer |

### Retirer l’accès

Deux choses, dans cet ordre, car l’application ne peut pas faire la seconde à votre place :

1. Dans WhosMailing, menu de la carte, *Se déconnecter*. WhosMailing supprime le code de cet ordinateur, ainsi que toute
   entrée de connexion Google de la même adresse (il garde les données de vos messages dans sa base ; supprimez la base
   comme décrit plus bas si vous voulez aussi les effacer).
2. Chez Google, ouvrez « Sécurité » dans votre compte, puis « Mots de passe d’application » (la page ci-dessus) et
   supprimez le code nommé `WhosMailing`. **WhosMailing ne peut pas annuler le code chez Google.** Tant que vous ne l’avez
   pas supprimé là-bas, il continue de fonctionner pour tout programme qui en a une copie.

### Les limites, honnêtement

- **Le code donne un accès complet à vos messages**, pas seulement en lecture : tout ce qui le détient peut lire, envoyer
  et supprimer des messages dans ce compte Gmail. Il n’a ni date d’expiration ni limite de portée. La connexion propre à
  Google (*Connexion avec Google*) est plus sûre sur ces deux points, et **Google la recommande lui-même partout où elle
  est disponible** ; la voie par mot de passe d’application existe parce qu’elle ne demande aucune configuration
  technique.
- WhosMailing garde le code **uniquement dans le coffre de mots de passe du système** (sous Windows : le *Gestionnaire
  d’identification*, une entrée nommée `WhosMailing`, utilisateur `apppassword:<your address>`). Il n’est ni dans un
  fichier ni dans la base de données. Il ne voyage que vers le serveur de messagerie de Gmail, par une connexion chiffrée.
- Quand vous le collez, il passe par la fenêtre de l’application. L’application ne peut pas effacer toute trace d’un texte
  copié : **l’historique du presse-papiers de Windows (Windows + V) peut garder le code** ; videz-le ensuite avec
  « Effacer tout ».
- WhosMailing ne réessaie jamais après un refus du code par Google, et vous en demande un nouveau. Il fait au plus une
  tentative par connexion ouverte, aucune ensuite : si un code est annulé pendant qu’une analyse tourne, quelques
  tentatives (une par connexion ouverte) peuvent déjà avoir eu lieu.
- **Si vous remplacez une façon de vous connecter par l’autre** pour la même adresse, l’application dit ce que devient
  l’ancien accès. Un ancien accès *Connexion avec Google* est retiré par WhosMailing dans la mesure du possible, et
  l’application vous le dit quand elle n’y est pas arrivée (retirez-le alors dans votre compte Google, « Sécurité », puis
  « Applications tierces ayant accès au compte »). Un ancien mot de passe d’application **fonctionne encore tant que vous
  ne l’avez pas supprimé chez Google** : l’application le dit et ne peut jamais l’annuler elle-même.
- **Essayé une fois sur un vrai compte Gmail.** Le 2026-12-23, l’utilisateur s’est connecté avec un vrai mot de passe
  d’application avec MailScan 0.10.0, l’ancien nom, et cela a fonctionné. Tout le reste de cette façon de se connecter
  n’a été testé que contre un Gmail simulé, et la saisie masquée de la ligne de commande n’a jamais été essayée à la main.
  Si la connexion échoue d’une manière qui n’est pas décrite ici, merci de signaler ce que dit l’application.

## Où se trouvent les fichiers

| Quoi | Windows | Linux | macOS |
|---|---|---|---|
| La base de données (`whosmailing.db`, trouvée par l’application et la ligne de commande sans rien demander) | `%APPDATA%\WhosMailing\WhosMailing\data\` | `~/.local/share/whosmailing/` | `~/Library/Application Support/app.WhosMailing.WhosMailing/` |
| Le fichier client OAuth `oauth-client.json` (seulement pour *Connexion avec Google* ; un mot de passe d’application n’en a pas besoin) | `%APPDATA%\WhosMailing\WhosMailing\config\` | `~/.config/whosmailing/` | `~/Library/Application Support/app.WhosMailing.WhosMailing/` |
| Le secret de connexion : le jeton d’actualisation Google, **ou** le mot de passe d’application | Gestionnaire d’identification, service `WhosMailing`, utilisateur `google:<your address>` (Google) ou `apppassword:<your address>` (mot de passe d’application) | Secret Service, mêmes noms | Trousseau, mêmes noms |
| Le profil de la vue web (cache de la fenêtre de bureau) | `%LOCALAPPDATA%\local.whosmailing.desktop\` (**chemin non vérifié**) | non vérifié | non vérifié |

La version du Microsoft Store utilise ses propres emplacements (**non vérifiés**, le paquet n’a jamais été installé) : base
`%APPDATA%\WhosMailingStore\WhosMailingStore\data\`, fichier client `%APPDATA%\WhosMailingStore\WhosMailingStore\config\oauth-client.json`, profil de la vue web
`%LOCALAPPDATA%\WhosMailingStore\WhosMailingStore\data\`, secrets sous le service `WhosMailing.Store`. Windows devrait
garder ce qu’elle écrit dans le stockage privé du paquet et le supprimer à la désinstallation.

`whosmailing auth client` affiche la source de client utilisée ; `whosmailing scan status` affiche ce que contient la base.
Les chemins Linux et macOS viennent du code et n’ont jamais été regardés sur ces systèmes. Pendant qu’elle est utilisée,
`whosmailing.db` est accompagnée de `whosmailing.db-wal`, `whosmailing.db-shm` et `whosmailing.db.lock` ; `--force` de
`demo generate` laisse des sauvegardes `whosmailing.db.bak*`.

## Ce que fait chaque action sur Gmail

| Action | Sur Gmail | Sur votre disque |
|---|---|---|
| Se connecter avec un mot de passe d’application | `AUTHENTICATE PLAIN` par la connexion chiffrée (jamais `LOGIN`), puis `LIST` des dossiers ; aucun nouvel essai après un refus | la ligne du compte, une marque de la méthode, le code dans le coffre |
| Se connecter avec Google | la page de consentement, puis `LIST` des dossiers | la ligne du compte, le jeton dans le coffre |
| *Analyser* | `EXAMINE` et `UID FETCH ... BODY.PEEK[HEADER.FIELDS (FROM TO DATE)]` sur « Tous les messages » | une ligne par message |
| *Synchroniser* | `UID FETCH ... CHANGEDSINCE`, `UID SEARCH UID lo:hi` | mises à jour et retraits de lignes locales |
| *Analyser les pièces jointes* | `UID FETCH ... (UID BODYSTRUCTURE)` | un type, un nombre et une taille estimée par message |
| Envoi à la corbeille, essai à blanc | `UID FETCH` en lecture seule de la liste figée | rien |
| Envoi à la corbeille, confirmé | `SELECT` une fois par connexion, `UID MOVE <set> <Trash>` par 500 | les lignes déplacées sont retirées localement |

Rien d’autre n’est jamais envoyé : une garde sur la connexion refuse toute autre commande avant qu’elle n’atteigne le
réseau.

Le bouton *Synchroniser* en bas de la barre latérale synchronise le compte affiché, comme celui de la carte du compte. Il
est grisé quand ce n’est pas possible (aucun compte, première analyse non faite, plusieurs comptes affichés, autre
opération en cours...), et son infobulle dit pourquoi.

## Arrêter et reprendre

L’analyse, la synchronisation et l’analyse des pièces jointes enregistrent au fur et à mesure. Arrêtez avec le bouton
*Arrêter* (ou Ctrl-C en ligne de commande) ; la même commande reprend. Le code de sortie 9 de la ligne de commande veut
dire « arrêté ou incomplet, progression enregistrée : relancez ». Si Gmail change l’identité de la boîte (`UIDVALIDITY`),
l’analyse recommence d’elle-même.

## Dépannage

| Texte dans l’application | Cause | Que faire |
|---|---|---|
| *Aucun client OAuth Google n’est configuré.* | WhosMailing n’a trouvé ni les deux variables ni `oauth-client.json` | [`GOOGLE-SETUP.fr.md`](GOOGLE-SETUP.fr.md) ; enregistrez le fichier, puis réessayez (pas besoin de redémarrer pour le fichier) |
| Google dit `access_denied` (*Google n’a pas accordé l’accès*) | votre adresse n’est pas un *utilisateur test* de votre écran de consentement | ajoutez-la dans la console Google Cloud |
| `redirect_uri_mismatch` | le client n’est pas de type *Application de bureau* | créez un client de type application de bureau |
| *L’autorisation a expiré ou a été retirée* | l’expiration à 7 jours du mode Test, ou vous avez révoqué l’accès | reconnectez-vous |
| *Impossible d’ouvrir le navigateur par défaut* | pas de navigateur par défaut (machine sans écran) | `whosmailing auth login --no-browser`, ouvrez l’adresse affichée dans un navigateur qui peut atteindre la machine |
| *Le coffre de mots de passe du système est inaccessible* | sous Windows, le Gestionnaire d’identification ne répond pas ; sous WSL ou un Linux sans écran, aucun service de trousseau n’existe | sous Windows, redémarrez l’ordinateur, puis réessayez ; sous Linux, installez et déverrouillez un service de trousseau : il n’y a volontairement aucun fichier de secours (un mot de passe d’application y est aussi enregistré) |
| *Mot de passe d’application refusé* sur la carte, ou *Gmail a refusé ce mot de passe d’application* | voir « Ce qui ne marche pas » plus haut | créez un nouveau mot de passe d’application ; WhosMailing ne réessaie pas |
| *Impossible de joindre Google* | pas de réseau, ou un pare-feu | vérifiez la connexion ; le programme n’utilise aucun proxy |
| Analyse impossible : *Le dossier « Tous les messages »* ou *« Messages envoyés » est masqué* | les réglages IMAP de Gmail (« Paramètres », « Libellés ») masquent le dossier | affichez-le, puis réessayez |
| *Une analyse est déjà en cours* | une autre exécution détient `whosmailing.db.lock` (code de sortie 3, `busy`) | attendez-la ou arrêtez-la |
| *Cette base a été créée par une version plus récente* | retour à une version plus ancienne | installez le WhosMailing le plus récent ; revenir à une version antérieure n’est pas pris en charge |
| *La base de données est illisible ou endommagée* | fichier endommagé ou étranger ; WhosMailing ne l’a pas modifié | restaurez votre copie de `whosmailing.db` |
| Envoi à la corbeille : *Cet envoi a expiré* / *ne correspond plus* | un envoi préparé il y a plus de 24 h, ou la liste a changé | préparez-le de nouveau |
| Envoi à la corbeille : *n’est pas disponible dans cette version sur ce système* (hors Windows) | la fenêtre de confirmation de bureau n’y a pas été vue fonctionner : l’application prépare et vérifie donc un envoi, mais refuse le déplacement | utilisez `whosmailing trash ...` |

Le texte français exact de chaque message se trouve dans la feuille de relecture que `make locale-sheet` écrit.

## Envoyer des messages à la corbeille, pas à pas

1. Choisissez un élément de la carte (un expéditeur, un domaine, une année...), puis *Envoyer à la corbeille*. WhosMailing
   fige la liste (100 000 messages au maximum) et indique combien de messages suivis, de brouillons et de messages envoyés
   il a laissés de côté.
2. L’essai à blanc relit la liste auprès de Gmail, en lecture seule. Un message disparu est sauté ; un message devenu
   suivi ou brouillon est protégé ; un message différent derrière un même UID arrête tout et rien n’est écrit.
   Au-delà de 1 000 messages, l’application vous demande en plus de saisir leur nombre (avec ou sans le séparateur de
   milliers) avant que le bouton ne soit utilisable ; elle le dit quand le nombre n’est pas le bon.
3. Une fenêtre du système demande confirmation ; *Annuler* est le premier bouton et le bouton par défaut, une réponse
   donnée en moins d’une seconde est refusée, et après toute fenêtre qui ne s’est pas terminée par un oui, la suivante
   attend 3 secondes.
4. Les messages vont dans la Corbeille de Gmail par tranches de 500. Gmail les y garde 30 jours, puis
   les supprime définitivement. Pour annuler, restaurez-les depuis la Corbeille de Gmail avant ce délai : WhosMailing n’a pas de fonction d’annulation, et ne liste ni ne vide jamais la Corbeille de
   Gmail. Le panneau *Envois à la corbeille* de WhosMailing (ouvert par le bouton *Corbeille* de l’en-tête) montre les
   envois faits par WhosMailing, pas le contenu de la Corbeille de Gmail.

Le 2026-12-22, l’utilisateur a fait un vrai envoi avec l’application de bureau MailScan 0.9.0, fenêtre comprise ; les
messages sont arrivés dans la Corbeille de Gmail, mais la 0.9.0 l’a mal annoncé (corrigé dans la 0.9.1). Le
2026-12-23, avec WhosMailing 0.11.0 installé par l’installateur, l’utilisateur a envoyé de vrais messages à la corbeille et
l’application a annoncé le bon nombre (le nombre de messages et les autres détails n’ont pas été notés). Faites d’abord
l’essai sur un seul message auquel vous ne tenez pas. Les outils des développeurs n’exécutent jamais d’envoi à la corbeille
sur un vrai compte. Non vérifié : si l’application confirme à chaque fois un déplacement sur un vrai Gmail, la réponse exacte de Gmail à `UID MOVE`, ses limites de taille, un vrai
ralentissement pendant un déplacement, un déplacement de milliers de vrais messages, des boîtes de 1 000 000 de vrais
messages, l’exactitude des types et des tailles de pièces jointes par rapport aux propres comptes de Gmail, et tout ce qui
concerne macOS.

### « WhosMailing n’a pas pu confirmer le déplacement »

Après un déplacement, WhosMailing demande à Gmail si les messages ont quitté « Tous les messages ». Quand Gmail les montre
encore, la carte de résultat dit que WhosMailing n’a pas pu confirmer le déplacement de N messages, qu’ils sont peut-être
déjà dans la Corbeille, et quoi faire :

1. Ouvrez la **Corbeille** dans Gmail et cherchez les messages. S’ils y sont, le déplacement a réussi.
2. Mettez WhosMailing à jour, de l’une de ces deux façons. Dans l’application, ouvrez le panneau *Envois à la corbeille*
   (bouton *Corbeille* de l’en-tête, section *En attente*), cliquez sur *Reprendre* pour cet envoi puis sur *Mettre à
   jour* : WhosMailing voit que les messages envoyés plus tôt ne sont plus dans « Tous les messages », les note comme
   déplacés et les retire de la carte. **Rien n’est déplacé et aucune fenêtre de confirmation ne s’ouvre.** Ou cliquez sur
   *Synchroniser* : un message qui n’est plus dans « Tous les messages » disparaît alors de la carte, et une relance
   ultérieure du même envoi le compte comme déplacé.
3. Si la carte dit que des messages *restent à déplacer ou à vérifier* (*Il reste N messages à déplacer ou à vérifier*),
   l’exécution s’est arrêtée après une tranche que Gmail montrait encore et n’en a pas envoyé d’autre ; le nombre peut
   inclure des messages qui ont été envoyés et dont le résultat n’est pas encore connu. Vérifiez la Corbeille comme
   ci-dessus, puis relancez (*Reprendre*) : il en va de même en ligne de commande, où `whosmailing trash status` affiche ce
   nombre dans sa colonne WAITING.
4. Relancer le même envoi est sans risque : WhosMailing vérifie d’abord chaque message et ne déplace que ce qui est encore
   dans « Tous les messages ». Il n’envoie jamais deux fois le même message au cours d’une même exécution.

Si les messages ne sont à aucun des deux endroits, rien n’a été perdu du côté de Gmail : WhosMailing ne fait qu’envoyer à
la corbeille et ne supprime jamais rien.

## Avertissements de Windows, connexion à 7 jours et rapports de plantage

- **Les programmes ne sont pas signés.** Windows SmartScreen peut afficher « Windows a protégé votre ordinateur » quand
  vous lancez l’installateur ou `whosmailing-app.exe` (et un navigateur peut signaler l’archive zip téléchargée). Vérifiez
  d’abord le téléchargement avec `SHA256SUMS` (cela prouve que le fichier est intact, pas qui l’a fabriqué), puis
  choisissez « Informations complémentaires », « Exécuter quand même ».
- **Se reconnecter au bout de 7 jours (seulement avec *Connexion avec Google*).** Un mot de passe d’application n’expire
  pas. Tant que votre propre application OAuth Google est en mode *Test*, Google fait expirer la connexion au bout de
  7 jours ; WhosMailing dit alors *L’autorisation a expiré ou a été retirée*. Reconnectez-vous depuis la carte du compte.
  Cela n’a jamais été observé jusqu’au bout sur un vrai compte.
- **Rapports de plantage de la vue web.** La fenêtre de bureau est dessinée par WebView2 de Microsoft, un programme à
  part. WhosMailing coupe ses connexions d’arrière-plan (l’application empaquetée a été enregistrée ne contactant que
  `tauri.localhost` et `ipc.localhost`), mais la partie de WebView2 qui écrit les rapports de plantage n’est pas coupée :
  selon le réglage de diagnostic de Windows, elle peut envoyer un rapport à Microsoft après un plantage de la vue web.
  C’est un risque résiduel noté, non traité (l’arrêter demanderait du code COM `unsafe` et deux nouvelles dépendances) ;
  une mesure sur une version empaquetée a montré le gestionnaire de plantage démarrer sans adresse d’envoi : un envoi
  semble donc peu probable, sans que ce soit démenti. Le rapport d’erreurs propre à Windows n’est pas couvert non plus.
  Seul Windows a été observé ; les vues web de Linux et de macOS ne l’ont jamais été.

## Désinstaller, et ce qui reste sur le disque

Cette section concerne l’installateur et le zip ; pour la version du Store, voir [sa section](#une-version-microsoft-store-plus-tard-non-disponible).

Le désinstallateur (ou la suppression du zip extrait) ne supprime jamais vos données. Sa seule case, *Supprimer les
données de l’application* (décochée par défaut ; le libellé vient du désinstallateur généré par Tauri et n’a pas encore
été lu par le test de l’installateur), retire **uniquement le profil de la vue web**, un cache d’affichage. Cochée ou non,
elle ne supprime **jamais** la base de données, le fichier client Google (`oauth-client.json`) ni la connexion enregistrée
(jeton ou mot de passe d’application) dans le Gestionnaire d’identification : la déconnexion et les étapes ci-dessous vous
reviennent. Pour tout supprimer, dans cet ordre :

1. Déconnectez-vous : *Se déconnecter* sur la carte du compte, ou `whosmailing auth logout --email you@gmail.com`. Cela
   supprime l’entrée du coffre et, pour un compte connecté avec Google, révoque l’accès chez Google. **Pour un mot de
   passe d’application, cela ne révoque rien** : supprimez vous-même le code nommé `WhosMailing` dans votre compte Google
   (« Sécurité », « Mots de passe d’application »).
2. Supprimez le dossier des données (base, `-wal`, `-shm`, `.lock`, `.bak*`) et le dossier de configuration
   (`oauth-client.json`) du tableau ci-dessus, ainsi que le profil de la vue web (`%LOCALAPPDATA%\local.whosmailing.desktop`).
3. Si vous n’avez pas pu vous déconnecter, retirez « WhosMailing » sur `myaccount.google.com/permissions` (connexion
   Google) ou le mot de passe d’application sur la page « Mots de passe d’application » de votre compte Google, et
   supprimez l’entrée du coffre à la main (Windows : « Gestionnaire d’identification », « Informations d’identification
   Windows », `WhosMailing`).

## Compiler depuis les sources

Chaque programme est accompagné de `whosmailing-<version>-source.tar.gz`. Pour le compiler, lisez `docs/DEVELOPMENT.md`
dans cette archive. L’outillage de publication y est aussi décrit ; rien n’y envoie de données où que ce soit.
