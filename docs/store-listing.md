# Microsoft Store listing copy (Muninn Notes)

Ready-to-paste text for the first submission. Product name is the reserved name **Muninn Notes**
in every language. Leave **What's new in this version** blank for the first submission.

Limits: description 10,000 characters (plain text, no URLs), short description 1,000 (keep under
270), features up to 20, 200 characters each (one per line, no bullets — the Store adds them),
keywords up to 7, 40 characters each. Privacy policy URL goes in the listing's Properties page:
`https://muninn.ravenwoodsoftware.dev/privacy/`.

The public listing **is live** at <https://apps.microsoft.com/detail/9N74QH5Q77TR> (2026-12-02).
The README, the landing-page Windows tile and the `/download/` Windows card link to it; the
"listing pending" notes were removed in #353/#354. This file stays as the submitted copy and
localisation reference.

At least one screenshot is required, 1366×768 or larger PNG, uploaded for each language. The
`docs/*.png` stills are 2360×1560; resize or recapture at 1366×768 before uploading.

The 300×300 app tile icon is `packaging/windows/Assets/StoreTile-300x300.png`, generated from
`assets/logo.png` by `scripts/gen-store-assets.ps1`. Upload it as the Store listing icon in every
language.

---

## English (United States)

**Short description**

A local-first Markdown vault with wikilinks, a searchable graph, Kanban boards, and private notes.

**Description**

Muninn Notes keeps your notes as plain Markdown files on your own device. There is no Muninn
account and no database to migrate: your vault is a folder of `.md` files you can open with any
text editor.

Write notes with `[[wikilinks]]` and watch the graph of connections appear. Switch between Write,
Read and Graph modes. Plan work on a Kanban board with drag-and-drop lanes, dates and tags, or draw
ideas on an Excalidraw-compatible board.

Your notes stay yours. Autosave writes files atomically, trash supports undo, crash recovery keeps
a copy of unsaved work, and conflict bars appear when another app changes a note you have open.
Per-note locks use Argon2id and AES-256-GCM if you want extra protection for a specific note.

Sync is optional and off by default. When you choose to connect, Muninn can work with Google Drive,
a GitHub repository, or another device on your Tailscale network. Sync never replaces the local
Markdown files, and no vault data is sent for the release check.

Muninn Notes supports English, German, Spanish, French and Portuguese, with keyboard shortcuts and
screen-reader access. The Microsoft Store handles installation and updates; the portable zip remains
available from the project site for people who prefer it.

**Product features** (one per line)

```
Plain Markdown notes stored locally as .md files
Wikilinks with a searchable connection graph
Write, Read and Graph modes
Kanban boards with drag-and-drop lanes, dates and tags
Excalidraw-compatible drawing boards
Optional per-note password protection
Atomic autosave and crash recovery
Trash with undo and conflict bars
Optional Google Drive, GitHub and Tailscale sync
Keyboard shortcuts and screen-reader support
```

**Keywords**

```
markdown
notes
wikilinks
knowledge graph
kanban
excalidraw
local first
```

---

## Deutsch (Deutschland)

**Short description**

Ein lokales Markdown-Notizbuch mit Wikilinks, Graph, Kanban-Boards und privaten Notizen.

**Description**

Muninn Notes speichert Ihre Notizen als einfache Markdown-Dateien auf Ihrem eigenen Gerät. Es gibt
kein Muninn-Konto und keine Datenbank: Ihr Notizbuch ist ein Ordner mit `.md`-Dateien, den Sie mit
jedem Texteditor öffnen können.

Schreiben Sie Notizen mit `[[Wikilinks]]` und sehen Sie das Netz ihrer Verbindungen. Wechseln Sie
zwischen den Modi Schreiben, Lesen und Graph. Planen Sie Aufgaben auf einem Kanban-Board mit
Ziehen und Ablegen, Daten und Tags oder zeichnen Sie Ideen auf einem Excalidraw-kompatiblen Board.

Ihre Notizen bleiben bei Ihnen. Das automatische Speichern schreibt Dateien atomar, der Papierkorb
unterstützt Rückgängig, die Wiederherstellung schützt ungespeicherte Änderungen, und Konfliktleisten
zeigen Änderungen anderer Programme an. Einzelne Notizen können mit Argon2id und AES-256-GCM
zusätzlich geschützt werden.

Synchronisierung ist optional und standardmäßig ausgeschaltet. Auf Wunsch arbeitet Muninn mit
Google Drive, einem GitHub-Repository oder einem anderen Gerät im Tailscale-Netzwerk. Die lokalen
Markdown-Dateien bleiben immer erhalten; für die Update-Prüfung werden keine Notizdaten gesendet.

