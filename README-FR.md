# NX2 Station

[English](README.md) | **Français**

Application Rust native pour Windows, Linux et macOS : répondeurs DNS et HTTP locaux pour les tests de connexion Nintendo. Elle propose un démarrage/arrêt commun des services, une vue des requêtes par équipement avec un détail du trafic filtrable, une liste d'autorisation DNS facultative qui transmet les noms choisis via le résolveur de la machine hôte, et une icône dans la zone de notification.

L'application reproduit des tests de connexion locaux. Elle ne configure ni adresses IP, DHCP, routage, partage de connexion ou pare-feu. Un test local réussi ne prouve pas l'accès aux services Nintendo et ne garantit pas l'absence de demandes de mise à jour. Le comportement Switch et Switch 2 doit être vérifié sur votre matériel.

## Prise en main

La version du projet est **0.2.0**. Téléchargez une archive depuis les GitHub Releases et extrayez-la avant de lancer l’application. Les cibles sont Windows x64, Linux x64 (Ubuntu 22.04), Linux ARM64/aarch64 (Ubuntu 24.04), macOS Intel x86_64 et Apple Silicon aarch64 (macOS 11 minimum). Les archives contiennent les deux README et les notices ; `SHA256SUMS` fournit leurs empreintes. Les archives préparées localement sont placées dans `dist/`, ignoré par Git.

- **Windows :** l'exécutable release demande les droits administrateur via UAC pour utiliser les ports 53 et 80. Autorisez les connexions entrantes sur le réseau local de la console si le pare-feu le demande. Le runtime C/C++ MSVC est lié statiquement. Le rendu utilise Direct3D 12 via wgpu, en privilégiant l'adaptateur logiciel WARP lorsqu'il est compatible, puis un adaptateur matériel.
- **Linux :** GTK 3, le support AppIndicator/StatusNotifier, `gdbus`, Polkit (`pkexec`) et `setcap` sont nécessaires. Au premier lancement, Polkit autorise uniquement `setcap` ; l'interface reste dans votre session utilisateur. Un agent Polkit graphique doit être actif. Le système de fichiers doit accepter les capacités Linux et ne pas être monté avec `nosuid`. Une compilation, copie ou extraction du binaire peut nécessiter une nouvelle autorisation. Linux utilise OpenGL.

- **macOS :** le rendu utilise Metal via wgpu et l’icône de barre des menus est créée sur le thread principal. Le bundle `.app` est signé ad hoc, sans notarisation Apple ; une autorisation dans **Réglages Système → Confidentialité et sécurité** peut être nécessaire. Gardez normalement **Adresse d’écoute** sur `0.0.0.0` : le noyau Apple permet actuellement l’écoute des ports réservés sur cette adresse générique, mais une adresse IP précise peut nécessiter des privilèges. Aucune élévation macOS automatique n’est fournie.

L’interface parle douze langues : anglais, français, espagnol, allemand, italien, portugais, indonésien, chinois mandarin, hindi, bengali, arabe et ourdou. Elle démarre dans la langue du système si c’est l’une d’elles, en anglais sinon : langue d’interface Windows, locale Linux ou préférences utilisateur macOS via CoreFoundation. La liste déroulante de la barre de titre affiche la langue courante, chaque entrée écrite dans sa propre langue, avec une entrée **Langue du système** qui rend la main au bureau. Chaque langue est un fichier de `lang/` (`lang/en.json`, `lang/fr.json`, `lang/es.json`, …) : le code désigne un texte par sa formulation anglaise et chaque fichier, anglais compris, donne son libellé ; un texte absent d’un fichier s’affiche en anglais. Les fichiers sont embarqués dans l’exécutable à la compilation : modifier une traduction demande donc de recompiler. Les écritures qu’Inter ne couvre pas (chinois, devanagari, bengali, arabe) utilisent les polices du système. L’arabe et l’ourdou sont ligaturés et affichés dans l’ordre de lecture, mots latins et nombres compris ; les cartes et les dialogues sont inversés (titres et libellés à droite, actions à gauche), tandis que la barre de titre, l’ordre des colonnes des tableaux et les fenêtres de trafic gardent leur disposition de gauche à droite. Elle traduit immédiatement l’interface et le menu de notification sans redémarrer DNS/HTTP, et votre choix est enregistré. La même liste se retrouve dans la fenêtre **Paramètres**, ouverte par le bouton engrenage.

Le thème suit le bureau par défaut (**Système**) ; **Clair** et **Sombre** sont proposés dans **Paramètres**, ainsi que la taille du texte (les raccourcis Ctrl +/- continuent de fonctionner et sont mémorisés). Les lecteurs d’écran sont pris en charge via accesskit.

## Premier lancement

L'assistant de configuration s'ouvre au premier démarrage de l'application. L'étape 1 demande quelle connexion relie ce PC à la console ; l'adresse de cette connexion est celle que la console utilisera comme DNS. L'assistant montre ensuite, pas à pas et avec les écrans reproduits, la configuration réseau d'une console reliée en Wi-Fi ou par câble (Ethernet ; les réglages se font avant de brancher le câble), dans trois modes d'adresse : adresse IP automatique, IP fixe avec Internet et IP fixe sans Internet. Vous pouvez le passer à tout moment avec **Passer le tutoriel**. Pour le rouvrir, utilisez **Assistant de configuration** dans la liste d'équipements vide ou dans les **Paramètres**. Il est disponible en français, anglais, espagnol, allemand, italien, portugais et chinois ; les autres langues de l'interface le voient en anglais.

## Configurer l'application et la Nintendo Switch

### 1. Préparer le réseau

Connectez le PC et la console au **même réseau local**. Évitez un réseau invité qui isole les appareils. Relevez l'**adresse IPv4 locale du PC** sur cette interface et le **masque de sous-réseau** : par exemple `192.168.1.27` et `255.255.255.0`.

Toutes les adresses ci-dessous sont des exemples à adapter. L'adresse manuelle de la console doit être libre et réservée pour cet usage, ou exclue des attributions DHCP du routeur.

### 2. Configurer l'application

