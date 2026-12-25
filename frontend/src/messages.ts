// German source labels are stable translation keys. Keep technical identifiers,
// user content and provider model names outside this dictionary.
export const english: Record<string, string> = {
  "Ausgehendes VPN": "Outgoing VPN",
  "Privater Kurzchat": "Private short chat",
  "Private Chats konfigurieren": "Configure private chats",
  "Jetzt löschen": "Delete now",
  "Datei anhängen": "Attach file",
  "Private Nachricht": "Private message",
  Suche: "Search",
  "Für private Chats muss die Administration zuerst ein Standardmodell auswählen.":
    "An administrator must select a default model for private chats first.",
  "Der private Chat ist derzeit nicht verfügbar.":
    "Private chat is currently unavailable.",
  "Die Nachricht konnte nicht gesendet werden.": "Could not send this message.",
  "Code läuft in einer eigenen temporären lokalen VM.":
    "Code runs in a dedicated temporary local VM.",
  "Antwort abgebrochen oder nicht verfügbar.":
    "Response cancelled or unavailable.",
  "Verlauf nur im RAM. Beim Schließen, bei Verbindungsverlust oder nach 30 Minuten ohne Aktivität wird alles verworfen. Modell- und Suchanbieter können übermittelte Daten verarbeiten.":
    "History stays in RAM. Closing the chat, losing the connection or 30 minutes of inactivity discards the session. Model and search providers may process the data you send.",
  "Websuche und Seitenabruf": "Web search and page retrieval",
  "Websuche konfigurieren": "Configure web search",
  Suchanbieter: "Search provider",
  "Gilt für Kurzchats und Projektagenten ab der nächsten Nachricht. Ein fest gewählter Dienst ersetzt die Websuche des Modells. Bei Fehlern findet kein Anbieterwechsel statt.":
    "Applies to short chats and project agents from the next message. Selecting a service replaces the model’s web search. Errors never switch providers.",
  "Kurzchats per E-Mail": "Short chats by email",
  Deaktiviert: "Disabled",
  "E-Mails von zugelassenen Absendern starten einen privaten Kurzchat. Die Antwort und bereitgestellte Dateien gehen an die Absenderadresse.":
    "Email from allowed senders starts a private short chat. The reply and delivered files go to the sender's address.",
  "Mailbox konfigurieren": "Configure mailbox",
  Erinnerungen: "Memories",
  "Kurzchat-Erinnerung speichern": "Save short chat memory",
  "Persönliche Provider": "Personal providers",
  "Persönliche Fernmaschinen": "Personal remote machines",
  "Persönliche SSH-Schlüssel": "Personal SSH keys",
  "Persönliches Modell": "Personal model",
  Persönlich: "Personal",
  "Persönlichen Provider verbinden": "Connect a personal provider",
  "Projekt · Schreibgeschützt": "Project · Read-only",
  Zugriff: "Access",
  "Nur lesen": "Read-only",
  Schreiben: "Can edit",
  "Der Eigentümer der Fernmaschine muss den Host-Schlüssel bestätigen.":
    "The remote machine owner must confirm the host key.",
  "Projekt umziehen": "Move project",
  "Projektvorgang läuft": "Project operation in progress",
  "Projekt wird archiviert": "Archiving project",
  "Projekt wird umgezogen": "Moving project",
  "Projekt wird gelöscht": "Deleting project",
  "Projekt-VMs werden zurückgesetzt": "Resetting project VMs",
  "Laufende Unterhaltungen und Jobs werden gestoppt.":
    "Stopping active conversations and jobs.",
  "Git-Arbeitskopien und Projektspeicher werden geprüft.":
    "Checking Git worktrees and project storage.",
  "Fernmaschinen werden bereinigt.": "Cleaning up remote machines.",
  "Unterhaltungen und Projektdaten werden entfernt.":
    "Removing conversations and project data.",
  "Zentrale setzt die VMs des Projekts zurück.":
    "Zentrale is resetting the project VMs.",
  "Zur Projektübersicht": "Back to projects",
  "Umzug starten": "Start move",
  "Umzug fortsetzen": "Resume move",
  "Projektdaten werden übertragen …": "Transferring project data …",
  "Altes Setup wird bereinigt …": "Cleaning up the old setup …",
  "Zentrale überträgt den Arbeitsbereich samt Git-Daten und verwaltetem Projektspeicher. Nach der Prüfung räumt Zentrale das alte Setup auf. Am Ziel startet bei Bedarf eine frische VM. Laufende Unterhaltungen und Jobs werden gestoppt. Schließe vorher die Editoren und Terminals des Projekts.":
    "Zentrale transfers the workspace, Git data, and managed project storage. After verifying the transfer, Zentrale cleans up the old setup. A fresh VM starts on demand at the destination. Zentrale stops active conversations and jobs. Close the project's editors and terminals before starting.",
  "Humanizer einrichten": "Configure Humanizer",
  "Modell auswählen": "Choose model",
  "Modal-Humanizer wird bereitgestellt …": "Deploying Modal Humanizer …",
  "Wird bereitgestellt": "Deploying",
  "Proxy-Token (Web Function)": "Proxy token (Web Function)",
  "API-Token (Modal-Funktion)": "API token (Modal Function)",
  "GPU-Inferenz": "GPU inference",
  "Zugang ansehen": "View connection",
  "Agenten verwenden diesen Zugang über run_hosted_model mit einem Endpunkt und dessen Eingabedaten.":
    "Agents use this connection through run_hosted_model with an endpoint and its input data.",
  "Gehostetes Modell ausführen": "Run a hosted model",
  "Text umformulieren": "Rewrite text",
  "VM-Limit pro Start · {minutes} CPU-Minuten":
    "VM limit per boot · {minutes} CPU minutes",
  "Checkout-Verzeichnisse (optional)": "Checkout directories (optional)",
  "Ein Verzeichnis pro Zeile. Beim ersten Checkout werden diese Verzeichnisse und die Dateien auf oberster Ebene angelegt. Leer lassen für einen vollständigen Checkout.":
    "Enter one directory per line. The initial checkout includes these directories and top-level files. Leave blank for a full checkout.",
  Befehle: "Commands",
  Befehlspalette: "Command palette",
  Aktionen: "Actions",
  Aktion: "Action",
  "Aktionen, Projekte und Unterhaltungen suchen":
    "Search actions, projects, and conversations",
  "Keine Treffer": "No results",
  Navigieren: "Navigate",
  "Anweisung des Hauptagenten": "Instruction from main agent",
  "Bericht des Subagenten": "Subagent report",
  "Nebenfrage zum aktuellen Verlauf stellen":
    "Ask a side question about this thread",
  "An der aktuellen Aufgabe weiterarbeiten":
    "Continue working on the current task",
  "Den aktuellen Agenten stoppen": "Stop the current agent",
  "Über OAuth verbunden": "Connected through OAuth",
  "Browser-Anmeldung": "Browser sign-in",
  "Anmeldung übermittelt. Kehre zum ursprünglichen Fenster zurück.":
    "Sign-in submitted. Return to the original window.",
  "Diese Anmeldung konnte nicht abgeschlossen werden. Starte sie im ursprünglichen Fenster erneut.":
    "This sign-in could not be completed. Start it again in the original window.",
  "Fenster schließen": "Close window",
  "{name} hinzufügen": "Add {name}",
  "Google-API-Konto": "Google API account",
  "Token ersetzen": "Replace token",
  "Nebenfrage (/side)": "Side question (/side)",
  Nebenunterhaltung: "Side conversation",
  "Frage zum Hauptthread": "Question about the main thread",
  "Was möchtest du zum Hauptthread wissen?":
    "What would you like to know about the main thread?",
  "Was möchtest du wissen?": "What would you like to know?",
  "Nebenfrage senden": "Send side question",
  "Nebenunterhaltung wird geöffnet …": "Opening side conversation …",
  "Nebenunterhaltung beendet. Für weitere Fragen den Drawer neu öffnen.":
    "Side conversation ended. Reopen the drawer for more questions.",
  "Die Nebenfrage darf höchstens 16000 Bytes lang sein.":
    "The side question must not exceed 16000 bytes.",
  "Ungültige Antwort der Nebenunterhaltung.":
    "Invalid side conversation response.",
  "Nebenfrage fehlgeschlagen.": "Side question failed.",
  Abgebrochen: "Cancelled",
  Belege: "Evidence",
  "Bestehende Umgebung wird geprüft …": "Checking the existing environment …",
  "Vorbereitete Umgebung ist bereit …": "Prepared environment is ready …",
  Zeitlimit: "Time limit",
  "Zeitlimit erreicht": "Time limit reached",
  "Freigabemissverständnis klären": "Clarify approval misunderstanding",
  Anhänge: "Attachments",
  "Dateien hier ablegen": "Drop files here",
  "Dateien auswählen": "Choose files",
  "Dateien anhängen": "Attach files",
  "Anhang entfernen: {name}": "Remove attachment: {name}",
  "Herunterladen: {name}": "Download: {name}",
  "Vorschau: {name}": "Preview: {name}",
  "Bild öffnen: {name}": "Open image: {name}",
  "Hugging-Face-Dataset ansehen": "Browse Hugging Face dataset",
  "Hugging-Face-Dataset herunterladen": "Download Hugging Face dataset",
  "Hugging-Face-Dataset veröffentlichen": "Publish Hugging Face dataset",
  "Lege fest, wo Kurzchats bei Bedarf Befehle ausführen und wie lange ihre Daten aufbewahrt werden.":
    "Choose where short chats run commands when needed and how long their data is kept.",
  "Datei bereitstellen": "Deliver file",
  "Die Office-Vorschau konnte nicht geöffnet werden. Du kannst die Datei herunterladen.":
    "The Office preview couldn't open. You can download the file instead.",
  "Anhänge werden hochgeladen …": "Uploading attachments …",
  "Anhänge werden geladen …": "Loading attachments …",
  "Anhänge werden gespeichert …": "Saving attachments …",
  "Anhänge konnten im Browser nicht gespeichert werden.":
    "Attachments could not be saved in the browser.",
  "Gespeicherte Anhänge konnten nicht geladen werden.":
    "Saved attachments could not be loaded.",
  "Upload abbrechen": "Cancel upload",
  "Eine Datei darf höchstens 25 MiB groß sein.":
    "A file must not exceed 25 MiB.",
  "Anhänge dürfen zusammen höchstens 100 MiB groß sein.":
    "Attachments must not exceed 100 MiB in total.",
  "Upload abgebrochen. Entwurf und Anhänge bleiben erhalten.":
    "Upload canceled. Your draft and attachments are preserved.",
  "Ordner bitte als Archiv anhängen.": "Please attach folders as archives.",
  "Ungültige Upload-Bestätigung.": "Invalid upload confirmation.",
  "Modellverbindung unterbrochen, neuer Versuch …":
    "Model connection interrupted, retrying …",
  "Unterbrochen, neuer Versuch folgt automatisch …":
    "Interrupted, retrying automatically …",
  "Wartet auf einen freien Rechner im Pool …":
    "Waiting for an available machine in the pool …",
  Aktiv: "Active",
  Arbeitsziel: "Goal",
  "Kein Codex-Ziel": "No Codex goal",
  "Gespeichertes Arbeitsziel": "Saved goal",
  "Der Auto-Approver hat noch offene Arbeit festgestellt.":
    "The auto-approver identified remaining work.",
  Zielstatus: "Goal status",
  "Ziel setzen": "Set goal",
  "Ziel ansehen": "View goal",
  "Zielstatus anfordern": "Request goal status",
  "Zielabschluss prüfen": "Review goal completion",
  "Ziel erreicht": "Goal achieved",
  Blockiert: "Blocked",
  Pausiert: "Paused",
  "Tokenbudget erreicht": "Token budget reached",
  "Nutzungslimit erreicht": "Usage limit reached",
  Verworfen: "Discarded",
  "Weitere Arbeit nötig": "More work required",
  "Durch neue Anweisung überholt": "Superseded by new instruction",
  "Abschluss wird geprüft": "Completion under review",
  "Auto-Approver prüft den Zielabschluss …":
    "Auto-approver is reviewing goal completion …",
  "Anbieter hat die Anfrage abgelehnt; der Verlauf wird für einen neuen Anlauf verdichtet …":
    "The provider declined the request; condensing the conversation for a new attempt …",
  "Wiederanlauf nach Anbieterablehnung": "Recovery after a provider rejection",
  "Geprüfte Belege": "Verified evidence",
  "Ziel pausieren": "Pause goal",
  "Ziel fortsetzen": "Resume goal",
  "Ziel verwerfen": "Discard goal",
  Ausgeführt: "Executed",
  "Unteragent anweisen": "Steer subagent",
  "Noch kein Ziel gesetzt": "No goal set yet",
  "Keine Abschlussprüfung erfasst": "No completion review recorded",
  Nachrichtenwarteschlange: "Message queue",
  "Wartende Nachrichten": "Pending messages",
  "Wird gesendet …": "Sending …",
  "Übernahme noch nicht bestätigt. Wird erneut versucht.":
    "Receipt not confirmed yet. Will retry.",
  "Auf dem Server eingereiht": "Queued on the server",
  "Vom Server übernommen": "Accepted by the server",
  "Nachricht erneut senden": "Retry sending message",
  "Noch nicht übernommen": "Not accepted yet",
  "Verarbeitung fortsetzen": "Resume processing",
  "Der Anbieter hat die Modellanfrage abgelehnt.":
    "The provider declined the model request.",
  "Der Arbeitsstand bleibt erhalten. Präzisiere in einer neuen Nachricht das Ziel und den zulässigen Umfang.":
    "Your progress is saved. Clarify the goal and authorized scope in a new message.",
  "Der Arbeitsstand bleibt erhalten. Präzisiere das Ziel und den zulässigen Umfang im Hauptchat.":
    "Your progress is saved. Clarify the goal and authorized scope in the main conversation.",
  "Wartende Nachricht bearbeiten": "Edit queued message",
  "Wartende Nachricht entfernen": "Remove queued message",
  "Nachricht übernommen …": "Message accepted …",
  "Verbindung zur Maschine wird hergestellt …": "Connecting to the machine …",
  "Projektverzeichnis wird vorbereitet …": "Preparing project directory …",
  "Repository wird vorbereitet …": "Preparing repository …",
  "Die Datei ist zu groß für den Download.":
    "The file is too large to download.",
  "Die Datei ist zu groß für die Vorschau.":
    "The file is too large to preview.",
  "Die Datei wurde im Projekt nicht gefunden.":
    "The file was not found in the project.",
  "Die Datei konnte nicht geladen werden.": "The file could not be loaded.",
  "Datei wird geladen …": "Loading file …",
  "Diese GAEB-Datei ist ungültig oder wird nicht unterstützt.":
    "This GAEB file is invalid or unsupported.",
  EP: "Price",
  "Office-Vorschau wird gestartet …": "Starting Office preview …",
  "Für diesen Dateityp gibt es keine Vorschau.":
    "This file type has no preview.",
  Herunterladen: "Download",
  "Sandbox wird geprüft …": "Checking sandbox …",
  "Umgebung wird wiederhergestellt …": "Restoring environment …",
  "Sandbox wird vorbereitet …": "Preparing sandbox …",
  Subagent: "Subagent",
  "Zufällige Stichprobe: 10 % der Rechner, mindestens 3, höchstens 8. Kleine Pools werden vollständig geprüft.":
    "Random sample: 10% of machines, at least 3, at most 8. Small pools are checked in full.",
  "Verbindungen werden geprüft …": "Checking connections …",
  "Pool-Verbindungsprüfung": "Pool connection check",
  "Stichprobe geprüft": "Sample checked",
  "{successful} von {checked} geprüften Rechnern bereit ({total} im Pool).":
    "{successful} of {checked} checked machines ready ({total} in the pool).",
  "GPU-PCI-Geräte": "GPU PCI devices",
  "Die Eigenschaft GPU aktiviert die automatische Erkennung, auch für NVIDIA ohne Root-Rechte. Explizite PCI-Adressen benötigen administrative VFIO-Freigabe und passende Gasttreiber.":
    "The GPU property enables automatic discovery, including rootless NVIDIA access. Explicit PCI addresses require administrator-provided VFIO access and matching guest drivers.",
  "Pool-Schlüssel": "Pool key",
  "Den Anmeldeschlüssel verwaltet die Zentrale automatisch. Hostschlüssel und CAs können unter known_hosts hinterlegt werden.":
    "Zentrale manages the login key automatically. Host keys and CAs can be included under known_hosts.",
  "Den öffentlichen Pool-Schlüssel in ~/.ssh/authorized_keys der Pool-Mitglieder hinterlegen. Bei gemeinsamem Home genügt das einmal.":
    "Add the public pool key to ~/.ssh/authorized_keys on the pool members. With a shared home, this only needs to be done once.",
  "Prozessausgabe abrufen": "Read process output",
  Läuft: "Running",
  "Live-Antwort": "Live response",
  "Subagenten von {name}": "Subagents of {name}",
  "Antwort unterbrochen": "Response interrupted",
  "Antwort wird vorbereitet …": "Preparing response …",
  "Werkzeuge werden ausgeführt …": "Running tools …",
  "Auto-Approver prüft den Werkzeugaufruf …":
    "Auto-Approver is reviewing the tool call …",
  "Code wird ausgeführt …": "Running code …",
  "Python-Umgebung wird eingerichtet …": "Setting up the Python environment …",
  "Websuche läuft …": "Searching the web …",
  "Webseite wird gelesen …": "Reading web page …",
  "Dateifreigaben werden aufgelistet …": "Listing file shares …",
  "Dateifreigabe wird durchsucht …": "Searching file share …",
  "Wissensbasis wird durchsucht …": "Searching knowledge base …",
  "Systemprompt ergänzen": "Extend system prompt",
  Wissensbasis: "Knowledge base",
  "Wissensbasis verwalten": "Manage knowledge base",
  "Datei wird gelesen …": "Reading file …",
  "Datei wird bereitgestellt …": "Delivering file …",
  "Text wird umformuliert …": "Rewriting text …",
  "Schreibt …": "Writing …",
  "Denkt nach …": "Thinking …",
  "Arbeitet …": "Working …",
  "Ausgabe öffnen: {command}": "Open output: {command}",
  "Job beenden: {command}": "Stop job: {command}",
  "Code-Editor wird geladen …": "Loading code editor …",
  "Der Code-Editor konnte nicht geladen werden. YAML kann weiterhin im Textfeld bearbeitet werden.":
    "The code editor could not be loaded. You can still edit YAML in the text field.",
  "workspace_root muss auf allen Pool-Mitgliedern dieselbe persistente Freigabe bezeichnen. Bei gemeinsamem Home ist auch ein Pfad unter ~/ möglich.":
    "workspace_root must refer to the same persistent shared storage on every pool member. A path below ~/ also works with a shared home.",
  "Persistentes Projektverzeichnis": "Persistent project directory",
  Projektverzeichnis: "Project directory",
  "Alle neuen Projekte erhalten hier automatisch einen eigenen Ordner. ~/ bezieht sich auf den SSH-Benutzer.":
    "Each new project automatically gets its own folder here. ~/ refers to the SSH user’s home.",
  "Arbeitsbereich wird automatisch angelegt":
    "Workspace is created automatically",
  "Der Arbeitsbereich wird automatisch auf der gewählten Maschine oder im Pool angelegt.":
    "The workspace is created automatically on the selected machine or in the pool.",
  "workspace root must be an absolute directory other than / or a directory below ~/":
    "Enter an absolute directory other than /, or a directory below ~/.",
  "workspace root contains invalid characters":
    "The project directory contains invalid characters.",
  Weiter: "Continue",
  Zurück: "Back",
  "Commit-Identität anpassen": "Customize commit identity",
  "Schritt {current} von {total}": "Step {current} of {total}",
  Einrichtungsschritte: "Setup steps",
  "Wie heißt dein Projekt?": "What is your project called?",
  "Wo sollen die Agenten arbeiten?": "Where should agents work?",
  "Welches Repository gehört dazu?":
    "Which repository belongs to this project?",
  "Optional. Du kannst auch ohne Repository fortfahren und es später verbinden.":
    "Optional. You can continue without a repository and connect one later.",
  "Wer soll als Commit-Autor erscheinen?":
    "Who should appear as the commit author?",
  "Wie erreichen wir die Maschine?": "How do we reach the machine?",
  "Name und SSH-Adresse der Fernmaschine festlegen.":
    "Set the remote machine’s name and SSH address.",
  "Wie meldet sich die Zentrale an?": "How should Zentrale sign in?",
  "Wähle einen SSH-Schlüssel und bei Bedarf Jump-Hosts.":
    "Choose an SSH key and, if needed, jump hosts.",
  "Wie sollen Agenten hier arbeiten?": "How should agents work here?",
  "Hinterlege den öffentlichen Schlüssel auf der Maschine in ~/.ssh/authorized_keys.":
    "Add the public key to ~/.ssh/authorized_keys on the machine.",
  "Neuen SSH-Schlüssel erzeugen": "Generate a new SSH key",
  "Prozess fortsetzen": "Continue process",
  "MCP-Server verbinden": "Connect MCP server",
  "MCP-Verbindungen prüfen": "Check MCP connections",
  "MCP-Werkzeuge entdecken": "Discover MCP tools",
  "MCP-Werkzeug ausführen": "Run MCP tool",
  "MCP-Verbindung beenden": "Disconnect MCP server",
  "Werkzeuge kombinieren": "Combine tools",
  "Werkzeug suchen": "Find tool",
  "Originalanweisungen lesen": "Read original instructions",
  "Ausgeführte Werkzeuge": "Executed tools",
  "Dateien ändern": "Edit files",
  "Plan aktualisieren": "Update plan",
  "Repository ändern": "Change repository",
  "Projekte: {names}": "Projects: {names}",
  "Repo-Zugriff besteht. Aktuell keinem Projekt zugewiesen.":
    "Repository access remains active. No project currently uses this key.",
  "Repo-Zugriff beim Anbieter widerrufen und den Schlüssel dauerhaft löschen?":
    "Revoke repository access at the provider and permanently delete the key?",
  "Zugriff widerrufen": "Revoke access",
  "Git-Verbindungen": "Git connections",
  "Repositories auswählen oder erstellen. Die Zentrale verwaltet den passenden Deploy-Key automatisch.":
    "Select or create repositories. Zentrale manages the matching deploy key automatically.",
  "OAuth-App konfigurieren": "Configure OAuth app",
  "{name} verbinden": "Connect {name}",
  Fertig: "Done",
  "Repository auswählen": "Select repository",
  "Repository (optional)": "Repository (optional)",
  "Auswahl entfernen": "Clear selection",
  "Git-Dienst": "Git service",
  "Über Git-Dienst auswählen": "Choose from a Git service",
  "SSH-URL eingeben": "Enter SSH URL",
  "Repository-SSH-URL": "Repository SSH URL",
  "Hinterlege den öffentlichen Schlüssel beim Git-Server, damit Zentrale auf das Repository zugreifen kann.":
    "Add the public key to the Git server so Zentrale can access the repository.",
  "Hinterlege den Host-Schlüssel eigener Git-Server unter Schlüssel → Vertrauenswürdige Hosts.":
    "Add the host key for self-hosted Git servers under Keys → Trusted hosts.",
  "Ein eigener Deploy-Key erlaubt Lesen und Schreiben. Vorhandene Repo-Schlüssel werden wiederverwendet.":
    "A dedicated deploy key allows read and write access. Existing repository keys are reused.",
  Repositories: "Repositories",
  Privat: "Private",
  Öffentlich: "Public",
  "Repository verbinden": "Connect repository",
  "Quelle manuell hinzufügen": "Add source manually",
  "Repo-Zugriff widerrufen und Schlüssel löschen":
    "Revoke repository access and delete key",
  "Nicht verwendet": "Not in use",
  "Zugang wirklich trennen?": "Disconnect this account?",
  "OAuth client ID is required": "Enter the OAuth app client ID.",
  "connect the Git account first": "Connect your Git account first.",
  "repository requires permission to manage deploy keys":
    "This repository requires permission to manage deploy keys.",
  "SSH key is assigned to another purpose":
    "This SSH key is assigned to another purpose.",
  "SSH key is already used for another purpose":
    "This SSH key is already used for another purpose.",
  "SSH key is still used by a project or machine":
    "Remove the key’s project or machine references first.",
  "configure the OAuth app client ID first":
    "Configure the OAuth app client ID first.",
  "Git account session expired; reconnect":
    "Your Git session has expired. Connect the account again.",
  "Git login expired; start again": "The sign-in has expired. Start again.",
  "Git account session could not be refreshed; reconnect":
    "The Git session could not be renewed. Connect the account again.",
  Agent: "Agent",
  "Aktionen für {name}": "Actions for {name}",
  Agentensteuerung: "Agent controls",
  "Agent wechseln": "Switch agent",
  "Agent wechseln: {name}": "Switch agent: {name}",
  Menü: "Menu",
  Projektaktionen: "Project actions",
  Arbeitsbereich: "Workspace",
  Änderungen: "Changes",
  "Quellen verwalten": "Manage sources",
  Editorverbindung: "Editor connection",
  "Laufende Jobs": "Running jobs",
  Agentenverlauf: "Agent transcript",
  "Dieser Verlauf ist schreibgeschützt.": "This transcript is read-only.",
  "Nachrichten und Werkzeugaktivität": "Messages and tool activity",
  "Zu neuesten Einträgen ↓": "Latest entries ↓",
  Werkzeugaufruf: "Tool call",
  Rückfrage: "Question",
  Code: "Code",
  Kopieren: "Copy",
  Kopiert: "Copied",
  "Code kopiert": "Code copied",
  "Codeblock: {language}": "Code block: {language}",
  "Kopieren nicht möglich. Den Code markieren und manuell kopieren.":
    "Could not copy. Select the code and copy it manually.",
  "Bild öffnen": "Open image",
  "Tabelle aus der Agentenantwort": "Table from the agent response",
  "VS Code in neuem Tab öffnen ↗": "Open VS Code in a new tab ↗",
  "Remote-Agent verbunden mit {machine}": "Remote agent connected to {machine}",
  "Ohne Sandbox": "No sandbox",
  "noch nicht ermittelt": "not checked yet",
  "Ermittlung fehlgeschlagen": "detection failed",
  "Sandbox: {selection}": "Sandbox: {selection}",
  "Zuletzt ermittelt: {time}": "Last checked: {time}",
  Benachrichtigungen: "Notifications",
  "Benachrichtigung schließen": "Dismiss notification",
  "Verbindung unterbrochen": "Connection interrupted",
  "Der Server ist gerade nicht erreichbar. Wir verbinden automatisch neu. Deine Eingaben bleiben erhalten.":
    "The server is currently unreachable. We’ll reconnect automatically. Your input is preserved.",
  "Jetzt verbinden": "Reconnect now",
  "Wieder verbunden": "Connection restored",
  "Die Daten werden aktualisiert. Fehlgeschlagene Aktionen bei Bedarf erneut ausführen.":
    "Your data is being refreshed. Retry failed actions if needed.",
  "Warten auf Verbindung …": "Waiting for connection …",
  "Schreib eine Nachricht …": "Write a message …",
  Schließen: "Close",
  "SSH-Port": "SSH port",
  "Preis unbekannt": "Price unknown",
  System: "System",
  Abbrechen: "Cancel",
  Abgelehnt: "Denied",
  Abgeschlossen: "Completed",
  Abmelden: "Sign out",
  Agenten: "Agents",
  Anfrage: "Request",
  Anmelden: "Sign in",
  Antworten: "Answer",
  Arbeitet: "Working",
  "Aufgabe oder neue Instruktion": "Task or new instruction",
  "Ausgabe öffnen": "Open output",
  Automatisch: "Automatic",
  Bearbeiten: "Edit",
  Benutzer: "User",
  Bereit: "Ready",
  "Cache: USD / 1 Mio. Tokens": "Cached input: USD / 1M tokens",
  "Container-Runtime freigeben": "Enable container runtime",
  Du: "You",
  "Eigene Antwort": "Your answer",
  "Eigene Schlüssel": "Your keys",
  "Eigenschaften (kommagetrennt)": "Properties (comma separated)",
  Einstellungen: "Settings",
  Entfernen: "Remove",
  "Erneut verbinden": "Reconnect",
  Fehler: "Error",
  Fehlgeschlagen: "Failed",
  Fernmaschinen: "Remote machines",
  Genehmigt: "Approved",
  Gestoppt: "Stopped",
  Hauptagent: "Main agent",
  Hauptnavigation: "Main navigation",
  "Input: USD / 1 Mio. Tokens": "Input: USD / 1M tokens",
  "Jump-Hosts (in Reihenfolge)": "Jump hosts (in order)",
  "Keine Fernmaschinen": "No remote machines",
  "Keine Jobs": "No jobs",
  "Keine Pools": "No pools",
  "Keine Provider konfiguriert": "No providers configured",
  "Keine Quellen": "No sources",
  "Keine SSH-Schlüssel": "No SSH keys",
  Kontext: "Context",
  "Kontextfenster (Tokens)": "Context window (tokens)",
  Kontextfenster: "Context window",
  "Belegt (ca.)": "Used (approx.)",
  "Freie Tokens (ca.)": "Available tokens (approx.)",
  "Limit (Tokens)": "Limit (tokens)",
  "Für dieses Modell ist keine Kontextgröße bekannt.":
    "The context window size is unknown for this model.",
  "Der Kontext wird bei Bedarf automatisch verdichtet.":
    "Context is automatically compacted when needed.",
  Laden: "Loading",
  "Maschine bearbeiten": "Edit machine",
  "Maschine hinzufügen": "Add machine",
  Maschinen: "Machines",
  Maschinentyp: "Machine type",
  "Eigener MicroVM-Runner (optional)": "Custom MicroVM runner (optional)",
  "Leer lassen, um den integrierten QEMU/KVM-Runner zu verwenden.":
    "Leave empty to use the built-in QEMU/KVM runner.",
  "microvm_command must be an absolute path when supplied":
    "Enter an absolute path for the custom MicroVM runner, or leave the field empty.",
  "Modell-ID": "Model ID",
  "Neue Fernmaschine": "New remote machine",
  "Neuer Agent": "New agent",
  "Keine geteilten Arbeitsverzeichnisse verfügbar.":
    "No shared workspaces available.",
  "Neues Projekt": "New project",
  "Nicht verbunden": "Not connected",
  "Noch keine Agenten": "No agents yet",
  "Noch keine Ausgabe": "No output yet",
  "Noch keine Projekte": "No projects yet",
  "Nur Auto-Approval": "Approval only",
  "Nur als alleiniger Benutzer": "Only when no other users are logged in",
  "Nur lesend": "Read only",
  "Nur lesend einbinden": "Use as a read-only source",
  "Output: USD / 1 Mio. Tokens": "Output: USD / 1M tokens",
  "Pool-Konfiguration": "Pool configuration",
  "Pool bearbeiten": "Edit pool",
  "Projekt anlegen": "Create project",
  "Projekt bearbeiten": "Edit project",
  "Projekt nicht gefunden": "Project not found",
  Projekte: "Projects",
  "Provider hinzufügen": "Add provider",
  "Provider konfigurieren": "Configure provider",
  "Quelle konfigurieren": "Configure source",
  Quellen: "Sources",
  "SSH-Schlüssel": "SSH key",
  "SSH-Schlüssel erzeugen": "Generate SSH key",
  Schlüssel: "Keys",
  Schlüsselart: "Key type",
  Speichern: "Save",
  Stoppen: "Stop",
  Trennen: "Disconnect",
  Unterbrochen: "Interrupted",
  "Verbindung prüfen": "Test connection",
  Dateifreigaben: "File shares",
  Verbunden: "Connected",
  Verlauf: "Conversation",
  Vertrauen: "Trust",
  "Vertrauen entziehen": "Revoke trust",
  "Vertrauenswürdige Hosts": "Trusted hosts",
  Verwerfen: "Discard",
  Verzeichnisname: "Directory name",
  Vorherige: "Previous",
  Weitere: "More",
  Werkzeug: "Tool",
  "YAML importieren / aktualisieren": "Import / update YAML",
  fiktiv: "equivalent",
  real: "actual",
  "Öffentlichen Schlüssel kopieren": "Copy public key",
  "Öffentlicher Host-Schlüssel": "Public host key",
  Öffnen: "Open",
  "Mehr anzeigen": "Show more",
  Sprache: "Language",
  Design: "Theme",
  Hell: "Light",
  Dunkel: "Dark",
  Deutsch: "Deutsch",
  "Entfernen bestätigen": "Confirm removal",
  "Dieses Element dauerhaft entfernen?": "Permanently remove this item?",
  "Fernzugang und davon abhängige Verbindungen entfernen? Projektzuordnungen werden gelöst und betroffene Editoren geschlossen. Projekte, Konversationen und Dateien bleiben erhalten.":
    "Remove this remote connection and dependent connections? Project assignments will be detached and affected editors closed. Projects, conversations and files will be preserved.",
  "Vertrauen wirklich entziehen?": "Revoke trust for this host key?",
  Gespeichert: "Saved",
  Erfolgreich: "Success",
  "Erneut versuchen": "Try again",
  "Eingaben prüfen und erneut speichern.":
    "Check the fields and try saving again.",
  "Dieses Feld ist erforderlich.": "This field is required.",
  "Eine gültige Zahl eingeben.": "Enter a valid number.",
  "Zum Inhalt springen": "Skip to content",
  "Schlüssel {id}": "Key {id}",
  "{count} Maschinen · maximal {max} gleichzeitig":
    "{count} machines · up to {max} at a time",
  "Unterhaltung teilen": "Share conversation",
  Freigaben: "Approvals",
  "Job-Ausgabe": "Job output",
  Tokens: "Tokens",
  "invalid password": "Incorrect password. Try again.",
  "password must contain 10–1024 bytes":
    "Use a password containing 10–1024 bytes.",
  "authentication required": "Sign in again to continue.",
  "setup is already complete": "The password is already configured. Sign in.",
  "too many login attempts; retry in one minute":
    "Too many attempts. Try again in one minute.",
  "remote provider URL requires HTTPS": "Use HTTPS for a remote provider.",
  "select a remote machine or pool": "Select a remote machine or pool.",
  "resource is still referenced":
    "This item is still in use. Remove its assignments first.",
  "SSH key is still referenced":
    "This SSH key is still in use. Remove its assignments first.",
  "project is still referenced":
    "This project still has agents or sources. Remove those assignments first.",
  "Projekt mit allen Agenten, Verläufen und Quellen dauerhaft entfernen? Repository-Dateien bleiben erhalten.":
    "Permanently remove this project with all agents, history and sources? Repository files will be preserved.",
  "stop the project agents and their jobs before removing it":
    "Stop this project's agents and their jobs before removing it.",
  "provider is still referenced":
    "Agents still use this provider. Select another provider first.",
  "model is required": "Enter a model ID.",
  "machine requires id, name, host, user and SSH key":
    "Enter a name, host, user and SSH key.",
  "workspace must be an absolute directory other than /":
    "Enter an absolute project directory other than /.",
  "Nur als Jump-Host verwenden": "Use as jump host only",
  "Diese Maschine dient ausschließlich als SSH-Zwischenstation. Gearbeitet wird auf den Zielmaschinen.":
    "This machine only forwards SSH connections. Work runs on the destination machines.",
  "Nur Jump-Host": "Jump host only",
  "SSH-Schlüssel umbenennen": "Rename SSH key",
  "SSH key name must be at most 200 characters without control characters":
    "SSH key names must contain at most 200 characters and no control characters.",
  Verwalten: "Manage",
  "Datensätze für Agenten freigeben.": "Make datasets available to agents.",
  "Mit Token verbinden": "Connect with a token",
  "Noch nicht festgelegt": "Not configured yet",
  "Noch keine vertrauenswürdigen Hosts": "No trusted hosts yet",
  "API-Schlüssel": "API key",
  Zugang: "Sign-in method",
  "Provider verbinden": "Connect provider",
  Verbinden: "Connect",
  "Modelle suchen": "Search models",
  "Name oder Modell-ID": "Name or model ID",
  Sprachmodell: "Language model",
  Sprachmodelle: "Language models",
  "Keine passenden Modelle. Modellliste beim Provider aktualisieren.":
    "No matching models. Refresh the provider’s model list.",
  geschätzt: "estimated",
  "Modell testen": "Test model",
  "Modelle ändern": "Change models",
  "Modelle werden geladen …": "Loading models …",
  "{count} Sprachmodelle": "{count} language models",
  "Erneut anmelden": "Sign in again",
  "Für Änderungen an GitHub-Actions-Workflows bitte die GitHub-Verbindung erneut autorisieren.":
    "Authorize the GitHub connection again to allow changes to GitHub Actions workflows.",
  "Modelle aktualisieren": "Refresh models",
  "Modelle ansehen": "View models",
  "select a provider and one of its discovered models":
    "Select a provider and one of its discovered models.",
  "configure global main and approver model defaults first":
    "Choose global defaults for the main model and approver first.",
  "sign in to this provider first": "Sign in to this provider first.",
  "Diese Preise für Kostenschätzungen verwenden":
    "Use these prices for cost estimates",
  "Modell-Metadaten ergänzen": "Add model metadata",
  "Metadaten ergänzen": "Add metadata",
  "Kosten unvollständig für {count} Anfragen":
    "Incomplete costs for {count} requests",
  "Cache gelesen (gemeldete Tokens)": "Cache read (reported tokens)",
  "Cache-Leseanteil nicht gemeldet": "Cache read share not reported",
  "Cache-Tokens geschrieben": "cache tokens written",
  "Tokenzahlen geschätzt oder unbekannt: {count} Anfragen":
    "Token counts estimated or unknown: {count} requests",
  "Cache-Schreibdaten fehlen für {count} Anfragen":
    "Cache write data missing for {count} requests",
  "Projekt-VM zurücksetzen": "Reset project VM",
  "Fernmaschine oder Pool": "Remote machine or pool",
  "Kurzchats konfigurieren": "Configure short chats",
  "Automatisch erfordert eine VM. Fehlen die Voraussetzungen, wird die Ausführung gestoppt.":
    "Automatic mode requires a VM. Execution stops if its prerequisites are unavailable.",
  Fernmaschine: "Remote machine",
  "Stop angefordert": "Stop requested",
  "Wähle genau eine Fernmaschine oder genau einen Pool.":
    "Choose exactly one remote machine or exactly one pool.",
  "Alle Projekt-VMs auf den verwendeten Fernmaschinen zurücksetzen? Installierte Pakete und Dateien innerhalb der VMs werden gelöscht. Projektdateien bleiben erhalten. Laufende Unterhaltungen und Jobs werden gestoppt. Schließe zuerst die Editoren und VM-Terminals.":
    "Reset all project VMs on the previously used remote machines? Installed packages and files inside those VMs will be deleted. Project files will be preserved. Zentrale stops active conversations and jobs. Close the editors and VM terminals first.",
  "Agent entfernen": "Remove agent",
  "Agentenbaum und zugehörigen Verlauf dauerhaft entfernen?":
    "Permanently remove this agent, its descendants and their histories?",
  "In diesem Agentenbaum laufen noch Aufgaben. Agenten und Jobs stoppen und den Verlauf dauerhaft entfernen?":
    "Work is still running. Stop this agent, its descendants and their jobs, then permanently remove their histories?",
  "Stoppen und entfernen": "Stop and remove",
  "stop the agent and its jobs before removing it":
    "Stop the agent and its jobs before removing it.",
  "SSH-Host": "SSH host",
  Repository: "Repository",
  Änderung: "Change",
  Inhalt: "Content",
  Erstellt: "Created",
  Geändert: "Modified",
  Gelöscht: "Deleted",
  Unverändert: "Unchanged",
  "Kein Text-Diff verfügbar.": "No text diff is available.",
  "Leere Datei.": "Empty file.",
  failed: "Failed",
  interrupted: "Interrupted",
  "Job beenden": "Stop job",
  "Diesen Job wirklich beenden?": "Stop this job?",
  "Aktion bestätigen": "Confirm action",
  "Menü öffnen": "Open menu",
  "Menü schließen": "Close menu",
  Auswählen: "Select an option",
  "z. B. Forschungsteam": "e.g. Research team",
  "Öffentlicher Schlüssel": "Public key",
  "Host-Schlüssel prüfen": "Review host key",
  "Git-Host-Schlüssel prüfen": "Review Git host key",
  "Git-Verbindung prüfen": "Check Git connection",
  "SSH-Zugriff": "SSH access",
  "SSH-Zugriff des Agenten": "Agent SSH access",
  "SSH-Befehl ausführen": "Run SSH command",
  "Git über SSH ausführen": "Run Git over SSH",
  "SSH-Hostschlüssel verwalten": "Manage SSH host keys",
  "Öffentlicher Schlüssel · ML-DSA-44 / Ed25519":
    "Public key · ML-DSA-44 / Ed25519",
  "Kompatibilitätsschlüssel · ECDSA P-521": "Compatibility key · ECDSA P-521",
  "Kompatibilitätsschlüssel erstellen": "Create compatibility key",
  "Hinterlege den öffentlichen Schlüssel in authorized_keys des Zielkontos.":
    "Add the public key to the destination account’s authorized_keys file.",
  "Repository-Verbindung vorbereitet.": "Repository connection prepared.",
  "Bisheriger Fingerprint": "Previous fingerprint",
  "Der Git-Host bietet einen anderen Schlüssel an. Vergleiche den Fingerprint mit einer vertrauenswürdigen Quelle, bevor du ihn bestätigst.":
    "The Git host offered a different key. Compare the fingerprint with a trusted source before confirming it.",
  "Diesem Host-Schlüssel wird noch nicht vertraut. Den Fingerprint vor dem Verbinden prüfen.":
    "This host key is not trusted yet. Check its fingerprint before connecting.",
  "Öffentlichen Schlüssel anzeigen": "Show public key",
  "Schlüssel vertrauen und erneut verbinden": "Trust key and reconnect",
  "Verbindung erfolgreich": "Connection successful",
  "Die SSH-Anmeldung auf {machine} funktioniert.":
    "SSH sign-in to {machine} works.",
  "Editor beenden": "Stop editor",
  "Webapp-Vorschau": "Web app preview",
  "Dev-Server-Port": "Dev server port",
  "Vorschau öffnen ↗": "Open preview ↗",
  "Starte den Dev-Server im VS-Code-Terminal und öffne seinen Port hier. Die Vorschau verwendet dieselbe HTTPS-Adresse wie Zentrale.":
    "Start the dev server in the VS Code terminal and open its port here. The preview uses the same HTTPS address as Zentrale.",
  "VS Code wird geladen …": "Loading VS Code …",
  "Editor wirklich beenden? Nicht gespeicherte Änderungen können verloren gehen.":
    "Stop the editor? Unsaved changes may be lost.",
  "remote editor disconnected; reconnect the editor":
    "The editor connection was interrupted. Reconnect the editor.",
  "editor session expired; reconnect the editor":
    "The editor session has expired. Reconnect the editor.",
  "editor disconnected; reconnect the editor":
    "The editor connection was interrupted. Reconnect the editor.",
  Schrittdetails: "Step details",
  Aktionsdetails: "Action details",
  "Aktionsdetails: {action}": "Action details: {action}",
  Befehl: "Command",
  Pfad: "Path",
  Datei: "File",
  Verzeichnis: "Directory",
  Pakete: "Packages",
  Maschine: "Machine",
  Modell: "Model",
  Quelle: "Source",
  "Projektdateien bleiben erhalten": "Project files preserved",
  Ausgewählt: "Selected",
  Adresse: "Address",
  Parameter: "Parameters",
  Ergebnis: "Result",
  Dateien: "Files",
  "Exit-Code": "Exit code",
  Zusammenfassung: "Summary",
  Antwort: "Answer",
  Aufgabe: "Task",
  "Python-Umgebung": "Python environment",
  Position: "Position",
  Vorschau: "Preview",
  Nutzeranweisungen: "User instructions",
  Wartet: "Waiting",
  Offen: "Open",
  Unteragent: "Subagent",
  Ja: "Yes",
  "Für diese Antwort sind keine lesbaren Details verfügbar.":
    "No readable details are available for this response.",
  Überlegungen: "Reasoning",
  "Befehl ausführen": "Run command",
  "Python ausführen": "Run Python",
  "Datei lesen": "Read file",
  "Anhang lesen": "Read attachment",
  "Anhang in der VM bereitstellen": "Restore attachment in VM",
  "Wissensbasis durchsuchen": "Search knowledge base",
  "Wissensdokument lesen": "Read reference document",
  "Projektdateien prüfen": "Inspect project files",
  "Prüfungen zusammen ausführen": "Run checks together",
  "Bild ansehen": "View image",
  "Bild erstellen": "Generate image",
  "Datei schreiben": "Write file",
  "Datei entfernen": "Remove file",
  "Dateien auflisten": "List files",
  "Pakete installieren": "Install packages",
  "MicroVM prüfen": "Inspect MicroVM",
  "MicroVM zurücksetzen": "Reset MicroVM",
  "Python-Umgebung erstellen": "Create Python environment",
  "Python-Umgebung entfernen": "Remove Python environment",
  "Container ausführen": "Run container",
  "Im Web suchen": "Search the web",
  "Webseite abrufen": "Fetch web page",
  "Als HTML exportieren": "Export as HTML",
  "HTML-Export fehlgeschlagen.": "HTML export failed.",
  Unterhaltungsaktionen: "Conversation actions",
  "Aktueller Stand": "Current status",
  "Kontextfenster fast voll": "Context window nearly full",
  "HTML-Export": "HTML export",
  "Nicht im Export enthalten": "Not included in this export",
  Unterhaltungszweige: "Conversation branches",
  "Vorheriger Zweig": "Previous branch",
  "Nächster Zweig": "Next branch",
  "Hier abzweigen": "Branch from here",
  "Nachricht bearbeiten": "Edit message",
  "Speichern und senden": "Save and send",
  "Dateifreigaben anzeigen": "Show file shares",
  "Freigabeordner anzeigen": "Show shared folder",
  "Dateifreigabe durchsuchen": "Search file share",
  "Datei aus Freigabe lesen": "Read shared file",
  "Originaldatei aus Freigabe herunterladen":
    "Download original from file share",
  "GitHub-Anfrage": "GitHub request",
  "GitHub-Repository lesen": "Read GitHub repository",
  "GitHub-Repository ändern": "Modify GitHub repository",
  "Hugging-Face-Verbindung prüfen": "Check Hugging Face connection",
  "Quelle klonen": "Clone source",
  "Git ausführen": "Run Git",
  "Maschinen auflisten": "List machines",
  "Maschineneigenschaften auflisten": "List machine properties",
  "Rückfrage beantworten": "Answer subagent question",
  "Maschine auswählen": "Select machine",
  "Rechenressourcen prüfen": "Inspect compute resources",
  "Projektspeicher prüfen": "Inspect project storage",
  "Speicherquota abfragen": "Check storage quota",
  "Verbrauch anzeigen": "Show usage",
  "Notiz speichern": "Save note",
  "Notizen auflisten": "List notes",
  "Notiz lesen": "Read note",
  "Notiz entfernen": "Remove note",
  "Kontext leeren": "Clear context",
  "Kontext verschieben": "Shift context",
  "Kontext verdichten": "Compact context",
  "Unteragent starten": "Start subagent",
  "Unteragent prüfen": "Inspect subagent",
  "Unteragenten auflisten": "List subagents",
  "Auf Unteragent warten": "Wait for subagent",
  "Unteragent beenden": "Close subagent",
  "Unteragent unterbrechen": "Interrupt subagent",
  "Unteragent fortsetzen": "Resume subagent",
  "Unteragenten koordinieren": "Coordinate subagents",
  "Hauptagent informieren": "Report to parent agent",
  "Aufgaben koordinieren": "Coordinate tasks",
  "Nutzeranweisungen lesen": "Read user instructions",
  "Verlauf lesen": "Read history",
  "Lesefreigaben prüfen": "Inspect read permissions",
  "Weitere Ausgabe lesen": "Read more output",
  "Rückfrage stellen": "Ask question",
  "Rückfragen auflisten": "List questions",
  "Rückfrage zurückziehen": "Withdraw question",
  "Job prüfen": "Inspect job",
  "Job-Ausgabe lesen": "Read job output",
  "Auf Job warten": "Wait for job",
  "Werkzeug ausführen": "Run tool",
  "Werkzeug · {name}": "Tool · {name}",
  "Auf Arbeitsumgebung warten": "Wait for workspace",
  "Datei zwischen Umgebungen kopieren": "Copy file between environments",
  "Verbleibenden Kontext prüfen": "Check remaining context",
  "Neuen Kontext starten": "Start new context",
  "Uhrzeit abfragen": "Get current time",
  Warten: "Wait",
  "Berechtigungen anfordern": "Request permissions",
  "Nutzer informieren": "Notify user",
  "MCP-Ressource lesen": "Read MCP resource",
  "MCP-Ressourcen auflisten": "List MCP resources",
  "MCP-Ressourcenvorlagen auflisten": "List MCP resource templates",
  "Verfügbare Plugins auflisten": "List available plugins",
  "Plugin-Installation anfordern": "Request plugin installation",
  "Skills auflisten": "List skills",
  "Skill lesen": "Read skill",
  "Skill-Installationen prüfen": "Inspect skill installations",
  "Erinnerungen auflisten": "List memories",
  "Erinnerung lesen": "Read memory",
  "Erinnerungen durchsuchen": "Search memories",
  "Notizen durchsuchen": "Search notes",
  "Notiz ergänzen": "Append to note",
  "Verlaufsabschnitte auflisten": "List history windows",
  "Verlaufseinträge auflisten": "List history entries",
  "Verlaufseintrag lesen": "Read history entry",
  "Verlauf durchsuchen": "Search history",
  Schreibgeschützt: "Read-only",
  Ziel: "Target",
  Zähler: "Counters",
  Ausgabe: "Output",
  Projekt: "Project",
  Container: "Containers",
  Eigenschaften: "Properties",
  "Projekte suchen": "Search projects",
  "Name oder Verzeichnis": "Name or directory",
  "Keine passenden Projekte": "No matching projects",
  "Host-Schlüssel hinzufügen": "Add host key",
  "Verwendet von {names}": "Used by {names}",
  "Host-Schlüssel werden beim ersten Verbindungsaufbau geprüft. Hier lassen sich vorhandene Vertrauensbeziehungen einsehen und entziehen.":
    "Host keys are checked when connecting for the first time. Review or revoke existing trust here.",
  "Vertrauenswürdiger Host": "Trusted host",
  "Den Schlüssel mit einer vertrauenswürdigen Quelle vergleichen, bevor du diesem Host vertraust.":
    "Compare this key with a trusted source before trusting the host.",
  "Keine passenden Modelle": "No matching models",
  Standardmodelle: "Default models",
  "Nicht gespeicherte Änderungen": "Unsaved changes",
  "Verbinde einen Zugang, entdecke seine Modelle und wähle die Modelle für deine Agenten.":
    "Connect an account, explore its models and choose models for your agents.",
  "Standardmodelle ändern": "Change default models",
  "Provider-Zugänge": "Provider accounts",
  "Modelle von {name}": "Models from {name}",
  "Zugang konfigurieren": "Configure access",
  "Diesen Provider verbinden, um verfügbare Modelle abzurufen.":
    "Connect this provider to discover its available models.",
  "Erweiterte Einstellungen": "Advanced settings",
  "ChatGPT-Konto": "ChatGPT account",
  "OpenRouter-Konto": "OpenRouter account",
  "Standardmodelle auswählen": "Choose default models",
  "Provider-Zugang": "Provider account",
  "SSH-Zugänge und Ausführungsumgebungen für deine Projekte.":
    "SSH connections and execution environments for your projects.",
  "USD / 1 Mio.": "USD / 1M",
  Preise: "Pricing",
  Aktualisieren: "Refresh",
  "Standard-Identität für Commits": "Default commit identity",
  "z. B. Entwicklungsteam": "e.g. Development team",
  "Commit-Name (optional)": "Commit name (optional)",
  "Commit-E-Mail (optional)": "Commit email (optional)",
  "VS Code öffnet sich in einem eigenen Tab. Die Zentrale stellt die Oberfläche bereit. Terminal und Extensions verwenden die Umgebung des gewählten Agenten, einschließlich seiner Fedora-MicroVM.":
    "VS Code opens in its own tab. Zentrale hosts the interface. Terminals and extensions use the selected agent's environment, including its Fedora MicroVM.",
  "Neue Unterhaltung": "New conversation",
  Unterhaltungsverlauf: "History",
  Angeheftet: "Pinned",
  Anheften: "Pin",
  Loslösen: "Unpin",
  "Nachricht senden": "Send message",
  "Alle Projekte": "All projects",
  "Projekte und Unterhaltungen": "Projects and conversations",
  Bereiche: "Sections",
  Projektliste: "Project list",
  Unterhaltungen: "Conversations",
  "Unterhaltungen in {name}": "Conversations in {name}",
  "Noch keine Unterhaltungen": "No conversations yet",
  Aufschlüsselung: "Breakdown",
  Summe: "Total",
  Legende: "Legend",
  "Projekte filtern": "Filter projects",
  "Projekt zum Umsortieren ziehen": "Drag to reorder project",
  Verwaltung: "Administration",
  Konto: "Account",
  Konten: "Accounts",
  Verbindungen: "Connections",
  Modelle: "Models",
  "Freigaben und Richtlinien": "Sharing and policies",
  "Persönliche Einstellungen": "Personal settings",
  "Admin-Einstellungen": "Admin settings",
  "Nur für Administratoren verfügbar.": "Only available to administrators.",
  "Persönliche Modellstandards": "Personal model defaults",
  "Modellfreigaben und Standards": "Model presets and defaults",
  "Modell freigeben": "Release model",
  Standardmodell: "Default model",
  "Keine Modelle freigegeben.": "No models are enabled.",
  "Bisherige Standards gelten, bis du die Freigaben speicherst.":
    "Existing defaults remain in use until you save model presets.",
  "Globaler Standard": "Global default",
  "Nicht festgelegt": "Not set",
  Maschinenfreigaben: "Machine access",
  "Beide Felder leer lassen, um die persönliche Commit-Identität des Projektbesitzers zu verwenden.":
    "Leave both fields empty to use the project owner's commit identity.",
  "Persönliche Identität: {name} <{email}>.":
    "Personal identity: {name} <{email}>.",
  "Provider und Modelle": "Providers and models",
  "Darstellung und Sprache": "Appearance and language",
  "Seitenleiste öffnen": "Open sidebar",
  "Seitenleiste schließen": "Close sidebar",
  "Unterhaltung starten": "Start conversation",
  "GitHub-Link (optional)": "GitHub link (optional)",
  "Öffentliches Issue oder Pull Request als Kontext, nicht als Freigabe.":
    "Public issue or pull request for context, not approval.",
  "GitHub-Quelle": "GitHub source",
  "Externer Kontext · keine Freigabe": "External context · not approval",
  "In welchem Projekt möchtest du arbeiten?":
    "Which project would you like to work in?",
  "Lege zuerst ein Projekt mit einer Arbeitsmaschine an.":
    "First create a project with a work machine.",
  "Unterhaltung umbenennen": "Rename conversation",
  Umbenennen: "Rename",
  Projekteinstellungen: "Project settings",
  "Woran möchtest du arbeiten?": "What would you like to work on?",
  "Beschreibe dein Ziel. Der Agent kümmert sich um die nächsten Schritte.":
    "Describe your goal. The agent will take care of the next steps.",
  Ausführungsumgebung: "Execution environment",
  "Wähle ein Projekt und setze eine Unterhaltung fort.":
    "Choose a project and continue a conversation.",
  "Einstellungen öffnen": "Open settings",
  Seitenleiste: "Sidebar",
  "Diagnosedetails im Verlauf": "Show diagnostics in activity logs",
  "Noch keine Aktionen geprüft.": "No actions reviewed yet.",
  "{count} Prüfungen im angezeigten Verlauf":
    "{count} reviews in the displayed history",
  Freigabeprüfungen: "Approval reviews",
  "Anfrage aus älterem Verlauf": "Request from earlier history",
  "Wird geprüft": "Under review",
  "Keine Freigabe erfasst": "No approval recorded",
  "Wiederholtes Lesen erlaubt": "Repeated reads allowed",
  "Anfrage ansehen": "View request",
  Prüfschritte: "Review steps",
  "Keine gültige Prüfentscheidung erhalten.":
    "No valid review decision received.",
  "Eigene Schlüssel erlauben den Zugriff auf Maschinen und Repositories. Jeder Schlüssel hat einen eigenen Zweck.":
    "Keys allow access to machines and repositories. Each key has a dedicated purpose.",
  "Maschinenschlüssel gehören in ~/.ssh/authorized_keys. Repo-Schlüssel werden automatisch als Deploy-Keys hinterlegt. Private Schlüssel bleiben in der Zentrale.":
    "Machine keys belong in ~/.ssh/authorized_keys. Repository keys are registered automatically as deploy keys. Private keys stay in Zentrale.",
  "ECDSA für ältere Server": "ECDSA for older servers",
  "Der Standardschlüssel verwendet ML-DSA-44 + Ed25519 und benötigt OpenSSH 10.6 oder einen kompatiblen SSH-Server.":
    "The default key uses ML-DSA-44 + Ed25519 and requires OpenSSH 10.6 or a compatible SSH server.",
  "Terminal in der VM öffnen": "Open terminal in VM",
  "Terminal wird geladen …": "Loading terminal …",
  "Terminal konnte nicht geladen werden.": "Could not load the terminal.",
  "Seite neu laden": "Reload page",
  "Ein Teil der Anwendung konnte nicht geladen werden.":
    "Part of the app could not be loaded.",
  "VM-Terminal": "VM terminal",
  "Verbindung fehlgeschlagen": "Connection failed",
  "Terminal-Ein- und Ausgabe": "Terminal input and output",
  "Terminal-Eingabe": "Terminal input",
  "Terminal-Verbindung wird vorbereitet …": "Preparing terminal connection …",
  "Arbeitsumgebung wird ausgewählt …": "Selecting workspace environment …",
  "SSH-Verbindung wird hergestellt …": "Establishing SSH connection …",
  "Arbeitsumgebung wird geprüft …": "Checking workspace environment …",
  "Arbeitsumgebung wird vorbereitet …": "Preparing workspace environment …",
  "VM wird gestartet …": "Starting VM …",
  "VM startet erneut mit weniger CPUs …": "Retrying VM boot with fewer CPUs …",
  "RAM wird zugeteilt …": "Allocating RAM …",
  "Fedora wird eingebunden …": "Mounting Fedora …",
  "Fedora-Pakete werden installiert …": "Installing Fedora packages …",
  "VM-Werkzeuge werden eingerichtet …": "Setting up VM tools …",
  "Projektdateien und Zugänge werden vorbereitet …":
    "Preparing project files and credentials …",
  "Warte auf die Arbeitsumgebung …": "Waiting for workspace environment …",
  "Terminal-Aufruf wird vorbereitet …": "Preparing terminal invocation …",
  "Terminal-Verbindung wird aufgebaut …": "Opening terminal connection …",
  "Terminal-Verbindung beendet": "Terminal connection closed",
  "Terminal-Verbindung fehlgeschlagen.": "Terminal connection failed.",
  "Terminal-Verbindung wurde unerwartet unterbrochen.":
    "The terminal connection was interrupted unexpectedly.",
  "Terminal-Verbindung antwortet nicht mehr. Bitte Netzwerk und Server prüfen.":
    "The terminal connection is no longer responding. Please check the network and server.",
  "Erneut verbinden startet eine neue Shell. Eingaben werden nicht wiederholt.":
    "Reconnecting starts a new shell. Input will not be replayed.",
  "Rückfrage des Subagenten": "Question from subagent",
  "Unabhängige Arbeit läuft weiter. Du kannst später antworten.":
    "Independent work continues. You can answer later.",
  "Für die nächsten Schritte ist eine Antwort erforderlich.":
    "An answer is required for the next steps.",
  "Eine notwendige Antwort steht noch aus …": "Waiting for a required answer …",
  "Antwort des Hauptagenten": "Answer from main agent",
  "Deine Antwort": "Your answer",
  "Rückfrage verworfen": "Question dismissed",
  "Technische Details": "Technical details",
  Einträge: "Entries",
  "Terminal-Anmeldung abgelaufen. Bitte neu anmelden.":
    "Terminal login expired. Please sign in again.",
  "Terminal-Origin abgelehnt. Hinter einem HTTPS-Reverse-Proxy muss die öffentliche Origin mit -origin konfiguriert sein. Prüfe auch -secure-cookie.":
    "Terminal origin rejected. Behind an HTTPS reverse proxy, configure the public origin with -origin. Also check -secure-cookie.",
  "Terminal-Endpunkt nicht gefunden. Prüfe die Weiterleitung von /terminal/ im Reverse-Proxy und die Backend-Version.":
    "Terminal endpoint not found. Check /terminal/ routing in the reverse proxy and the backend version.",
  "Terminal-Server nicht verfügbar. Bitte Server-Logs und Reverse-Proxy prüfen.":
    "Terminal server unavailable. Check server logs and the reverse proxy.",
  "Terminal-Endpunkt erreichbar, aber WebSocket-Verbindung fehlgeschlagen. Prüfe WebSocket-Upgrades für /terminal/ im Reverse-Proxy.":
    "Terminal endpoint reachable, but the WebSocket connection failed. Check WebSocket upgrades for /terminal/ in the reverse proxy.",
  "Terminal-Endpunkt nicht erreichbar. Prüfe Netzwerk und Reverse-Proxy.":
    "Terminal endpoint unreachable. Check the network and reverse proxy.",
  "Terminal konnte nicht initialisiert werden.":
    "Could not initialize terminal.",
  "Ungültige Antwort der Terminal-Verbindung.":
    "Invalid terminal connection response.",
  "Zu viele ausstehende Terminal-Eingaben. Verbindung beendet.":
    "Too much pending terminal input. Connection closed.",
};