Muninn Notes unterstützt Englisch, Deutsch, Spanisch, Französisch und Portugiesisch sowie
Tastenkürzel und Screenreader. Der Microsoft Store übernimmt Installation und Updates; das portable
ZIP bleibt auf der Projektseite verfügbar.

**Product features** (eine pro Zeile)

```
Lokale Markdown-Notizen als .md-Dateien
Wikilinks mit durchsuchbarem Verbindungsgraph
Modi Schreiben, Lesen und Graph
Kanban-Boards mit Ziehen und Ablegen, Daten und Tags
Excalidraw-kompatible Zeichenboards
Optionaler Passwortschutz pro Notiz
Atomares Autosave und Wiederherstellung nach Absturz
Papierkorb mit Rückgängig und Konfliktleisten
Optionale Synchronisierung mit Google Drive, GitHub und Tailscale
Tastenkürzel und Screenreader-Unterstützung
```

**Keywords**

```
Markdown
Notizen
Wikilinks
Wissensgraph
Kanban
Excalidraw
lokal
Notizbuch
```

---

## Español (España)

**Short description**

Un archivo de notas Markdown local con wikilinks, grafo, tableros Kanban y notas privadas.

**Description**

Muninn Notes guarda sus notas como archivos Markdown simples en su propio dispositivo. No hay una
cuenta de Muninn ni una base de datos que migrar: su archivo es una carpeta de archivos `.md` que
puede abrir con cualquier editor de texto.

Escriba notas con `[[wikilinks]]` y vea aparecer el grafo de conexiones. Cambie entre los modos
Escribir, Leer y Grafo. Planifique el trabajo en un tablero Kanban con arrastrar y soltar, fechas y
etiquetas, o dibuje ideas en un tablero compatible con Excalidraw.

Sus notas siguen siendo suyas. El guardado automático escribe los archivos de forma atómica, la
papelera permite deshacer, la recuperación conserva el trabajo sin guardar y las barras de conflicto
muestran cambios de otras aplicaciones. Si lo desea, puede proteger notas individuales con Argon2id
y AES-256-GCM.

La sincronización es opcional y está desactivada por defecto. Si decide activarla, Muninn puede
trabajar con Google Drive, un repositorio de GitHub u otro dispositivo en su red Tailscale. Los
archivos Markdown locales nunca se sustituyen y no se envían datos del archivo para la comprobación
de actualizaciones.

Muninn Notes admite inglés, alemán, español, francés y portugués, con atajos de teclado y lectores
de pantalla. Microsoft Store gestiona la instalación y las actualizaciones; el ZIP portable sigue
disponible en la página del proyecto.

**Product features** (una por línea)

```
Notas Markdown locales guardadas como archivos .md
Wikilinks con grafo de conexiones consultable
Modos Escribir, Leer y Grafo
Tableros Kanban con arrastrar y soltar, fechas y etiquetas
Tableros de dibujo compatibles con Excalidraw
Protección opcional con contraseña por nota
Guardado automático atómico y recuperación tras fallo
Papelera con deshacer y barras de conflicto
Sincronización opcional con Google Drive, GitHub y Tailscale
Atajos de teclado y compatibilidad con lectores de pantalla
```

**Keywords**

```
markdown
notas
wikilinks
grafo
kanban
excalidraw
local
cuaderno
```

---

## Français (France)

**Short description**

Un carnet Markdown local avec wikilinks, graphe, tableaux Kanban et notes privées.

**Description**

Muninn Notes conserve vos notes sous forme de fichiers Markdown simples sur votre propre appareil.
Il n'y a ni compte Muninn ni base de données à migrer : votre coffre est un dossier de fichiers
`.md` que vous pouvez ouvrir avec n'importe quel éditeur de texte.

Écrivez des notes avec des `[[wikilinks]]` et voyez le graphe de leurs connexions apparaître.
Basculez entre les modes Écriture, Lecture et Graphe. Organisez votre travail sur un tableau Kanban
avec glisser-déposer, dates et étiquettes, ou dessinez vos idées sur un tableau compatible avec
Excalidraw.

Vos notes restent les vôtres. L'enregistrement automatique écrit les fichiers de façon atomique, la
corbeille permet d'annuler, la récupération préserve le travail non enregistré et des barres de
conflit signalent les modifications faites par d'autres applications. Si vous le souhaitez, vous
pouvez protéger une note individuelle avec Argon2id et AES-256-GCM.