Lancez NX2 Station et acceptez la demande d'autorisation si elle apparaît.

| Champ | Valeur |
| --- | --- |
| **IP de ce PC** | L'adresse IPv4 locale réelle du PC, par exemple `192.168.1.27`. Ne mettez pas `0.0.0.0` ici. La liste **Détectées** propose les adresses trouvées sur ce PC ; une adresse saisie qui n'appartient à aucune interface déclenche un avertissement. |
| **Écouter sur** (options avancées) | `0.0.0.0` écoute sur toutes les interfaces IPv4. En cas de conflit ou pour choisir une interface, utilisez l'adresse locale du PC, par exemple `192.168.1.27`. |
| **Port DNS / Port HTTP** | Valeurs fixes en lecture seule : **53 / 80**. |

Les ports DNS et HTTP sont fixes (**53 et 80**) et rappelés à côté de l'état des services. Un champ s'enregistre à la sortie du champ ou avec Entrée, avec une brève confirmation ; une adresse invalide est refusée et expliquée sous le champ concerné.

Cliquez sur **Démarrer DNS + HTTP** et vérifiez que les deux services sont actifs. Le pare-feu du PC doit autoriser la console sur **UDP 53 et TCP 53/80**. Le démarrage enregistre les paramètres ; les services restent arrêtés au prochain lancement de l'application.

### 3. Configurer la console

Ouvrez **Paramètres de la console → Internet → Paramètres Internet**, puis créez une connexion avec **Configuration manuelle** ou **Paramétrage manuel**. Les libellés peuvent varier selon la console et la version du système.

| Paramètre Wi-Fi | Valeur |
| --- | --- |
| **Nom de la connexion** | `DnsProtect`, ou le nom de votre choix. |
| **SSID** | Le nom exact de votre réseau Wi-Fi. |
| **Sécurité** | Le type utilisé par votre réseau, généralement **WPA2-PSK (AES)**. |
| **Mot de passe** | Le mot de passe de votre Wi-Fi. |

Réglez **Paramétrage de l'adresse IP** sur **Manuel**. Cet exemple correspond à un réseau `192.168.1.x`, avec le PC à `192.168.1.27`.

| Paramètre IP | Valeur |
| --- | --- |
| **Adresse IP** | Une adresse libre du même sous-réseau, par exemple `192.168.1.200`, si elle est disponible et réservée pour cet usage. |
| **Masque de sous-réseau** | Celui de votre réseau, par exemple `255.255.255.0`. |
| **Passerelle** | Pour empêcher le routage IPv4 normal vers Internet, une **adresse inutilisée du même sous-réseau**, par exemple `192.168.1.254` uniquement si aucun appareil ne l'utilise. |

`192.168.253.254` convient seulement à un sous-réseau correspondant, par exemple `192.168.253.x` avec le masque `255.255.255.0` ; ce n'est pas une valeur universelle. Des appareils du même sous-réseau communiquent localement sans passerelle fonctionnelle ; voir la [RFC 1122, section 3.3.1](https://www.rfc-editor.org/rfc/rfc1122.html#section-3.3.1).

Réglez **Paramétrage du DNS** sur **Manuel** :

| Paramètre DNS | Valeur |
| --- | --- |
| **DNS primaire** | L'adresse IPv4 locale du PC, par exemple `192.168.1.27`. |
| **DNS secondaire** | `000.000.000.000`. |

N'ajoutez pas de DNS public secondaire : il fournirait une autre possibilité de résolution. Enregistrez la connexion, puis lancez son test de connexion. Vérifiez que les requêtes DNS et HTTP de la console sont comptées sur sa ligne dans le tableau **Équipements** de l'application.