export const germanErrors: Record<string, string> = {
  "enter an SSH destination as user@host or user@host:port":
    "Gib ein SSH-Ziel als nutzer@host oder nutzer@host:port ein.",
  "agent SSH access unavailable":
    "Der SSH-Zugriff des Agenten ist gerade nicht verfügbar.",
  "Enter an HTTPS URL for a GitHub issue or pull request":
    "Eine HTTPS-URL zu einem GitHub-Issue oder Pull Request eingeben.",
  "Could not reach GitHub to load the task source":
    "GitHub war nicht erreichbar. Erneut versuchen oder den Link entfernen.",
  "GitHub issue or pull request not found; only public sources are supported":
    "GitHub-Issue oder Pull Request nicht gefunden. Nur öffentliche Quellen werden unterstützt.",
  "GitHub could not load the task source; try again or remove the link":
    "GitHub konnte die Quelle nicht laden. Erneut versuchen oder den Link entfernen.",
  "Could not read the GitHub task source":
    "Die GitHub-Quelle konnte nicht gelesen werden.",
  "close project editors and terminals before starting this operation":
    "Schließe die Editoren und Terminals des Projekts, bevor du den Vorgang startest.",
  "a project operation is in progress":
    "In diesem Projekt läuft bereits ein Vorgang.",
  "project work is still stopping; retry the operation":
    "Die Projektarbeit wird noch gestoppt. Wiederhole den Vorgang danach.",
  "the project operation was interrupted by a service restart; retry the operation":
    "Ein Serverneustart hat den Projektvorgang unterbrochen. Der Vorgang kann erneut gestartet werden.",
  "project is shared read-only":
    "Dieses Projekt ist schreibgeschützt freigegeben.",
  "Modal deployment runtime is missing from this Zentrale installation":
    "Dieser Zentrale-Installation fehlt die Modal-Laufzeit.",
  "could not install the bundled Modal SDK; this Zentrale server needs Python with venv and access to PyPI":
    "Das Modal SDK konnte nicht installiert werden. Der Zentrale-Server benötigt Python mit venv und Zugriff auf PyPI.",
  "Modal refused the deployment; check that the API token has deployment access":
    "Modal hat das Deployment abgelehnt. Prüfe, ob das API-Token Deployments erstellen darf.",
  "Modal deployment failed; check the build in the Modal dashboard and retry":
    "Das Modal-Deployment ist fehlgeschlagen. Prüfe den Build im Modal-Dashboard und versuche es erneut.",
  "could not determine the Modal environment; check the API token and workspace access":
    "Die Modal-Umgebung konnte nicht ermittelt werden. Prüfe API-Token und Workspace-Zugang.",
  "the managed MicroVM is slow to respond; existing jobs are still attached. Retry this operation when the guest responds":
    "Die MicroVM antwortet verzögert. Laufende Jobs bleiben verbunden. Versuche die Aktion erneut, sobald die VM antwortet.",
  "Modal provider URL must be a Modal HTTPS Web Function endpoint (.modal.run)":
    "Gib die HTTPS-Adresse einer Modal Web Function mit der Endung .modal.run ein.",
  "could not find the deployed Modal Function; check the API token, environment and names":
    "Die bereitgestellte Modal-Funktion wurde nicht gefunden. Prüfe API-Token, Umgebung, App und Funktionsname.",
  "Writing checkout data": "Git schreibt Daten für den Checkout",
  "Checking out selected directories":
    "Ausgewählte Verzeichnisse werden ausgecheckt",
  "checkout paths must be repository-relative directory names":
    "Checkout-Verzeichnisse müssen relative Pfade im Repository sein.",
  "Connecting to repository": "Verbindung zum Git-Server wird hergestellt",
  "Waiting for checkout": "Wartet auf einen laufenden Checkout",
  "Enumerating objects": "Objekte werden ermittelt",
  "Git stopped reporting progress while preparing the repository":
    "Git meldet seit 15 Minuten keinen Fortschritt beim Vorbereiten des Repositorys.",
  "Counting objects": "Objekte werden gezählt",
  "Compressing objects": "Objekte werden komprimiert",
  "Receiving objects": "Objekte werden empfangen",
  "Resolving deltas": "Deltas werden aufgelöst",
  "Updating files": "Dateien werden aktualisiert",
  "Checking out files": "Dateien werden ausgecheckt",
  "pool SSH keys are managed automatically; remove key_id from the YAML":
    "Der Pool-Schlüssel wird automatisch verwaltet. Schlüssel-IDs aus der YAML-Konfiguration entfernen.",
  "pool SSH keys are managed automatically":
    "Pool-Schlüssel werden automatisch verwaltet.",
  "pool SSH key is assigned to another purpose":
    "Der gespeicherte Pool-Schlüssel ist einem anderen Zweck zugeordnet.",
  "pool id cannot be changed while editing":
    "Die ID eines bestehenden Pools kann beim Bearbeiten nicht geändert werden.",
  "pool no longer exists": "Der Pool existiert nicht mehr.",
  "Paused by the user": "Vom Nutzer pausiert",
  "Cancelled by the user": "Vom Nutzer verworfen",
  "an unfinished goal already exists; continue it or ask the user to change it":
    "Es gibt bereits ein offenes Ziel. Dieses fortsetzen oder vom Nutzer ändern lassen.",
  "auto-approver returned an invalid goal audit":
    "Der Auto-Approver hat keinen gültigen Zielprüfentscheid geliefert. Das Ziel bleibt offen.",
  "goal audit did not provide completion or pause evidence":
    "Der Auto-Approver hat keine Belege für den Abschluss oder die angeforderte Pause geliefert.",
  "goal audit did not provide blocker evidence":
    "Der Auto-Approver hat keine ausreichenden Blockadebelege geliefert.",
  "goal audit did not identify remaining work":
    "Der Auto-Approver hat die noch offene Arbeit nicht benannt.",
  "goal changed; reload before cancelling it":
    "Das Ziel hat sich geändert. Vor dem Verwerfen neu laden.",
  "pause the agent before cancelling its goal":
    "Den Agenten vor dem Verwerfen seines Ziels pausieren.",
  "a completed goal cannot be cancelled":
    "Ein bereits erreichtes Ziel kann nicht verworfen werden.",
  "Server did not confirm the message receipt":
    "Der Server hat die Übernahme der Nachricht nicht bestätigt.",
  "message queue is full (100 pending messages)":
    "Die Warteschlange ist voll (100 wartende Nachrichten).",
  "provider stream ended before completion":
    "Die Modellverbindung wurde vor dem Antwortende unterbrochen. Erneut versuchen.",
  "provider did not complete the response; retry the request":
    "Das Modell konnte seine Antwort nicht abschließen. Erneut versuchen.",
  "send a new message clarifying the goal and authorized scope before resuming":
    "Präzisiere in einer neuen Nachricht das Ziel und den zulässigen Umfang, bevor du weiterarbeitest.",
  "invalid provider stream event":
    "Der Anbieter hat einen ungültigen Antwortabschnitt gesendet. Erneut versuchen.",
  "invalid completed provider response":
    "Der Anbieter hat keinen gültigen Antwortabschluss gesendet. Erneut versuchen.",
  "provider streamed invalid tool arguments":
    "Der Anbieter hat eine ungültige Werkzeuganfrage gesendet. Erneut versuchen.",
  "provider streamed a missing content block":
    "In der Modellantwort fehlt ein Abschnitt. Erneut versuchen.",
  "workspace root must be an absolute directory other than / or a directory below ~/":
    "Ein absolutes Verzeichnis außer / oder ein Verzeichnis unter ~/ angeben.",
  "workspace root contains invalid characters":
    "Das Projektverzeichnis enthält ungültige Zeichen.",
  "microvm_command must be an absolute path when supplied":
    "Für einen eigenen MicroVM-Runner einen absoluten Pfad angeben oder das Feld leer lassen.",
  "invalid password": "Falsches Passwort. Erneut versuchen.",
  "password must contain 10–1024 bytes":
    "Ein Passwort mit 10–1024 Bytes verwenden.",
  "authentication required": "Erneut anmelden, um fortzufahren.",
  "setup is already complete":
    "Das Passwort wurde bereits festgelegt. Bitte anmelden.",
  "too many login attempts; retry in one minute":
    "Zu viele Versuche. In einer Minute erneut versuchen.",
  "remote provider URL requires HTTPS":
    "Für entfernte Provider eine HTTPS-Adresse verwenden.",
  "select a remote machine or pool":
    "Eine Fernmaschine oder einen Pool auswählen.",
  "resource is still referenced":
    "Dieses Element wird noch verwendet. Zuerst die Zuweisungen entfernen.",
  "SSH key is still referenced":
    "Dieser SSH-Schlüssel wird noch verwendet. Zuerst die Zuweisungen entfernen.",
  "project is still referenced":
    "Dieses Projekt hat noch Agenten oder Quellen.",
  "stop the project agents and their jobs before removing it":
    "Vor dem Löschen die Agenten dieses Projekts und ihre Jobs stoppen.",
  "provider is still referenced":
    "Agenten verwenden diesen Provider noch. Zuerst einen anderen Provider zuweisen.",
  "model is required": "Eine Modell-ID eingeben.",
  "machine requires id, name, host, user and SSH key":
    "Name, Host, Benutzer und SSH-Schlüssel angeben.",
  "workspace must be an absolute directory other than /":
    "Ein absolutes Projektverzeichnis außer / angeben.",
  "configure global main and approver model defaults first":
    "Zuerst globale Defaults für Hauptmodell und Approver festlegen.",
  "select a provider and one of its discovered models":
    "Einen Provider und eines seiner abgerufenen Modelle auswählen.",
  "sign in to this provider first": "Zuerst bei diesem Provider anmelden.",
  "stop the agent and its jobs before removing it":
    "Es laufen Aufgaben. Öffne den Entfernen-Dialog erneut, um sie zu stoppen.",
  "the agent is still stopping; retry removing it":
    "Der Agent wird noch gestoppt. Versuche das Entfernen erneut.",
  "this agent is being removed": "Dieser Agent wird gerade entfernt.",
  failed: "Fehlgeschlagen",
  interrupted: "Unterbrochen",
  "remote editor disconnected; reconnect the editor":
    "Die Editor-Verbindung wurde unterbrochen. Den Editor erneut verbinden.",
  "editor session expired; reconnect the editor":
    "Die Editor-Sitzung ist abgelaufen. Den Editor erneut verbinden.",
  "editor disconnected; reconnect the editor":
    "Die Editor-Verbindung wurde unterbrochen. Den Editor erneut verbinden.",
  "editor is still starting": "Der Editor wird noch gestartet.",
  "commit name must contain 1–200 characters without line breaks or angle brackets":
    "Einen Commit-Namen mit 1–200 Zeichen eingeben. Zeilenumbrüche und spitze Klammern sind nicht erlaubt.",
  "commit email must be a valid email address":
    "Eine gültige E-Mail-Adresse für Commits eingeben.",
  "select a working agent from this project for VS Code":
    "Einen Arbeitsagenten aus diesem Projekt für VS Code auswählen.",
  "managed MicroVM did not expose its editor tunnel":
    "Die MicroVM hat keinen Editor-Tunnel bereitgestellt. VS Code erneut verbinden.",
  "VS Code inside a MicroVM requires the managed Fedora runner; this custom runner does not expose an editor tunnel":
    "Der eigene MicroVM-Runner stellt keinen Editor-Tunnel bereit. Für VS Code den integrierten Fedora-Runner verwenden.",
  "conversation name must contain 1–200 characters without line breaks":
    "Einen Namen mit 1–200 Zeichen ohne Zeilenumbrüche eingeben.",
  "stop the agent before renaming the conversation":
    "Den Agenten vor dem Umbenennen der Unterhaltung stoppen.",
  "OAuth client ID is required": "Die Client-ID der OAuth-App eingeben.",
  "configure the OAuth app client ID first":
    "Zuerst die Client-ID der OAuth-App hinterlegen.",
  "connect the Git account first": "Zuerst das Git-Konto verbinden.",
  "Git account session expired; reconnect":
    "Die Git-Anmeldung ist abgelaufen. Das Konto erneut verbinden.",
  "Git account session could not be refreshed; reconnect":
    "Die Git-Anmeldung konnte nicht erneuert werden. Das Konto erneut verbinden.",
  "Git login expired; start again":
    "Die Anmeldung ist abgelaufen. Erneut starten.",
  "Git login is no longer current; start again":
    "Diese Anmeldung wurde ersetzt. Erneut starten.",
  "repository requires permission to manage deploy keys":
    "Für dieses Repository wird die Berechtigung zur Verwaltung von Deploy-Keys benötigt.",
  "SSH key is assigned to another purpose":
    "Dieser SSH-Schlüssel ist einem anderen Zweck zugewiesen.",
  "SSH key is already used for another purpose":
    "Dieser SSH-Schlüssel wird bereits für einen anderen Zweck verwendet.",
  "SSH key cannot have two purposes":
    "Pro Maschine oder Repository einen eigenen SSH-Schlüssel verwenden.",
  "SSH key is still used by a project or machine":
    "Der Schlüssel wird noch in einem Projekt oder einer Maschine verwendet. Zuerst diese Verwendungen entfernen.",
  "reconnect the original Git service before revoking this key":
    "Zum Widerrufen des Schlüssels zuerst die ursprüngliche Git-Instanz verbinden.",
  "reconnect the original Git service before updating repository authorization":
    "Zum Aktualisieren der Repository-Berechtigung zuerst die ursprüngliche Git-Instanz verbinden.",
  "GitHub workflow permission was not granted; sign in again and approve workflow access":
    "GitHub hat den Zugriff auf Workflows nicht freigegeben. Erneut anmelden und den Workflow-Zugriff bestätigen.",
  "select an owner or organization":
    "Ein Konto oder eine Organisation auswählen.",
  "selected repository owner is not available to this account":
    "Das gewählte Konto oder die Organisation ist für diese Anmeldung nicht verfügbar.",
  "repository name must contain 1–100 letters, digits, dots, underscores or hyphens":
    "Der Repo-Name darf 1–100 Buchstaben, Ziffern, Punkte, Unterstriche oder Bindestriche enthalten.",
  "Git service requires an HTTPS origin":
    "Die HTTPS-Adresse der Git-Instanz ohne zusätzlichen Pfad eingeben.",
  "Git login failed: access_denied":
    "Die Anmeldung wurde abgelehnt. Erneut anmelden und den Zugriff bestätigen.",
  "Git login failed: expired_token":
    "Der Anmeldecode ist abgelaufen. Die Anmeldung erneut starten.",
  "Git login failed: incorrect_client_credentials":
    "Die Client-ID der OAuth-App prüfen und die Anmeldung erneut starten.",
  "Git login failed: unsupported_grant_type":
    "Diese Git-Instanz unterstützt den Device-Flow nicht. Die GitLab-Version und OAuth-Konfiguration prüfen.",
  "Git login failed: device_flow_disabled":
    "Den Device-Flow in der GitHub-OAuth-App aktivieren und die Anmeldung erneut starten.",
  "provider did not confirm a writable deploy key; retry the repository connection":
    "Der Anbieter hat den Schreibzugriff des Deploy-Keys nicht bestätigt. Die Repo-Verbindung erneut speichern.",
};
