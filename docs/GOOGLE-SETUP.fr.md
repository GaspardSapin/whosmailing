*[English](GOOGLE-SETUP.md)*

# Votre client OAuth Google

**La plupart des gens n’ont pas besoin de cette page.** La façon normale de connecter un compte Gmail est un *mot de passe
d’application* (16 lettres que Google crée pour WhosMailing), décrit dans [`USER-GUIDE.fr.md`](USER-GUIDE.fr.md), sans
aucun projet Google Cloud. N’utilisez cette page que pour la voie avancée, *Connexion avec Google*, qui est celle à choisir
quand c’est possible : elle donne à WhosMailing un jeton révocable avec une expiration, au lieu d’un code qui ouvre toute la
boîte tant que vous ne l’avez pas supprimé, et Google la recommande partout où elle est disponible. Les comptes qui ne peuvent pas avoir de mot de passe
d’application (comptes professionnels ou scolaires, Protection Avancée, clé de sécurité comme seule seconde étape) pourront
peut-être l’utiliser. Cela n’a pas été essayé avec un tel compte, et Google ou votre organisation peuvent le bloquer.

WhosMailing n’a pas de clé Google à lui. Vous créez votre propre client OAuth une seule fois (environ 10 minutes) ; la clé
de personne d’autre n’intervient et rien de secret n’est stocké dans le programme. Google renomme de temps en temps les
écrans de sa console : fiez-vous à l’intention plutôt qu’aux libellés exacts.

## Où va le fichier client

Enregistrez le fichier que vous téléchargez à l’étape 4 ci-dessous sous le nom **`oauth-client.json`** dans le dossier de
configuration de WhosMailing :

| Système | Dossier de configuration |
|---|---|
| Windows | `%APPDATA%\WhosMailing\WhosMailing\config\` |
| Linux | `~/.config/whosmailing/` |
| macOS | `~/Library/Application Support/app.WhosMailing.WhosMailing/` |

Ou laissez WhosMailing le faire : `whosmailing auth client --import <downloaded file>.json` vérifie le fichier (ce doit être
un client d’application de bureau), y écrit `oauth-client.json` avec des droits privés et affiche le dossier.
`whosmailing auth client` vous dit quelle source est utilisée. L’autre façon est de définir les variables d’environnement
`WHOSMAILING_GOOGLE_CLIENT_ID` et `WHOSMAILING_GOOGLE_CLIENT_SECRET` avant de démarrer WhosMailing.

**Aucun redémarrage n’est nécessaire après avoir enregistré le fichier** : la tentative de connexion suivante le relit. Les
variables d’environnement sont lues au démarrage de WhosMailing : elles demandent donc un redémarrage.

## Étapes dans la console Google Cloud

1. Ouvrez la console Google Cloud et créez un projet (par exemple `WhosMailing`).
2. **Activez l’API Gmail** : « API et services » > « Bibliothèque » > « API Gmail » > « Activer ». (L’IMAP n’appelle pas
   cette API, mais l’écran de consentement ne propose la portée `https://mail.google.com/` qu’aux projets qui l’ont
   activée.)
3. **Écran de consentement** (« Google Auth Platform » dans la console actuelle, auparavant « Écran de consentement
   OAuth ») : « Branding » : nom de l’application `WhosMailing`, votre adresse e-mail comme adresse d’assistance et de
   contact. « Audience » : type d’utilisateur **Externe**, état de publication **Test**, et sous **Utilisateurs test**
   ajoutez toutes les adresses Gmail que vous connecterez. « Accès aux données » > « Ajouter ou supprimer des niveaux
   d’accès » > ajoutez `https://mail.google.com/` (collez-le sous « Ajouter manuellement des niveaux d’accès »).
4. **Créez le client** : « Clients » (ou « Identifiants » > « Créer des identifiants » > « ID client OAuth ») > type
   d’application **Application de bureau** > nom `WhosMailing` > « Créer ». Téléchargez le fichier JSON et placez-le là où
   l’indique la section ci-dessus. Le « code secret du client » d’une application de bureau n’est pas confidentiel, mais ne
   partagez pas le fichier et ne le publiez pas.
5. **Première connexion.** Dans l’application, *Ajouter un compte*, onglet *Connexion avec Google*, ou
   `whosmailing auth login --email you@gmail.com`. Google affiche « Google n’a pas validé cette application » : cliquez sur
   « Paramètres avancés » puis « Accéder à WhosMailing (non sécurisé) » (c’est votre propre client, en mode Test). La page
   de consentement décrit la portée comme « Lire, rédiger, envoyer et supprimer définitivement tous vos e-mails » ; c’est
   la formulation de Google pour la seule portée qu’offre l’IMAP. WhosMailing s’en sert pour lire les en-têtes sans rien
   marquer comme lu (`EXAMINE`, `BODY.PEEK`), et la seule chose qu’il puisse écrire est l’envoi à la corbeille de Gmail de
   messages que vous avez choisis, après une fenêtre de confirmation. Il ne supprime jamais définitivement, et rien d’autre
   n’écrit ; c’est imposé par le code, pas seulement promis.
6. **En mode Test, Google fait expirer la connexion au bout de 7 jours.** Le compte indique alors que l’autorisation a
   expiré : reconnectez-vous (un clic, une page de consentement).
7. Pour retirer l’accès : *Se déconnecter* dans l’application, ou `whosmailing auth logout --email you@gmail.com`, ou
   révoquez « WhosMailing » sur `myaccount.google.com/permissions`.

## Erreurs

- `access_denied` : votre adresse n’est pas dans la liste des *utilisateurs test* ; ajoutez-la dans l’écran de
  consentement.
- `redirect_uri_mismatch` : le type du client n’est pas *Application de bureau* ; créez un nouveau client de ce type.
- `authNotConfigured` : WhosMailing n’a trouvé ni les variables d’environnement ni `oauth-client.json` ; enregistrez le
  fichier dans le dossier ci-dessus et réessayez (sans redémarrer).