Les instructions officielles Nintendo expliquent la [connexion Wi-Fi manuelle](https://www.nintendo.com/fr-fr/Assistance/Depannage/Comment-configurer-une-connexion-Internet-sans-fil-manuellement-sur-Nintendo-Switch-1494762.html) et le [paramétrage manuel du DNS](https://www.nintendo.com/fr-fr/Assistance/Depannage/Comment-saisir-les-parametres-du-DNS-manuellement-sur-la-Nintendo-Switch-2-ou-la-Nintendo-Switch-1496747.html). Utilisez les valeurs ci-dessus pour cette configuration.

### 4. Comprendre les limites d'isolation

Le PC agit comme un DNS local « menteur » : les domaines de test Nintendo pris en charge renvoient vers le PC, qui répond aussi à leurs requêtes HTTP. Les autres domaines sont refusés, sauf ceux qu'une règle DNS autorise : ces noms sont alors transmis au résolveur de la machine hôte (voir [Transfert DNS contrôlé](#transfert-dns-contrôlé)), et sauf ceux de la liste de blocage intégrée, qui reçoivent la réponse de blocage (voir [Domaines bannis](#domaines-bannis)).

**Le DNS seul n'est pas un pare-feu et ne garantit pas l'absence d'accès à Internet.** Il ne bloque pas les connexions vers des adresses IP connues ni les autres chemins réseau. Une passerelle inutilisée empêche le routage IPv4 normal, mais ne garantit pas l'isolation de tous les protocoles.

Pour un réseau hors ligne, utilisez un réseau dédié sans accès Internet, ou bloquez l'accès Internet de la console sur le routeur en **IPv4 et en IPv6**. Ne partagez pas la connexion Internet du PC vers ce réseau.

### 5. Peut-on laisser l'adresse IP en automatique ?

Oui : **Automatique / DHCP** peut attribuer l'adresse de la console tout en conservant le DNS manuel vers le PC. Cependant, DHCP fournit généralement aussi la **vraie passerelle du routeur**. Si celle-ci donne accès à Internet, le filtrage DNS ne garantit pas l'isolation. Pour la configuration hors ligne décrite ci-dessus, conservez les paramètres IP manuels ou imposez l'isolation directement sur le réseau.

## Fenêtre, équipements et paramètres

Le **bouton engrenage** ouvre la fenêtre **Paramètres** : langue, thème (**Système**, **Clair**, **Sombre**), taille du texte (les raccourcis Ctrl +/- sont mémorisés), la case de téléchargement des environnements décrite dans [Scripts](#scripts), et un À propos. Tout s'applique immédiatement et s'enregistre.

**Arrêter** arrête les deux services. **Équipements** affiche une ligne par équipement ayant contacté l'application, identifié par son adresse IP, avec quatre compteurs :

- **Refus DNS :** requêtes vers des domaines hors des réponses locales, de la liste de blocage et des règles, auxquelles l'application répond `REFUSED`.
- **Succès DNS :** requêtes auxquelles l'application répond avec l'IP annoncée, plus les noms autorisés transmis à l'amont (résultat `Transmis`).
- **HTTP :** requêtes ayant reçu une réponse, quel que soit son statut.
- **Autres :** tout le reste, par exemple les réponses de blocage (résultat `Banni`), les réponses `NODATA`, les paquets invalides, les erreurs, les délais dépassés et les connexions refusées.

Les erreurs qui ne viennent d'aucun équipement sont comptées sur une ligne **serveur**. Le tableau liste au plus 256 équipements ; les suivants partagent une ligne **autres équipements**. Les compteurs ne sont pas plafonnés. **Réinitialiser les compteurs**, dans le menu **...** de la carte, efface compteurs et historique après une confirmation ; les deux disparaissent à la fermeture de l'application.

Chaque ligne affiche le **nom** de l'équipement avec son adresse dessous, et une **Origine**, **Détecté** ou **Ajouté**. Pour lister un équipement qui ne contacte jamais l'application, par exemple parce que DNS et HTTP y sont désactivés, choisissez **+ Ajouter** au-dessus du tableau et remplissez les champs libellés de la boîte de dialogue. Dans le menu **...** de la ligne, ou par un clic droit n'importe où sur la ligne, **Nommer** définit ou modifie le nom (un nom vide le supprime), **Copier l'IP** et **Copier la MAC** copient les adresses, et **Retirer** oublie un équipement ajouté, nom compris. Un nom est rattaché à l'adresse IP. Les équipements ajoutés et les noms sont enregistrés dans `settings.json` et survivent à **Réinitialiser les compteurs** et aux redémarrages ; les équipements ajoutés ne comptent pas dans la limite de 256 équipements. Un équipement détecté et seulement nommé réapparaît, avec son nom, dès qu'il contacte de nouveau l'application.

Survolez la ligne d'un équipement pour voir son **adresse MAC**. Elle est lue dans la table de voisinage (ARP) du système (`/proc/net/arp` sous Linux, la commande système `arp` sous Windows et macOS) ; l'application n'envoie rien sur le réseau pour l'obtenir. L'adresse n'est donc connue que pour un équipement du même réseau local avec lequel cet ordinateur a échangé récemment ; sinon l'infobulle indique que l'adresse MAC est inconnue.

Le bouton **Trafic**, visible sur chaque ligne, ouvre les requêtes de cet équipement dans une fenêtre séparée : heure locale (l'heure UTC est une infobulle), adresse et port du client, service, domaine/chemin, type de requête et résultat. Le résultat est coloré — refusé en orange, banni et erreurs en rouge, succès en vert — toujours avec son texte. Les boutons **Tout / Refusés / Succès / HTTP** filtrent d'un coup d'œil, le champ **Filtrer** recherche partout, Ctrl+F y place le curseur et Échap le vide ; un clic droit sur un domaine le copie ou l'autorise depuis une ligne refusée. Seules les **5 000 dernières entrées**, tous équipements confondus, sont conservées en mémoire : un équipement bavard peut donc chasser les lignes d'un équipement discret, sans toucher à ses compteurs. Plusieurs fenêtres de trafic peuvent être ouvertes en même temps.

La fenêtre n'a pas de barre de titre système ; une fine bordure l'entoure, ainsi que chaque fenêtre de trafic, pour distinguer des fenêtres superposées. Les boutons peints **–  □  ✕** en haut à droite réduisent, agrandissent et masquent vers la zone de notification ; ✕ conserve les services actifs, exactement comme la fermeture de la fenêtre (l'application le dit une fois, la première fois). Un double-clic sur l'espace libre de la barre de titre agrandit, son déplacement déplace la fenêtre, et de fines zones le long des bords la redimensionnent. **Quitter** arrête les services et termine l'application. Dans une fenêtre de trafic, les mêmes boutons apparaissent et son ✕ la ferme réellement.

Le menu de la zone de notification suit l'état des services : une ligne d'état non cliquable l'ouvre (**services actifs** ou **arrêtés**), l'entrée de bascule nomme ce que fera le clic (**Démarrer DNS + HTTP** ou **Arrêter DNS + HTTP**), et l'icône est verte quand les services tournent, grise sinon. **Ouvrir NX2 Station** ramène la fenêtre ; **Quitter NX2 Station** arrête les services et termine l'application.

Linux utilise AppIndicator/StatusNotifier avec une boucle GTK dédiée. GNOME peut nécessiter une extension AppIndicator ; KDE Plasma le prend normalement en charge. Si la zone de notification n'est pas disponible, l'application conserve la fenêtre visible et explique le problème. `gdbus` doit être dans le `PATH`.

Les paramètres sont enregistrés dans `settings.json`, sous le répertoire utilisateur fourni par `directories::ProjectDirs`, habituellement `%APPDATA%\NX2Station\NX2Station\config` sur Windows et `~/.config/nx2station` sur Linux. Les ports sont fixes ; les anciennes valeurs enregistrées sont ignorées.

## Scripts

NX2 Station embarque un catalogue de scripts par équipement, disponible dès le premier lancement. Au redémarrage, il suit la version du binaire. Un fichier local `scripts.yaml` permet de personnaliser le catalogue. L’application le cherche d’abord à côté de l’exécutable, puis à côté de `settings.json` dans le répertoire de configuration (par exemple `~/.config/nx2station/scripts.yaml` sous Linux). Si le fichier local est invalide, l’application signale l’erreur et utilise le catalogue embarqué.

Chaque ligne d'équipement reçoit un bouton **Scripts**, avant le menu **...**, qui liste les scripts visibles, une entrée par commande (voir [Format de `scripts.yaml`](#format-de-scriptsyaml)) : un script à plusieurs commandes affiche chacune en `Nom du script - Nom de la commande`, un script écrit à plat affiche son nom seul. En sélectionner une lance la commande correspondante contre l'adresse IPv4 de cette ligne. Au premier lancement d'un script issu d'une **source** donnée, une confirmation nomme la source et avertit qu'il va **télécharger et exécuter du code tiers sur cet ordinateur, avec vos droits** ; choisissez **Lancer** pour continuer ou **Annuler** pour abandonner. Une source confirmée est mémorisée dans `settings.json` (`confirmed_sources`) et n'est plus redemandée. Un panneau **Console** apparaît sous le tableau des équipements pendant l'exécution : il affiche le libellé de l'exécution, sa sortie en direct et un bouton **Arrêter** qui termine tout l'arbre de processus. Un seul script s'exécute à la fois ; les boutons **Scripts** sont désactivés tant qu'une exécution est en cours. Une chaîne peut s'interrompre sur une étape d'attente : la console continue de défiler et une boîte de dialogue propose **Continuer** ou **Arrêter**, et quand l'étape nomme un `expect`, la chaîne continue d'elle-même dès que le texte attendu apparaît dans la sortie de la commande précédente. Une chaîne peut aussi s'interrompre sur une page d'instructions rendue à partir d'un sous-ensemble markdown : la page s'affiche dans la zone d'attente, les liens ouvrent le navigateur, et **Continuer**/**Arrêter** reprennent ou arrêtent l'exécution. Les scripts fonctionnent sous **Linux, macOS et Windows** ; sur les autres plateformes une exécution est refusée. Sous **Windows, l'application s'exécute avec les droits administrateur**, donc le code tiers d'un script s'exécute avec ces privilèges.

Les environnements d'exécution (Node.js et Python) peuvent être **réutilisés depuis le système** ou rester **privés à l'application**. Par défaut, lorsqu'un script déclare une version minimale de Node, un **Node système compatible est réutilisé** s'il est présent (sa version majeure est suffisante et `npm` est disponible), et lorsqu'il déclare une version minimale de Python, un **Python système compatible est réutilisé** s'il est présent (sa version est suffisante et `pip` fonctionne), sans rien télécharger. Sinon, un environnement **privé** est téléchargé à la première utilisation dans le répertoire de données privé de l'application et n'est jamais installé au niveau du système. Le Python privé est actuellement CPython 3.12.16, issu des builds `python-build-standalone` d'Astral, figé à la compilation avec une empreinte SHA-256 que la CI vérifie auprès de la release amont. La fenêtre **Paramètres** propose une case **Toujours télécharger des runtimes dédiés (ignorer Node.js / Python installés)** qui force les environnements privés même lorsque des environnements système compatibles existent ; elle est enregistrée dans `settings.json` (`force_standalone`) et prend effet au prochain lancement de script. La console indique l'environnement choisi. Le provisionnement des environnements fonctionne sous **Linux, macOS et Windows**.

Un script Python s'exécute dans son propre environnement virtuel, à côté de son projet, dans `projects/<script-id>.venv/` du répertoire de données privé : un `pip install` dans `pre-exec` y atterrit, et, sur le `PATH` des phases, les commandes `python` et `pip` s'y résolvent. Le venv survit à l'action **Mettre à jour et lancer**, qui ré-extrait uniquement le projet, et est réutilisé tel quel tant que l'interpréteur est le même ; il est recréé quand l'interpréteur change ou quand son pip ne répond plus, avec une tentative de réparation via `ensurepip` si le venv fraîchement créé n'a pas de pip fonctionnel. Un Python système incapable de créer un venv (Debian/Ubuntu sans le paquet `python3-venv`) déclenche un repli automatique : la console l'indique et le Python privé est provisionné à la place.

> **Sécurité :** un script exécute du code tiers arbitraire avec vos droits d'utilisateur. N'ajoutez que des scripts provenant de sources de confiance, et vérifiez ce que fait chaque commande `exec`. Les gestionnaires de paquets écrivent dans votre répertoire personnel, comme pour toute compilation locale : le cache de npm sous `~/.npm`, le cache HTTP de pip sous `~/.cache/pip` et la configuration de pip sous `~/.config/pip`.

### Format de `scripts.yaml`

Un script nécessite un `name`, exactement une source (`repo` avec un `ref` facultatif, ou `zip`) et au moins une commande `exec`. Dans toute commande, `{IP}` est remplacé par l'adresse IPv4 de l'équipement cible. Champs :

- `name` - libellé affiché dans le menu Scripts.
- `repo` - URL Git/GitHub du projet ; `ref` choisit une branche, une étiquette ou un commit (par défaut `HEAD`). Le projet est téléchargé sous forme d'archive ; aucun `git` n'est requis.
- `zip` - alternative à `repo` : URL directe d'un `.zip` du projet. Utilisez `repo` ou `zip`, pas les deux.
- `node` - version majeure minimale de Node.js requise (l'environnement embarqué doit la satisfaire).
- `python` - version minimale de Python requise, sous forme de chaîne entre guillemets `"majeur.mineur"` (par ex. `"3.11"`) ; l'environnement embarqué doit la satisfaire. Un `3.10` sans guillemets est refusé : YAML le lirait comme le nombre 3.1.
- `pre-exec`, `exec`, `post-exec` - une commande, ou une liste de commandes exécutées dans l'ordre. Un code de sortie non nul interrompt la chaîne. Écrites directement dans l'entrée (la forme à plat), elles forment une commande implicite que le menu affiche sous le seul nom du script.
- `commands` - alternative aux phases à plat : une liste de commandes nommées, pour qu'un même dépôt propose plusieurs actions. Chaque commande a un `name` (unique dans le script, non vide), un `dir` facultatif de répertoire de travail, et ses propres `pre-exec`, `exec` (obligatoire) et `post-exec`. Le menu Scripts de la fenêtre comme celui de la page web liste une entrée par commande visible, libellée `Nom du script - Nom de la commande`, et les commandes d'un dépôt partagent une seule arborescence de projet, une seule mise à jour ETag et une seule confirmation. Définir `commands` et les phases à plat sur une même entrée est refusé, tout comme un `commands` vide.
- `confirm`, `expect`, `error` - une étape d'attente écrite sous forme de mapping `{ confirm: <texte>, expect: <texte>, error: <texte> }` à la place d'une ligne de commande. Au moins l'un de `confirm` ou `expect` est requis ; `expect` sans `confirm` exige `error`. Une étape d'attente doit suivre directement une ligne de commande (la première étape d'une chaîne ou une autre étape d'attente provoquent une erreur de chargement ; les limites de phase ne réinitialisent pas cette règle). `{IP}` est substitué dans les trois textes. `expect` est recherché comme sous-chaîne sensible à la casse dans la sortie standard et l'erreur standard de la commande précédente ; s'il est trouvé, la chaîne continue automatiquement, sinon l'exécution échoue avec `error` en l'absence de `confirm`, ou affiche la confirmation `confirm` avec les boutons **Continuer** (poursuivre quand même la commande suivante) et **Arrêter**.
- `page` - une page d'instructions écrite sous forme de mapping `{ page: <markdown> }` à la place d'une ligne de commande. Le sous-ensemble markdown prend en charge les titres de niveau 1 à 3 (`#`), les paragraphes (les lignes consécutives se rejoignent), les puces `- `/`* `, les blocs de code délimités par ```` ``` ```` (une chaîne d'information comme ```` ```yaml ```` est acceptée et ignorée), `**gras**`, `` `code` ``, et les liens `[texte](url)` ; les constructions inconnues restent en texte brut. Une page peut apparaître n'importe où dans les listes de phases, y compris en première étape et de façon consécutive ; elle réinitialise la règle de placement de l'étape d'attente, donc une étape d'attente directement après une page est une erreur de chargement. Les liens d'une page doivent être `http://` ou `https://` (insensible à la casse) ; tout autre schéma est une erreur de chargement qui nomme l'URL. Une page vide est une erreur de chargement. `{IP}` est substitué dans le texte de la page.
- `visible` - mettre `false` pour garder un script hors du menu (par défaut `true`) ; cela couvre toutes les commandes du script.

Dans `commands`, une phase est une ligne, une liste de lignes, ou une liste de mappings qui nomment chacun le répertoire de travail d'une ligne : `{ cmd: npm run build, dir: sub }`. Un `dir` est relatif à la racine du projet et doit y rester : composants `..`, chemins absolus, préfixes de lecteur Windows et composants vides sont refusés au chargement, par une erreur qui nomme le script et la commande. Le `dir` de la commande s'applique à toutes ses lignes, et le `dir` propre d'une ligne le remplace. La forme à plat accepte les lignes simples, les étapes d'attente et les pages, mais pas les mappings `dir` : les `dir` appartiennent à `commands`.

Le catalogue embarqué est défini dans [`scripts.example.yaml`](scripts.example.yaml). Dans ton `scripts.yaml`, omets `id` pour ajouter un script ou indique un identifiant du catalogue, comme `civswitchfs`, pour fournir une définition de remplacement complète. Pour désactiver une entrée, ajoute `disabled: [civswitchfs]` à la racine du fichier. Les entrées inchangées copiées d’un ancien exemple connu suivent le nouveau catalogue. Les entrées modifiées qui correspondent à une source embarquée, référence comprise, la remplacent. Le fichier local reste intact sur disque.

L’exemple de configuration locale ci-dessous illustre les champs disponibles. Les définitions embarquées figurent dans le catalogue indiqué ci-dessus.

```yaml
scripts:
  # Lance un projet directement depuis son depot Git.
  - name: CivSwitchFS
    repo: https://github.com/ItsNerisma/CivSwitchFS
    ref: main                   # branche, etiquette ou commit ; HEAD par defaut
    node: 20                    # version majeure minimale de Node.js requise
    pre-exec: npm install       # avant exec ; une liste est aussi acceptee
    exec: npm run send -- {IP}  # {IP} devient l'adresse IPv4 de l'equipement

  # Le fork kaiHEN en trois commandes nommees, tel que son README :
  # persister toute la chaine (chemin recommande par l'amont), envoyer
  # seul le payload FS, et le demarrage manuel. "Boot kaiHEN manually"
  # demarre sur une page d'instructions (prerequis carte SD et
  # avertissement de risque de brick), puis porte une etape d'attente
  # entre l'exploit et le lanceur : avec "expect", la chaine continue
  # d'elle-meme des que la ligne de succes apparait dans la sortie de
  # l'exploit, et "confirm" est la confirmation affichee quand ce n'est
  # pas le cas (Continuer lance quand meme le lanceur, Arreter abandonne).
  # Variante masquee (visible: false) : analysee mais gardee hors du
  # menu Scripts - basculez le drapeau pour l'utiliser. kaihen.mjs
  # cherche la release kaiHEN decompressee a ../kaiHEN-20261117.1 depuis
  # la racine du projet, sa valeur par defaut ; ajoutez --dir si la
  # votre est ailleurs. Les prerequis console et carte SD sont ceux du
  # README, pas du script.
  - name: kaiHEN
    repo: https://github.com/s8n/CivSwitchFS-kaiHEN
    ref: slop
    node: 20
    visible: false
    commands:
      - name: Persist chain
        pre-exec: npm install
        exec: npm run persist:chain -- {IP}
      - name: Send payload
        pre-exec: npm install
        exec: npm run send -- {IP}
      - name: Boot kaiHEN manually
        pre-exec: npm install
        exec:
          - page: |
              ## SD card preparation
              On top of the usual CivSwitch setup you need:
              - the kaiHEN release unpacked on your computer, in the SD-shaped
                layout (`/kaihen/bin/bootstrap.bin`, `/hbmenu.nro`, ...)
              - a microSD card (fat32 or exfat) inserted in the console;
                the first run copies hbmenu and the HEN programs to it
              Beware that the fs vuln can be risky and may corrupt things
              like your save file: read the upstream BRICK_RISKS doc before
              continuing.
              Details and updates: [CivSwitchFS-kaiHEN](https://github.com/s8n/CivSwitchFS-kaiHEN)
          - npm run send -- {IP}
          - confirm: 'Wait for "You just Civ Sevened"'
            expect: "You just Civ Sevened"
          - node tools/kaihen.mjs {IP} --dir ../kaiHEN-20261117.1
```

## Comportement des protocoles

Le DNS utilise UDP et TCP. Les requêtes A pour les domaines suivants et leurs sous-domaines reçoivent l'IPv4 annoncée ; AAAA et les types non disponibles reçoivent une réponse vide. Les noms de la liste de blocage intégrée reçoivent la réponse de blocage avant toute règle (voir [Domaines bannis](#domaines-bannis)). Les autres domaines sont refusés, sauf ceux qu'une règle DNS autorise : ces noms sont transmis au résolveur de la machine hôte et répondus avec la réponse de l'amont, sans modification (voir [Transfert DNS contrôlé](#transfert-dns-contrôlé)).

- `ctest.p01.ctest.srv.nintendo.net`
- `ctest-ipv6.p01.ctest.srv.nintendo.net`
- `ctest.cdn.nintendo.net`
- `conntest.nintendowifi.net`

Le HTTP accepte les noms exacts ci-dessus. `GET /` répond `200 OK`, `X-Organization: Nintendo`, corps `ok`. `HEAD /` renvoie les mêmes en-têtes sans corps. Les autres chemins ou hôtes répondent 404 ; les méthodes non prises en charge répondent 405. Les connexions sont limitées à 64 clients, les requêtes à trois secondes et les en-têtes HTTP à 8 Kio.

## Domaines bannis

Le répondeur DNS bloque aussi une liste intégrée de domaines Nintendo, tenue par [90DNS](https://gitlab.com/a/90dns), avant vos propres règles : un nom banni n'est jamais transmis et ne reçoit jamais de vraie adresse. La réponse de blocage est `0.0.0.0` pour une requête A, `::` pour une requête AAAA, et une réponse vide propre (rcode 0) pour tout autre type d'enregistrement. Chaque entrée est un domaine simple qui bloque toute sa zone, sous-domaines compris : `nintendo.com` couvre aussi `www.nintendo.com`. La fenêtre de trafic affiche le résultat `Banni`, compté dans **Autres**.

La boîte de dialogue des règles affiche le nombre d'entrées de la liste en vigueur et sa date de mise à jour, en lecture seule et avec recherche, pour vérifier un résultat **Banni** contre ce que bloque 90DNS.

Chaque nom décodé est traité dans cet ordre : les quatre hôtes de test Nintendo ci-dessus gardent leur réponse locale réécrite, même si la liste de 90DNS contient elle-même les noms ctest et conntest ; puis un nom banni reçoit la réponse de blocage ; puis la première règle DNS qui correspond transmet à l'amont (voir [Transfert DNS contrôlé](#transfert-dns-contrôlé)) ; tout autre nom est refusé (`REFUSED`).

La liste est conservée dans `banned-domains.txt`, dans le répertoire de configuration à côté de `settings.json` (par exemple `~/.config/nx2station/banned-domains.txt` sous Linux) : un domaine par ligne, avec des commentaires `#`. L'application écrit elle-même ce fichier, mais une modification manuelle est aussi lue : au démarrage, les espaces et la casse de chaque ligne sont ignorés, et tout ce qui n'est pas un domaine simple est écarté. Quand le fichier est absent ou ne contient rien d'utilisable, l'application revient à la liste 90DNS intégrée au binaire à la compilation (43 domaines) : le blocage fonctionne dès le premier lancement.

À chaque démarrage, un thread en arrière-plan récupère de façon conditionnelle la configuration Unbound de 90DNS (`https://gitlab.com/a/90dns/-/raw/master/Unbound/90dns.conf`), en envoyant l'ETag enregistré dans `settings.json` (`banned_etag`). Un 304 signifie que l'amont n'a pas changé : le fichier sur le disque est conservé tel quel, donc les modifications manuelles survivent. Quand l'amont change, les domaines frais sont écrits dans le fichier, sous un court en-tête nommant la source et la licence, et la liste active est remplacée immédiatement. Tout échec, comme l'absence de réseau, une erreur de récupération ou d'écriture, ou un corps non UTF-8 ou sans domaine valide, conserve la liste en cours : un échec de mise à jour n'est jamais pire que pas de mise à jour.

Le nouvel ETag n'atteint `settings.json` qu'au prochain passage de l'interface. Un cas connu : si la mise à jour se termine alors que la fenêtre est masquée et que l'application est quittée avant tout passage, l'ETag n'est pas enregistré et le prochain lancement récupère la liste sans condition, puis reçoit le même contenu. La liste elle-même n'est pas perdue pour autant : le fichier mis à jour était déjà écrit sur le disque.

La liste provient de [90DNS](https://gitlab.com/a/90dns) et est utilisée sous sa [licence](https://gitlab.com/a/90dns/-/blob/master/LICENSE) ; la liste intégrée est une extraction de la même configuration Unbound (43 domaines, extraite le 2026-11-20).

## Transfert DNS contrôlé

Par défaut, le répondeur DNS n'accepte que les quatre domaines de test Nintendo ci-dessus, bloque les noms de la liste de blocage intégrée (voir [Domaines bannis](#domaines-bannis)) et refuse tous les autres noms. Des **règles DNS** peuvent laisser passer certains noms : la requête correspondante est transmise au résolveur DNS du PC qui exécute l'application, et la réponse de l'amont est renvoyée à l'équipement sans modification. Les hôtes de test Nintendo restent locaux quelles que soient les règles : ils gardent leur réponse réécrite et ne sont jamais transmis.

Les règles sont enregistrées dans `settings.json` (`dns_rules`) et prennent effet immédiatement, sans redémarrer les services : le serveur relit la liste partagée à chaque requête. Une règle prend l'une de trois formes :

- un domaine simple, par exemple `example.com`, correspond uniquement à ce nom exact ;
- le même domaine simple avec sa case **Inclure tous les sous-domaines** couvre aussi tous les noms en dessous, par exemple `www.example.com` ;
- une étiquette `*` correspond exactement à une étiquette entière : `*.github.com` couvre `api.github.com`, mais ni `github.com` ni `a.b.github.com`.

La case n'apparaît que tant que le motif est un domaine simple : un joker ignore l'indicateur, et l'enregistrement d'une règle avec joker le remet à zéro.

Les règles se créent depuis deux endroits :

- chaque ligne DNS refusée de la fenêtre de trafic d'un équipement propose un bouton **Autoriser**, et son menu contextuel une entrée **Autoriser ce domaine** ; la boîte de dialogue s'ouvre préremplie avec le domaine refusé, modifiable en motif avant l'enregistrement. La boîte de dialogue apparaît dans la fenêtre de trafic, et un refus (motif invalide, doublon) s'explique sous le champ ;
- le bouton **Règles DNS** au-dessus du tableau **Équipements**, qui affiche son compte de règles en direct, ouvre la boîte de dialogue des règles : la liste défilante, un bouton **Ajouter** à côté du champ, un bouton **Fermer**, et un résumé en lecture seule de la liste de blocage 90DNS (taille et date de mise à jour, avec recherche) qui explique les résultats **Bannis**. Un motif refusé est expliqué sous le champ lui-même. Une règle peut être écrite avant qu'un équipement n'ait jamais demandé quoi que ce soit : un nom peut donc être pré-autorisé ; les retraits sont immédiats, rien ne prétend être annulable.

Les noms autorisés sont résolus par le vrai DNS de la machine hôte. Les résolveurs du système sont découverts automatiquement : les entrées IPv4 `nameserver` de `/etc/resolv.conf` sous Linux et macOS, les serveurs DNS IPv4 des cartes réseau sous Windows. Une requête est transmise telle quelle, en UDP avec une nouvelle tentative, ou en DNS-over-TCP en une seule tentative lorsqu'elle est arrivée en TCP, et la réponse de l'amont est renvoyée à l'équipement sans modification : les réponses AAAA, les chaînes CNAME et les options EDNS sont conservées telles que reçues. Un relais est borné et ne bloque jamais l'écoute.

Les options réseau avancées de la carte Services abritent le champ **DNS des domaines autorisés**. Il force un résolveur précis pour les noms autorisés et s'applique immédiatement, comme les règles. Il accepte une adresse IP, `ip:port` ou `[adresse]:port` pour IPv6 ; vide signifie découverte automatique (l'indicateur le dit), et une valeur invalide est refusée plutôt qu'enregistrée, la raison s'affichant sous le champ à la sortie.

Protection contre les boucles : l'application ne transmet jamais à sa propre adresse, et une requête relayée qui revient dans les dix secondes, avec la même IP cliente, le même transport, le même identifiant, le même type d'enregistrement et le même nom, est coupée avec un SERVFAIL (`Boucle de relais`) ; les requêtes A et AAAA d'un même nom, tout comme la relance TCP d'une réponse tronquée, sont transmises normalement. Un amont silencieux répond SERVFAIL (`Amont indisponible`). Les deux comptent dans **Autres**. Un relais réussi compte dans **Succès DNS** avec le résultat `Transmis`.

> **Sécurité :** autoriser un domaine ouvre un accès contrôlé à Internet pour l'équipement sur votre réseau. Le nom est résolu par le résolveur de votre propre machine, sans modification, et rien n'est filtré au-delà des règles elles-mêmes. N'autorisez que les noms que vous voulez vraiment laisser cet équipement atteindre.

## Diagnostic et vérification

Une erreur de permission est distincte d’un port déjà occupé. Sous Windows, utilisez la release avec UAC ; sous Linux, vérifiez l’autorisation Polkit ou la capacité `CAP_NET_BIND_SERVICE`. Sous macOS, si une écoute sur une IP précise échoue avec `permission denied`, revenez à `0.0.0.0` si une écoute sur toutes les interfaces convient à votre réseau. Ce comportement des ports réservés est décrit dans le [code Apple XNU](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/netinet/in_pcb.c).

Si un port est occupé, choisissez l'adresse LAN précise du PC dans **Écouter sur** (options avancées) au lieu de `0.0.0.0`. Le DNS de libvirt sur `192.168.122.1:53`, par exemple, peut entrer en conflit avec une écoute sur toutes les interfaces. Pour inspecter les écoutes Linux :

```sh
ss -lunp 'sport = :53'
ss -ltnp '( sport = :53 or sport = :80 )'
ps -eo user,pid,args
```

N'arrêtez un autre service que si vous connaissez son rôle. Par exemple, `sudo virsh -c qemu:///system net-destroy default` arrête le réseau virtuel libvirt par défaut et déconnecte ses machines virtuelles ; arrêter le démon seul peut laisser son processus `dnsmasq` actif.

Le journal de démarrage Windows est `%LOCALAPPDATA%\NX2Station\startup.log`, ou un fichier temporaire `nx2station-startup-<pid>.log` si ce répertoire est inaccessible. Il contient les étapes de démarrage, l'adaptateur graphique et les erreurs. Les erreurs et paniques Rust peuvent afficher une boîte de dialogue native avant même l'ouverture de l'interface. Un échec du chargeur Windows avant le démarrage de l'application ne peut pas y être enregistré. Un ancien binaire réclamant `VCRUNTIME140.dll` peut être remplacé par une compilation release actuelle ou accompagné du [Visual C++ Redistributable x64 officiel](https://aka.ms/vc14/vc_redist.x64.exe).

Avec les services actifs, adaptez l'adresse puis vérifiez :

```sh
nslookup ctest.cdn.nintendo.net 192.168.1.27
curl --noproxy '*' --resolve ctest.cdn.nintendo.net:80:192.168.1.27 -i http://ctest.cdn.nintendo.net/
```

Le DNS doit renvoyer l'IP annoncée, puis HTTP le statut 200, l'en-tête Nintendo et `ok`. Dans PowerShell, utilisez `curl.exe` pour éviter l'alias `curl`. Si la console n'apparaît pas dans le tableau Équipements, vérifiez l'interface réseau, le pare-feu, son DNS et l'isolation des clients sur le point d'accès.

## Compiler et tester

Installez Rust stable et Cargo. La première compilation nécessite Internet pour télécharger les dépendances ; l'application compilée fonctionne hors ligne. Le cœur DNS/HTTP utilise uniquement la bibliothèque standard Rust.

### Windows

Installez la chaîne Rust MSVC et les outils C++ Visual Studio (**Développement Desktop en C++**) :

```powershell
cargo build --release
.\target\release\nx2-station.exe
```

Conservez `.cargo/config.toml`, `build.rs` et `assets/windows.manifest` avec les sources : les compilations release MSVC lient statiquement le runtime C/C++ et intègrent le manifeste UAC `requireAdministrator`. Les exécutables de développement et de test ne demandent pas d'élévation UAC. Les compilations release n'ouvrent pas de console.

### Linux

Sur Debian/Ubuntu :

```sh
sudo apt install build-essential pkg-config libgtk-3-dev libayatana-appindicator3-dev libglib2.0-bin pkexec libcap2-bin
cargo build --release
./target/release/nx2-station
```

Sur Arch Linux, installez `base-devel`, `pkgconf`, `gtk3`, `libayatana-appindicator`, `glib2`, `polkit` et `libcap`. Les noms des paquets varient selon la distribution. Les binaires Linux sont liés dynamiquement ; compilez localement si les exigences glibc ou bibliothèques système d'une archive ne correspondent pas à votre système.

Pour accorder manuellement la capacité d'utiliser les ports privilégiés :

```sh
sudo setcap cap_net_bind_service=+ep target/release/nx2-station
./target/release/nx2-station
```

### macOS

Installez les outils de ligne de commande Xcode et Rust stable, puis compilez sur le Mac cible :

```sh
xcode-select --install
cargo build --release
./target/release/nx2-station
```

Les archives de release fournissent le bundle `.app` signé ad hoc ; une compilation Cargo locale produit l’exécutable. macOS 11 ou ultérieur est requis.

### Contrôles

```sh
cargo fmt --check
cargo test --no-default-features
cargo test
cargo clippy --all-targets -- -D warnings
cargo build --release
```

Pour vérifier le cœur sans accès à crates.io :

```sh
./scripts/test-core.sh          # tous les tests du cœur, y compris sockets loopback
./scripts/test-core.sh --pure   # tests sans ouverture de sockets
```

`scripts/check-windows-build.ps1` vérifie les imports et le manifeste administrateur d'une compilation release Windows avec les outils Visual Studio et le SDK Windows installés. Le workflow `.github/workflows/ci.yml` compile les cinq cibles natives et publie leurs archives ainsi que `SHA256SUMS` dans une GitHub Release uniquement lors du push d’un tag strict `vX.X.X` correspondant à la version de `Cargo.toml`. Aucun build ni publication de release ne démarre sur une branche ou une pull request. Compilation et contrôles automatiques ne remplacent pas les essais de l'interface, de la notification, des pilotes graphiques et de la console sur le matériel cible.

Pour publier la version `0.2.0` après vérification du code et de la version Cargo, le responsable peut exécuter (remplacez `TeslaFr` par le nom de votre remote si nécessaire) :

```sh
git tag v0.2.0
git push TeslaFr v0.2.0
```

## Docker et la page web

NX2 Station fonctionne aussi sans fenêtre, comme un serveur piloté depuis une page web : les mêmes services, équipements, trafic, règles DNS, domaines masqués, scripts et paramètres que l’application de bureau, dans les mêmes douze langues. La page s’adapte à l’écran, du téléphone au moniteur 4K, en clair comme en sombre.

```sh
docker compose up -d        # construit l’image, puis la démarre
# puis ouvrir http://<adresse de la machine>:8080
```

`docker-compose.yml` utilise le réseau de l’hôte (`network_mode: host`), le montage simple et recommandé sous Linux : le programme voit les vraies adresses de la machine et l’adresse propre à chaque console. DNS + HTTP démarrent avec le conteneur ; les paramètres, la liste de blocage, `scripts.yaml` et les environnements des scripts sont dans le volume `/data`.

| Variable | Effet |
| --- | --- |
| `NX2_PASSWORD` | Demande ce mot de passe sur la page (HTTP Basic, nom d’utilisateur quelconque). Sans elle, la page est ouverte à quiconque atteint le port 8080 : à garder sur un réseau de confiance. |
| `NX2_WEB_ADDR` | Adresse d’écoute de la page ; `0.0.0.0:8080` par défaut. |
| `NX2_ANSWER_IP` | Adresse que les consoles doivent utiliser comme DNS. Nécessaire quand le conteneur a son propre réseau (Docker Desktop sous Windows ou macOS), où rien à l’intérieur ne voit l’adresse de l’hôte. |
| `NX2_AUTOSTART=0` | Ne démarre pas DNS + HTTP avec le programme. |

Sans le réseau de l’hôte, publiez les ports `53/udp`, `53/tcp`, `80/tcp` et `8080/tcp` et renseignez `NX2_ANSWER_IP` ; le bloc commenté de `docker-compose.yml` montre comment. Toutes les consoles peuvent alors apparaître sous l’adresse de la passerelle Docker, comme un seul équipement.

Le même serveur fonctionne hors de Docker : `cargo build --release --no-default-features --features web --bin nx2-station-web`. Les ports 53 et 80 demandent les privilèges habituels. La page est en HTTP simple : le mot de passe y circule en clair, comme toute authentification Basic sans TLS.

## Licence et attribution

MIT ; voir [LICENSE](LICENSE) et [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

Bibliothèques graphiques : [eframe](https://github.com/emilk/egui) et [tray-icon](https://github.com/tauri-apps/tray-icon). Références permissions/compilation : [runtime C statique Rust](https://doc.rust-lang.org/reference/linkage.html#static-and-dynamic-c-runtimes), [manifestes UAC Microsoft](https://learn.microsoft.com/en-us/windows/win32/secbp/running-with-administrator-privileges/) et [pkexec/Polkit](https://www.freedesktop.org/software/polkit/docs/master/pkexec.1.html).