La synchronisation est facultative et désactivée par défaut. Si vous l'activez, Muninn peut
travailler avec Google Drive, un dépôt GitHub ou un autre appareil de votre réseau Tailscale. Les
fichiers Markdown locaux ne sont jamais remplacés, et aucune donnée de note n'est envoyée pour la
vérification des mises à jour.

Muninn Notes prend en charge l'anglais, l'allemand, l'espagnol, le français et le portugais, avec
des raccourcis clavier et l'accessibilité aux lecteurs d'écran. Le Microsoft Store gère
l'installation et les mises à jour ; le ZIP portable reste disponible sur le site du projet.

**Product features** (une par ligne)

```
Notes Markdown locales stockées sous forme de fichiers .md
Wikilinks avec graphe de connexions consultable
Modes Écriture, Lecture et Graphe
Tableaux Kanban avec glisser-déposer, dates et étiquettes
Tableaux de dessin compatibles avec Excalidraw
Protection facultative par mot de passe pour chaque note
Enregistrement automatique atomique et récupération après plantage
Corbeille avec annulation et barres de conflit
Synchronisation facultative avec Google Drive, GitHub et Tailscale
Raccourcis clavier et prise en charge des lecteurs d'écran
```

**Keywords**

```
markdown
notes
wikilinks
graphe
kanban
excalidraw
local
carnet
```

---

## Português (Brasil)

**Short description**

Um cofre de notas Markdown local com wikilinks, grafo, quadros Kanban e notas privadas.

**Description**

O Muninn Notes mantém suas notas como arquivos Markdown simples no seu próprio dispositivo. Não há
conta Muninn e nem banco de dados para migrar: seu cofre é uma pasta de arquivos `.md` que pode ser
aberta com qualquer editor de texto.

Escreva notas com `[[wikilinks]]` e veja o grafo de conexões aparecer. Alterne entre os modos
Escrever, Ler e Grafo. Planeje o trabalho em um quadro Kanban com arrastar e soltar, datas e tags,
ou desenhe ideias em um quadro compatível com Excalidraw.

Suas notas continuam suas. A gravação automática grava arquivos de forma atômica, a lixeira permite
desfazer, a recuperação preserva o trabalho não salvo e barras de conflito mostram alterações feitas
por outros aplicativos. Se quiser, você pode proteger uma nota específica com Argon2id e AES-256-GCM.

A sincronização é opcional e desativada por padrão. Ao ativá-la, o Muninn pode trabalhar com Google
Drive, um repositório GitHub ou outro dispositivo na sua rede Tailscale. Os arquivos Markdown locais
nunca são substituídos, e nenhum dado do cofre é enviado para a verificação de atualizações.

O Muninn Notes aceita inglês, alemão, espanhol, francês e português, com atalhos de teclado e
acessibilidade para leitores de tela. A Microsoft Store cuida da instalação e das atualizações; o ZIP
portátil continua disponível no site do projeto.

**Product features** (uma por linha)

```
Notas Markdown locais armazenadas como arquivos .md
Wikilinks com grafo de conexões pesquisável
Modos Escrever, Ler e Grafo
Quadros Kanban com arrastar e soltar, datas e tags
Quadros de desenho compatíveis com Excalidraw
Proteção opcional por senha por nota
Gravação automática atômica e recuperação após falha
Lixeira com desfazer e barras de conflito
Sincronização opcional com Google Drive, GitHub e Tailscale
Atalhos de teclado e suporte a leitores de tela
```

**Keywords**

```
markdown
notas
wikilinks
grafo
kanban
excalidraw
local
caderno
```

---

## What's new in this version

Leave blank for the first submission. For the next update, use:

**EN:** This release adds a Microsoft Store package for Windows, a packaged start-at-login option,
and fixes Windows path and file-watcher test issues.

**DE:** Dieses Release fügt ein Microsoft Store-Paket für Windows, eine Start-bei-Anmeldung-Option
für das verpackte Programm und Korrekturen für Windows-Pfade und Dateiüberwachung hinzu.

**ES:** Esta versión añade un paquete para Microsoft Store en Windows, una opción de inicio al
iniciar sesión para la app empaquetada y correcciones de rutas y vigilancia de archivos en Windows.

**FR:** Cette version ajoute un package Microsoft Store pour Windows, une option de démarrage à la
connexion pour l'application empaquetée et corrige des problèmes de chemins et de surveillance de
fichiers sous Windows.

**PT-BR:** Esta versão adiciona um pacote para a Microsoft Store no Windows, uma opção de iniciar ao
fazer login para o app empacotado e corrige problemas de caminhos e monitoramento de arquivos no
Windows.
