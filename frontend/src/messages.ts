// German source labels are stable translation keys. Keep technical identifiers,
// user content and provider model names outside this dictionary.
export const english: Record<string, string> = {
  "Tunnel aktiv": "Tunnel active",
  "Verkehr gesperrt. Bitte Tunnel erneut aktivieren oder VPN deaktivieren.":
    "Traffic blocked. Reactivate the tunnel or disable the VPN.",
  "VPN aus · direkte Verbindung": "VPN off · direct connection",
  "Extern eingebundenes VPN-Profil aktiv. Entferne den Profil-Mount für die Verwaltung in der Zentrale.":
    "A mounted VPN profile is active. Remove the profile mount to manage it in Zentrale.",
  "Die VPN-Steuerung ist nicht verfügbar.": "VPN controls are unavailable.",
  "Ungültiges WireGuard-Profil. Prüfe Schlüssel, Adressen, DNS und Endpunkt.":
    "Invalid WireGuard profile. Check keys, addresses, DNS and endpoint.",
  "Der VPN-Server hat nicht rechtzeitig geantwortet. Prüfe Endpunkt und Schlüssel.":
    "The VPN server did not respond in time. Check the endpoint and keys.",
  "Netzwerkkonfiguration fehlgeschlagen. Prüfe WireGuard, nftables und Container-Rechte.":
    "Network configuration failed. Check WireGuard, nftables and container permissions.",
  "Das Profil darf höchstens 16 KiB groß sein.":
    "The profile must be 16 KiB or smaller.",
  "Handshake erfolgreich": "Handshake successful",
  "WireGuard wird geprüft …": "Checking WireGuard …",
  "Nach der Aktivierung müssen auch OIDC und SSH über das VPN erreichbar sein. Bei einem Ausfall sperrt die Zentrale den ausgehenden Verkehr.":
    "Once enabled, OIDC and SSH must also be reachable through the VPN. Zentrale blocks outbound traffic if the tunnel fails.",
  "Ausgehendes VPN": "Outgoing VPN",
  "Gilt für die gesamte Zentrale und lokale Kurzchat-VMs. Entfernte VMs nutzen ihr eigenes Netzwerk. Direkte Verbindungen für einzelne Freigaben lassen sich unter Freigaben und Richtlinien erlauben.":
    "Covers all of Zentrale and local short-chat VMs. Remote VMs use their own network. Allow direct connections for individual shares under Shares and policies.",
  "Status aktualisieren": "Refresh status",
  Endpunkt: "Endpoint",
  Tunneladressen: "Tunnel addresses",
  "Letzter Handshake": "Last handshake",
  "Noch kein Handshake": "No handshake yet",
  "VPN aktivieren": "Enable VPN",
  "Profil wechseln": "Replace profile",
  "Profil importieren": "Import profile",
  "Verbindung testen": "Test connection",
  "VPN deaktivieren": "Disable VPN",
  "Profil löschen": "Delete profile",
  "WireGuard-Profil importieren": "Import WireGuard profile",
  "Wähle eine .conf-Datei oder füge den Profiltext ein. Erforderlich sind ein Peer mit numerischem Endpunkt, DNS und eine Standardroute. Die Zentrale speichert das Profil verschlüsselt.":
    "Choose a .conf file or paste the profile. Include one peer with a numeric endpoint, DNS and a default route. Zentrale encrypts the stored profile.",
  "WireGuard-Datei": "WireGuard file",
  "Profiltext einfügen": "Paste profile text",
  "Profil eingelesen · Schlüssel verborgen": "Profile loaded · keys hidden",
  "Nur speichern": "Save only",
  "VPN wechseln": "Switch VPN",
  "Die Zentrale und lokale VMs verbinden sich danach direkt. Der Schutz bei Tunnelausfall endet sofort.":
    "Zentrale and local VMs will connect directly. The kill switch will turn off immediately.",
  "Das gespeicherte WireGuard-Profil einschließlich der Schlüssel wird gelöscht.":
    "The stored WireGuard profile and its keys will be deleted.",
  "Privater Kurzchat": "Private short chat",
  "Private Chats konfigurieren": "Configure private chats",
  "Privates Standardmodell": "Default private model",
  "Privater Suchanbieter": "Private search provider",
  "Jetzt löschen": "Delete now",
  "Datei anhängen": "Attach file",
  "Private Nachricht": "Private message",
  Suche: "Search",
  Deaktivieren: "Disable",
  "Für private Chats muss die Administration zuerst ein Standardmodell auswählen.":
    "An administrator must select a default model for private chats first.",
  "Der private Chat ist derzeit nicht verfügbar.":
    "Private chat is currently unavailable.",
  "Maximal 64.000 Byte Text und 25 MiB pro Datei.":
    "Maximum 64,000 bytes of text and 25 MiB per file.",
  "Die Nachricht konnte nicht gesendet werden.": "Could not send this message.",
  "Code läuft in einer eigenen temporären lokalen VM.":
    "Code runs in a dedicated temporary local VM.",
  "Antwort abgebrochen oder nicht verfügbar.":
    "Response cancelled or unavailable.",
  "Diese Freigabe direkt ohne VPN erreichen (inklusive DNS)":
    "Connect to this share directly without the VPN (including DNS)",
  "Verlauf nur im RAM. Beim Schließen, bei Verbindungsverlust oder nach 30 Minuten ohne Aktivität wird alles verworfen. Modell- und Suchanbieter können übermittelte Daten verarbeiten.":
    "History stays in RAM. Closing the chat, losing the connection or 30 minutes of inactivity discards the session. Model and search providers may process the data you send.",
  "Dieses Modell wird für private Chats aller Benutzer freigegeben. Ohne Auswahl bleiben private Chats deaktiviert. Es gibt keinen automatischen Anbieterwechsel.":
    "This model is available for private chats for all users. Private chats stay disabled until a model is selected. Providers never switch automatically.",
  "Websuche und Seitenabruf": "Web search and page retrieval",
  "Websuche konfigurieren": "Configure web search",
  Suchanbieter: "Search provider",
  "Gilt für Kurzchats und Projektagenten ab der nächsten Nachricht. Ein fest gewählter Dienst ersetzt die Websuche des Modells. Bei Fehlern findet kein Anbieterwechsel statt.":
    "Applies to short chats and project agents from the next message. Selecting a service replaces the model’s web search. Errors never switch providers.",
  "Nutzt die Websuche des Modellanbieters, falls verfügbar. Andernfalls sucht die Zentrale mit den eingerichteten Suchdiensten und ruft Webseiten direkt ab.":
    "Use the model provider’s web search when available. Otherwise, Zentrale uses the configured search services and retrieves pages directly.",
  "Parallel verarbeitet Suchanfragen und Seitenabrufe am EU-Endpunkt ohne Speicherung der Inhalte (ZDR). Beim Abruf können URLs die EU verlassen.":
    "Parallel processes searches and page requests at its EU endpoint with zero data retention (ZDR). Page URLs may leave the EU during retrieval.",
  "Verschlüsselt bis zur geprüften TEE. Exa erhält gefilterte Suchbegriffe, Context.dev die vollständigen URLs. Der Filter für persönliche Daten gilt nur für Suchbegriffe.":
    "Encrypted to the verified TEE. Exa receives filtered search terms and Context.dev receives full URLs. Only search terms are screened for personal data.",
  "Parallel-API-Schlüssel": "Parallel API key",
  "Tinfoil-API-Schlüssel": "Tinfoil API key",
  "Gespeicherten Parallel-Schlüssel löschen": "Delete stored Parallel key",
  "Gespeicherten Tinfoil-Schlüssel löschen": "Delete stored Tinfoil key",
  "Kurzchats per E-Mail": "Short chats by email",
  Deaktiviert: "Disabled",
  "E-Mails von zugelassenen Absendern starten einen privaten Kurzchat. Die Antwort und bereitgestellte Dateien gehen an die Absenderadresse.":
    "Email from allowed senders starts a private short chat. The reply and delivered files go to the sender's address.",
  "Mailbox konfigurieren": "Configure mailbox",
  "E-Mail-Kurzchats aktivieren": "Enable short chats by email",
  Abrufprotokoll: "Incoming mail protocol",
  "JMAP-Sitzungs-URL": "JMAP session URL",
  Posteingangsserver: "Incoming mail server",
  "Mailbox-Benutzername": "Mailbox username",
  "Für ein JMAP-Bearer-Token leer lassen.":
    "Leave blank to use a JMAP bearer token.",
  "Mailbox-Passwort oder Token": "Mailbox password or token",
  "Mailbox-Passwort": "Mailbox password",
  "Leer lassen, um den gespeicherten Wert zu behalten.":
    "Leave blank to keep the saved value.",
  "Mailbox-Ordner": "Mailbox folder",
  "Leer lassen, um den Posteingang zu verwenden.":
    "Leave blank to use the inbox.",
  "Vertrauenswürdige Authentifizierungsdienst-ID":
    "Trusted authentication service ID",
  "Der Eingangsserver muss SPF und DKIM prüfen, von außen eingeschleuste Prüfergebnisse mit seiner ID entfernen und eigene Authentication-Results setzen.":
    "The incoming server must verify SPF and DKIM, remove externally supplied results bearing its ID and add its own Authentication-Results.",
  "Erlaubte Absenderdomänen": "Allowed sender domains",
  "Eine exakte Domäne pro Zeile. Der Mailanbieter muss absichern, wer die einzelnen Absenderadressen verwenden darf.":
    "Enter one exact domain per line. The mail provider must enforce which users can send from each address.",
  "Nur ausdrücklich zugeordnete Adressen zulassen":
    "Only allow explicitly mapped addresses",
  "Standardmäßig entspricht der Teil vor dem @ dem Zentrale-Benutzernamen.":
    "By default, the part before @ is used as the Zentrale username.",
  "Absenderadressen zuordnen": "Map sender addresses",
  "Eine Zuordnung pro Zeile im Format Adresse = Benutzername.":
    "Enter one mapping per line as address = username.",
  "SMTP-Server für Antworten": "SMTP server for replies",
  "SMTP-Verschlüsselung": "SMTP encryption",
  "SMTP-Benutzername": "SMTP username",
  "SMTP-Passwort": "SMTP password",
  "Adresse für den Antwortversand": "Reply sender address",
  "Erinnerungen für Kurzchats": "Short chat memories",
  "Kurzchats können sich dauerhaft gemeinte Präferenzen merken und Lernvorschläge machen. Gespeicherte Erinnerungen werden bei aktiver Funktion an das gewählte Chatmodell gesendet.":
    "Short chats can remember lasting preferences and suggest lessons. When enabled, saved memories are sent to the model you choose for the chat.",
  "Erinnerungen verwenden": "Use memories",
  "Erinnerung hinzufügen": "Add memory",
  "Erinnerung bearbeiten": "Edit memory",
  "Erinnerung löschen": "Delete memory",
  "Noch keine Erinnerungen.": "No memories yet.",
  "Kurzchat-Erinnerung speichern": "Save short chat memory",
  Erinnerung: "Memory",
  Lernvorschlag: "Suggested lesson",
  Übernehmen: "Accept",
  Löschen: "Delete",
  "Persönliche Provider": "Personal providers",
  "Persönliche Fernmaschinen": "Personal remote machines",
  "Persönliche SSH-Schlüssel": "Personal SSH keys",
  "Persönliches Modell": "Personal model",
  Persönlich: "Personal",
  Freigegeben: "Approved",
  "Freigegebene Modelle": "Approved models",
  Modellkatalog: "Model catalog",
  "Aktives Modell": "Active model",
  "Aktives Prüfmodell": "Active review model",
  "Codex-Prüfmodell": "Codex review model",
  "Codex-Standard": "Codex default",
  "Codex-Standard verwenden": "Use Codex default",
  "Persönlichen Provider verbinden": "Connect a personal provider",
  "Für Hauptagent und Auto-Approver wird je ein Modell benötigt.":
    "Select a model for the main agent and one for the auto-approver.",
  "Projekt · Schreibgeschützt": "Project · Read-only",
  "Alle außer ausgewählten Benutzern": "Everyone except selected users",
  "Ausgeschlossene Benutzer": "Excluded users",
  Zugriff: "Access",
  "Zugriff für {name}": "Access for {name}",
  "Nur lesen": "Read-only",
  Schreiben: "Can edit",
  "Mit Schreibzugriff können Mitglieder im Projekt arbeiten. Mit Lesezugriff können sie Unterhaltungen und Fortschritt live mitverfolgen.":
    "Members with edit access can work in the project. Members with read-only access can follow conversations and progress live.",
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
  "Anderes Ziel wählen": "Choose another destination",
  "Projektdaten werden übertragen …": "Transferring project data …",
  "Altes Setup wird bereinigt …": "Cleaning up the old setup …",
  "Projekt erfolgreich umgezogen.": "Project moved successfully.",
  "Weiteren Umzug planen": "Plan another move",
  "Zentrale überträgt den Arbeitsbereich samt Git-Daten und verwaltetem Projektspeicher. Nach der Prüfung räumt Zentrale das alte Setup auf. Am Ziel startet bei Bedarf eine frische VM. Laufende Unterhaltungen und Jobs werden gestoppt. Schließe vorher die Editoren und Terminals des Projekts.":
    "Zentrale transfers the workspace, Git data, and managed project storage. After verifying the transfer, Zentrale cleans up the old setup. A fresh VM starts on demand at the destination. Zentrale stops active conversations and jobs. Close the project's editors and terminals before starting.",
  "Wer den Humanizer im Auftrag oder in einer Antwort ausdrücklich erlaubt, gibt die angeforderten Texte für die externe Verarbeitung frei. Dafür können Kosten anfallen.":
    "Explicitly requesting or allowing the Humanizer in a message or reply authorizes external processing of the requested text. Charges may apply.",
  Ausgeschaltet: "Off",
  "Katalogmodell auswählen": "Choose a catalog model",
  "ZeroGPU-Space einrichten": "Configure a ZeroGPU Space",
  Ausschalten: "Turn off",
  "Humanizer-Modell auswählen": "Choose a Humanizer model",
  "Verwende die .hf.space-Adresse und einen Gradio-Endpunkt für Text. Für Batch-Inferenz muss der Endpunkt eine Liste annehmen und zurückgeben.":
    "Use the .hf.space address and a Gradio endpoint for text. For batch inference, the endpoint must accept and return a list.",
  "GPU-Humanizer einrichten": "Configure a GPU Humanizer",
  "Humanizer einrichten": "Configure Humanizer",
  "Lehnt ein Anbieter eine Anfrage unter seiner Cyber-Policy ab, verdichtet dieses Modell den Verlauf für einen neuen Anlauf. Ohne Auswahl schreibt das Auto-Approver-Modell der Unterhaltung die Übergabe. Geprüft wird die neue Anfrage weiterhin vom ursprünglichen Anbieter.":
    "When a provider declines a request under its cyber policy, this model condenses the conversation for a new attempt. Without a selection, the conversation's auto-approver model writes the handover. The original provider still checks the new request.",
  "Auto-Approver-Modell der Unterhaltung":
    "The conversation's auto-approver model",
  "Modell auswählen": "Choose model",
  "Auf Auto-Approver zurücksetzen": "Reset to the auto-approver model",
  "Modell für den Wiederanlauf auswählen": "Choose the recovery model",
  "Der Endpunkt verarbeitet den gesamten Batch in einem Auftrag. Verwende einen für Batch-Inferenz bereitgestellten Humanizer.":
    "The endpoint processes the entire batch in one job. Use a Humanizer deployed for batch inference.",
  "Modell- oder Deployment-ID": "Model or deployment ID",
  "Textliste in einem Auftrag verarbeiten": "Process the list in one job",
  "Modal-Zugang": "Modal connection",
  "Humanizer automatisch bereitstellen": "Deploy Humanizer automatically",
  "Zentrale stellt den Humanizer in deinem Modal-Workspace bereit. Das erste Deployment kann einige Minuten dauern.":
    "Zentrale deploys the Humanizer in your Modal workspace. The first deployment can take a few minutes.",
  "Modal-Humanizer wird bereitgestellt …": "Deploying Modal Humanizer …",
  "Wird bereitgestellt": "Deploying",
  Bereitstellen: "Deploy",
  "Humanizer-Modell": "Humanizer model",
  "Proxy-Token (Web Function)": "Proxy token (Web Function)",
  "API-Token (Modal-Funktion)": "API token (Modal Function)",
  "Token-ID": "Token ID",
  "Token-Secret": "Token secret",
  "Web-Function-URL": "Web Function URL",
  "Modal-Umgebung": "Modal environment",
  "App-Name": "App name",
  Funktionsname: "Function name",
  "Gib einen gültigen Modal-Namen ein.": "Enter a valid Modal name.",
  "Dieses Feld braucht einen gültigen Wert mit Präfix {prefix}.":
    "Enter a valid value starting with {prefix}.",
  "Erstelle das Token-Paar unter API Tokens in den Modal-Einstellungen. Zentrale ruft eine bereitgestellte Modal-Funktion auf.":
    "Create the token pair under API Tokens in Modal settings. Zentrale calls a deployed Modal Function.",
  "Erstelle das Token-Paar unter Proxy Tokens in den Modal-Einstellungen. Zentrale ruft die URL deiner Web Function auf.":
    "Create the token pair under Proxy Tokens in Modal settings. Zentrale calls your Web Function URL.",
  "Bei gleichem Ziel kannst du beide Token-Felder leer lassen, um den gespeicherten Zugang zu behalten.":
    "Leave both token fields blank to keep the saved credentials for the same destination.",
  "GPU-Inferenz": "GPU inference",
  "Zugang ansehen": "View connection",
  "Agenten verwenden diesen Zugang über run_hosted_model mit einem Endpunkt und dessen Eingabedaten.":
    "Agents use this connection through run_hosted_model with an endpoint and its input data.",
  "Gehostetes Modell ausführen": "Run a hosted model",
  "Space-Adresse": "Space address",
  "Gradio-Endpunkt": "Gradio endpoint",
  "Verbundenes Hugging-Face-Konto und dessen ZeroGPU-Kontingent verwenden":
    "Use the connected Hugging Face account and its ZeroGPU quota",
  "Text umformulieren": "Rewrite text",
  "Ein Textabschnitt": "One passage",
  "{count} Textabschnitte": "{count} passages",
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
  "Mit Hugging Face anmelden": "Sign in with Hugging Face",
  "Hugging-Face-OAuth-App einrichten": "Configure a Hugging Face OAuth app",
  "OAuth-App bei Hugging Face registrieren":
    "Register an OAuth app at Hugging Face",
  "Diese Callback-URL exakt in der OAuth-App registrieren:":
    "Register this exact callback URL in the OAuth app:",
  "Hugging-Face-OAuth-Client-ID": "Hugging Face OAuth client ID",
  "Hugging-Face-OAuth-Client-Secret": "Hugging Face OAuth client secret",
  "Öffentliche OAuth-App ohne Client-Secret":
    "Public OAuth app without a client secret",
  "OAuth-App speichern": "Save OAuth app",
  "Über OAuth verbunden": "Connected through OAuth",
  "Hugging-Face-Anmeldung öffnen": "Open Hugging Face sign-in",
  "Öffne die Anmeldung und bestätige den Zugriff bei Hugging Face.":
    "Open sign-in and approve access at Hugging Face.",
  "OAuth und Access Token sind alternative Anmeldewege. OAuth erlaubt Profil- und Lesezugriff auf private sowie bereits freigeschaltete Gated-Repositories. Organisationen wählst du bei Hugging Face; für einzelne Repositories ist ein fein eingeschränkter Token genauer.":
    "OAuth and access tokens are alternative sign-in methods. OAuth grants profile and read access to private and already approved gated repositories. Select organizations at Hugging Face; a fine-grained token offers narrower access to individual repositories.",
  "Ein leeres Secret behält das bisherige Secret derselben Client-ID. Eine andere OAuth-App trennt eine bestehende OAuth-Verbindung; eine Token-Verbindung bleibt erhalten. Ohne Client-ID wird OAuth deaktiviert.":
    "An empty secret keeps the existing secret for the same client ID. Changing the OAuth app disconnects an OAuth account but preserves a token connection. Clearing the client ID disables OAuth.",
  "Browser-Anmeldung": "Browser sign-in",
  "Anmeldung übermittelt. Kehre zum ursprünglichen Fenster zurück.":
    "Sign-in submitted. Return to the original window.",
  "Diese Anmeldung konnte nicht abgeschlossen werden. Starte sie im ursprünglichen Fenster erneut.":
    "This sign-in could not be completed. Start it again in the original window.",
  "Fenster schließen": "Close window",
  "{name} hinzufügen": "Add {name}",
  "Instanz-Adresse": "Instance address",
  "Verbindungen ins private Netzwerk erlauben":
    "Allow private-network connections",
  "Nur für eine vertrauenswürdige interne Git-Instanz aktivieren. Link-Local- und Metadaten-Adressen bleiben gesperrt.":
    "Only enable for a trusted internal Git instance. Link-local and metadata addresses remain blocked.",
  "Auf der Instanz eine eigene OAuth-App mit PKCE (S256) registrieren. Für öffentliche Clients ist kein Client-Secret nötig.":
    "Register your own OAuth app with PKCE (S256) on the instance. Public clients do not need a client secret.",
  "OAuth-Callback-Adresse": "OAuth callback URL",
  "Gitea ab 1.23: Lesen des Profils sowie Schreibzugriff auf Repositories und Organisationen für Repository-Erstellung und Deploy-Keys.":
    "Gitea 1.23+: profile read access and repository/organization write access for repository creation and deploy keys.",
  "Forgejo schränkt OAuth-Tokens derzeit nicht über Scopes ein: Die Anmeldung gewährt breiten Account-Zugriff. Agenten erhalten nur Repository-Deploy-Keys.":
    "Forgejo currently does not restrict OAuth tokens using scopes: sign-in grants broad account access. Agents only receive repository deploy keys.",
  "Auf der Anmeldeseite zustimmen. Die Zentrale erkennt die Anmeldung automatisch.":
    "Approve on the sign-in page. Zentrale detects completion automatically.",
  "Google-API-Konto": "Google API account",
  "Anthropic unterstützt hier API-Schlüssel, keinen Claude-Abo-Login. Claude-Free-/Pro-/Max-/Ultra-Zugänge dürfen nicht in Drittanbieter-Apps übernommen werden.":
    "Anthropic supports API keys here, not Claude subscription sign-in. Claude Free/Pro/Max/Ultra credentials cannot be used in third-party apps.",
  "Benötigt eine eigene Google-Cloud-OAuth-App (Webanwendung), eine aktivierte Gemini API und ein berechtigtes API-Projekt. Es gelten API-Kontingente und gegebenenfalls verbrauchsabhängige Kosten, nicht dein AI-Pro-/Ultra-Abo.":
    "Requires your own Google Cloud OAuth app (web application), an enabled Gemini API and an authorized API project. API quotas and possible usage charges apply, not your AI Pro/Ultra subscription.",
  "Google-Cloud-Projekt-ID": "Google Cloud project ID",
  "Leer lassen, um das vorhandene App-Secret zu behalten. Es wird verschlüsselt gespeichert und nicht wieder angezeigt.":
    "Leave blank to keep the existing app secret. It is stored encrypted and never displayed again.",
  "Hugging-Face-Token": "Hugging Face token",
  "Der Account wird beim Verbinden geprüft. Bei Zugriffsfehlern prüfe Freigaben und Token-Rechte bei Hugging Face.":
    "The account is checked when connecting. If access fails, check approvals and token permissions on Hugging Face.",
  "Token ersetzen": "Replace token",
  "Token bei Hugging Face erstellen oder widerrufen":
    "Create or revoke a token on Hugging Face",
  "Verwende einen fein eingeschränkten Token für die gewünschten Repositories und Funktionen.":
    "Use a fine-grained token scoped to the repositories and actions you need.",
  "Der Token bleibt bei Zentrale und wird nicht an Agenten oder die VM weitergegeben. Bedingungen und Zugriffsanfragen für Gated-Datensätze erledigst du selbst bei Hugging Face.":
    "The token stays with Zentrale and is not shared with agents or the VM. You accept gated dataset terms and request access yourself on Hugging Face.",
  "Trennen löscht die lokale Verbindung und beendet laufende HF-Übertragungen. Bereits geladene Dateien bleiben erhalten; den Token selbst widerrufst du bei Hugging Face.":
    "Disconnecting removes the local connection and cancels active HF transfers. Downloaded files remain; revoke the token itself on Hugging Face.",

  // Temporary side questions.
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
  Abnahme: "Acceptance criteria",
  Zuständig: "Owner",
  Abhängigkeiten: "Dependencies",
  Schreibbereiche: "Write scopes",
  Belege: "Evidence",
  Verifikation: "Verification",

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
  "Dataset-Uploads erlauben": "Allow dataset uploads",
  "Für Uploads in der Hugging-Face-App write-repos und contribute-repos aktivieren und erneut anmelden.":
    "For uploads, enable write-repos and contribute-repos in the Hugging Face app and sign in again.",
  "Zentrale (lokal)": "Zentrale (local)",
  "Pool: {name}": "Pool: {name}",
  "VM-Ziel für Kurzchats": "Short chat VM target",
  "Die MicroVM startet erst beim ersten Befehl.":
    "The MicroVM starts with the first command.",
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
  "Höchstens 30 Anhänge pro Nachricht.": "At most 30 attachments per message.",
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
  "Verbindung unterbrochen, Umgebung wird automatisch erneut geprüft …":
    "Connection interrupted, automatically rechecking the environment …",
  "Wartet auf einen freien Rechner im Pool …":
    "Waiting for an available machine in the pool …",
  Denkintensität: "Reasoning effort",
  "Standard (regulär)": "Default (regular)",
  "Provider-Standard": "Provider default",
  "Auswahl übernehmen": "Apply selection",
  "Die unterstützten Denkstufen dieses Modells sind nicht bekannt. Du kannst sie manuell setzen; der Provider kann nicht unterstützte Werte ablehnen.":
    "This model's supported reasoning levels are unknown. You can set them manually; the provider may reject unsupported values.",
  // Goals and completion review.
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
  "Die unabhängige Abschlussprüfung steht noch aus.":
    "Independent completion review is still pending.",
  "Keine Abschlussprüfung erfasst": "No completion review recorded",

  // Input delivery and execution progress.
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
  "Die Austauschphase weicht von der Dateiendung ab.":
    "The exchange phase differs from the file extension.",
  "Keine Positionen vorhanden.": "No line items.",
  "Positionen suchen": "Search items",
  "Suche schließen": "Close search",
  "Bieter / Auftragnehmer": "Bidder / contractor",
  "Summe netto": "Net total",
  "Gesamt brutto": "Gross total",
  "MwSt.": "VAT",
  Angebotsfrist: "Bid deadline",
  Baubeginn: "Construction starts",
  Bauende: "Construction ends",
  Liefertermin: "Delivery date",
  Leistungsbeginn: "Service starts",
  Leistungsende: "Service ends",
  Leistungsbeschreibung: "Specification",
  Leistungskatalog: "Work catalogue",
  Leistungsverzeichnis: "Bill of quantities",
  Kostenanschlag: "Cost estimate",
  Angebotsaufforderung: "Invitation to tender",
  Angebot: "Bid",
  Nebenangebot: "Alternative bid",
  Auftragserteilung: "Contract award",
  Auftragsbestätigung: "Order confirmation",
  Aufmaß: "Quantity takeoff",
  Kalkulationsansätze: "Cost calculation",
  Rechnung: "Invoice",
  Preisanfrage: "Price inquiry",
  Preisangebot: "Quotation",
  Bestellung: "Purchase order",
  Lieferantenbestätigung: "Supplier confirmation",
  Auftraggeber: "Client",
  Baustelle: "Construction site",
  Rechnungssteller: "Invoice issuer",
  Rechnungsempfänger: "Invoice recipient",
  Lieferant: "Supplier",
  Kunde: "Customer",
  Planer: "Designer",
  Architekt: "Architect",
  Lieferanschrift: "Delivery address",
  Vergabestelle: "Contracting authority",
  Anschrift: "Address",
  Positionen: "Items",
  "Alle Langtexte einblenden": "Show all long descriptions",
  "Alle Langtexte ausblenden": "Hide all long descriptions",
  EP: "Price",
  OZ: "Item no.",
  Bezeichnung: "Description",
  Menge: "Quantity",
  Einheitspreis: "Unit price",
  Bedarfsposition: "Optional item",
  "Office-Vorschau wird gestartet …": "Starting Office preview …",
  "Für diesen Dateityp gibt es keine Vorschau.":
    "This file type has no preview.",
  Herunterladen: "Download",
  "Sandbox wird geprüft …": "Checking sandbox …",
  "Umgebung wird wiederhergestellt …": "Restoring environment …",
  "Sandbox wird vorbereitet …": "Preparing sandbox …",
  Subagent: "Subagent",

  // Machines, pools and workspace setup.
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
  "Agent stoppen": "Stop agent",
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
  "Zusätzliche Anweisungen für Kurzchats": "Additional short-chat instructions",
  "Diese Anweisungen werden dem Systemprompt aller Kurzchats hinzugefügt.":
    "These instructions are added to the system prompt for all short chats.",
  Wissensbasis: "Knowledge base",
  "Wissensbasis verwalten": "Manage knowledge base",
  "PDFs mit Text, Markdown und Textdateien werden für alle Kurzchats durchsuchbar.":
    "PDFs with text, Markdown and plain text files become searchable in all short chats.",
  "Datei zur Wissensbasis hinzufügen": "Add file to knowledge base",
  "Die Datei konnte nicht indexiert werden.": "The file could not be indexed.",
  "Noch keine Nachschlagewerke": "No references yet",
  "Nachschlagewerk entfernen": "Remove reference",
  "Datei wird gelesen …": "Reading file …",
  "Datei wird bereitgestellt …": "Delivering file …",
  "Text wird umformuliert …": "Rewriting text …",
  "Schreibt …": "Writing …",
  "Live-Vorschau · Abschlussprüfung ausstehend":
    "Live preview · Final verification pending",
  "Denkt nach …": "Thinking …",
  "Arbeitet …": "Working …",
  "Ausgabe öffnen: {command}": "Open output: {command}",
  "Job beenden: {command}": "Stop job: {command}",
  "Code-Editor wird geladen …": "Loading code editor …",
  "Der Code-Editor konnte nicht geladen werden. YAML kann weiterhin im Textfeld bearbeitet werden.":
    "The code editor could not be loaded. You can still edit YAML in the text field.",
  "Automatisch verwalteter Arbeitsbereich": "Automatically managed workspace",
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

  // Guided setup.
  Weiter: "Continue",
  Zurück: "Back",
  "Commit-Identität anpassen": "Customize commit identity",
  "Schritt {current} von {total}": "Step {current} of {total}",
  Einrichtungsschritte: "Setup steps",
  "Wie heißt dein Projekt?": "What is your project called?",
  "Wähle einen Namen und das Verzeichnis auf der Arbeitsmaschine.":
    "Choose a name and its directory on the work machine.",
  "Wo sollen die Agenten arbeiten?": "Where should agents work?",
  "Wähle mindestens eine Fernmaschine oder einen Pool.":
    "Select at least one remote machine or pool.",
  "Welches Repository gehört dazu?":
    "Which repository belongs to this project?",
  "Optional. Du kannst auch ohne Repository fortfahren und es später verbinden.":
    "Optional. You can continue without a repository and connect one later.",
  "Wer soll als Commit-Autor erscheinen?":
    "Who should appear as the commit author?",
  "Globale Identität: {name} <{email}>.": "Global identity: {name} <{email}>.",
  "Wie erreichen wir die Maschine?": "How do we reach the machine?",
  "Name und SSH-Adresse der Fernmaschine festlegen.":
    "Set the remote machine’s name and SSH address.",
  "Wie meldet sich die Zentrale an?": "How should Zentrale sign in?",
  "Wähle einen SSH-Schlüssel und bei Bedarf Jump-Hosts.":
    "Choose an SSH key and, if needed, jump hosts.",
  "Wie sollen Agenten hier arbeiten?": "How should agents work here?",
  "Automatisch wählt die stärkste verfügbare Sandbox.":
    "Automatic selects the strongest available sandbox.",
  "Hinterlege den öffentlichen Schlüssel auf der Maschine in ~/.ssh/authorized_keys.":
    "Add the public key to ~/.ssh/authorized_keys on the machine.",
  "Neuen SSH-Schlüssel erzeugen": "Generate a new SSH key",
  "Zugriff sichern": "Secure access",
  "Lege das Passwort für den Zugang zur Zentrale fest.":
    "Set the password for access to Zentrale.",
  "Mit welchem Namen und welcher E-Mail sollen Agenten ihre Commits erstellen?":
    "Which name and email should agents use for their commits?",

  // Tool activity and repository access.
  "Prozess fortsetzen": "Continue process",
  Prozesseingabe: "Process input",
  "Eingabe beenden (EOF)": "End input (EOF)",
  "Neue Prozessausgabe abrufen": "Read new process output",
  "MCP-Server verbinden": "Connect MCP server",
  "MCP-Verbindungen prüfen": "Check MCP connections",
  "MCP-Werkzeuge entdecken": "Discover MCP tools",
  "MCP-Werkzeug ausführen": "Run MCP tool",
  "MCP-Verbindung beenden": "Disconnect MCP server",
  "MCP-Server verbunden.": "MCP server connected.",
  "MCP-Verbindung beendet.": "MCP connection closed.",
  "Keine MCP-Server verbunden.": "No MCP servers connected.",
  "Keine passenden Werkzeuge.": "No matching tools.",
  "Weitere Werkzeuge verfügbar.": "More tools are available.",
  "Binärinhalt wird nicht als Text angezeigt.":
    "Binary content is not displayed as text.",
  "Werkzeuge kombinieren": "Combine tools",
  "Werkzeug suchen": "Find tool",
  "Originalanweisungen lesen": "Read original instructions",
  "Ausgeführte Werkzeuge": "Executed tools",
  "Ab Zeile {start} · {total} Zeilen insgesamt":
    "From line {start} · {total} lines in total",
  "Keine Zeilen in diesem Bereich.": "No lines in this range.",
  Arbeitsplan: "Work plan",
  "Dateien ändern": "Edit files",
  "Plan aktualisieren": "Update plan",
  "In Arbeit": "In progress",
  Ausstehend: "Pending",
  "Einmalig eine OAuth-App mit api-Berechtigung registrieren. GitLab muss den Device-Flow unterstützen.":
    "Register an OAuth app with api scope once. GitLab must support the device flow.",
  "Repositories aktualisieren": "Refresh repositories",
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
  "GitLab-Adresse": "GitLab address",
  "OAuth-App Client-ID": "OAuth app client ID",
  "Client-Secret (optional)": "Client secret (optional)",
  "Nur für vertrauliche OAuth-Apps. Leer lassen, um ein vorhandenes Secret zu behalten.":
    "Only for confidential OAuth apps. Leave empty to keep the existing secret.",
  "Einmalig eine eigene OAuth-App registrieren und den Device-Flow aktivieren.":
    "Register your own OAuth app once and enable the device flow.",
  "OAuth-App registrieren ↗": "Register OAuth app ↗",
  "Weiter zur Anmeldung": "Continue to sign in",
  "Warten auf Bestätigung …": "Waiting for confirmation …",
  "Du kannst jetzt Repositories auswählen und erstellen.":
    "You can now select and create repositories.",
  "Anmeldung neu starten": "Restart sign-in",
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
  "Repository erstellen": "Create repository",
  "Ein eigener Deploy-Key erlaubt Lesen und Schreiben. Vorhandene Repo-Schlüssel werden wiederverwendet.":
    "A dedicated deploy key allows read and write access. Existing repository keys are reused.",
  "Repositories suchen": "Search repositories",
  "Name oder Organisation": "Name or organization",
  "Keine passenden Repositories mit Berechtigung für Deploy-Keys":
    "No matching repositories with permission to manage deploy keys",
  Repositories: "Repositories",
  Privat: "Private",
  Öffentlich: "Public",
  "Repository-Name": "Repository name",
  "Konto oder Organisation": "Account or organization",
  "Beschreibung (optional)": "Description (optional)",
  "Privates Repository": "Private repository",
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

  // Conversation, editor and application controls.
  Agent: "Agent",
  "Aktionen für {name}": "Actions for {name}",
  Agentensteuerung: "Agent controls",
  "Agent wechseln": "Switch agent",
  "Agent wechseln: {name}": "Switch agent: {name}",
  "Neueste ↓": "Latest ↓",
  Menü: "Menu",
  Agentaktionen: "Agent actions",
  Agentendetails: "Agent details",
  Projektaktionen: "Project actions",
  Arbeitsbereich: "Workspace",
  Änderungen: "Changes",
  "Quellen verwalten": "Manage sources",
  Editorverbindung: "Editor connection",
  "Laufende Jobs": "Running jobs",
  Agentenverlauf: "Agent transcript",
  "Dieser Verlauf ist schreibgeschützt.": "This transcript is read-only.",
  "Nachrichten und Werkzeugaktivität": "Messages and tool activity",
  "Beschreibe unten dein Ziel. Hier erscheinen die Arbeitsschritte und Ergebnisse des Agenten.":
    "Describe your goal below. The agent’s steps and results will appear here.",
  "Der Agent arbeitet …": "The agent is working …",
  "Enter senden · Shift+Enter Zeilenumbruch":
    "Enter to send · Shift+Enter for a new line",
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
  "VS Code öffnen": "Open VS Code",
  "VS Code in neuem Tab öffnen ↗": "Open VS Code in a new tab ↗",
  "VS Code öffnet sich in einem eigenen Tab. Die Oberfläche wird von Zentrale geladen; Terminal, Dateien und Sprachdienste laufen über SSH auf der Projektmaschine.":
    "VS Code opens in its own tab. Zentrale serves the interface; terminal, files and language services run over SSH on the project machine.",
  "Remote-Agent verbunden mit {machine}": "Remote agent connected to {machine}",
  "Die Weboberfläche wird in Zentrale vorbereitet und der Remote-Agent über SSH verbunden. Der erste Start kann einige Minuten dauern.":
    "Zentrale is preparing the web interface and connecting the remote agent over SSH. The first launch can take a few minutes.",
  "Zurück zum Projekt": "Back to project",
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
  "API-Basis-URL (optional für API-Modus)":
    "API base URL (optional in API mode)",
  "API-Schlüssel (leer = vorhandenen behalten)":
    "API key (leave empty to keep the current key)",
  Abbrechen: "Cancel",
  Abgelehnt: "Denied",
  Abgeschlossen: "Completed",
  Abmelden: "Sign out",
  "Abo über Inferenz-Gateway": "Subscription through inference gateway",
  Abrechnung: "Billing",
  "Agent anlegen": "Create agent",
  Agenten: "Agents",
  Agentenansicht: "Agent view",
  Agentenbereich: "Agent workspace",
  Anfrage: "Request",
  Anmelden: "Sign in",
  Antworten: "Answer",
  Arbeitet: "Working",
  Benutzername: "Username",
  "Auf einer zugewiesenen Maschine einen code-server-Port konfigurieren.":
    "Configure a code-server port on an assigned machine.",
  "Aufgabe oder neue Instruktion": "Task or new instruction",
  "Ausgabe öffnen": "Open output",
  Automatisch: "Automatic",
  Bearbeiten: "Edit",
  Benutzer: "User",
  Bereit: "Ready",
  "Cache: USD / 1 Mio. Tokens": "Cached input: USD / 1M tokens",
  "Container-Runtime freigeben": "Enable container runtime",
  "Die Passwörter stimmen nicht überein.": "The passwords do not match.",
  Du: "You",
  "Editor verbinden": "Connect editor",
  "Eigene Antwort": "Your answer",
  "Eigene Schlüssel": "Your keys",
  "Eigenschaften (kommagetrennt)": "Properties (comma separated)",
  "Eine Aufgabe starten": "Start a task",
  Einstellungen: "Settings",
  Entfernen: "Remove",
  "Entfernter code-server-Port": "Remote code-server port",
  "Erneut verbinden": "Reconnect",
  Fehler: "Error",
  Fehlgeschlagen: "Failed",
  Fernmaschinen: "Remote machines",
  "Gemeinsames Home": "Shared home directory",
  Genehmigt: "Approved",
  Gestoppt: "Stopped",
  Hauptagent: "Main agent",
  Hauptnavigation: "Main navigation",
  "In neuem Tab öffnen ↗": "Open in a new tab ↗",
  "Input: USD / 1 Mio. Tokens": "Input: USD / 1M tokens",
  "Instruktion senden": "Send instruction",
  "Jump-Hosts (in Reihenfolge)": "Jump hosts (in order)",
  "Keine Fernmaschinen": "No remote machines",
  "Keine Freigabeanfragen": "No approval requests",
  "Keine Jobs": "No jobs",
  "Keine Pools": "No pools",
  "Keine Provider konfiguriert": "No providers configured",
  "Keine Quellen": "No sources",
  "Keine SSH-Schlüssel": "No SSH keys",
  Kontext: "Context",
  "Kontextfenster (Tokens)": "Context window (tokens)",
  Kontextfenster: "Context window",
  "{percent} belegt": "{percent} used",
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
  "MicroVM-Runner (absoluter Pfad)": "MicroVM runner (absolute path)",
  "Eigener MicroVM-Runner (optional)": "Custom MicroVM runner (optional)",
  "Leer lassen, um den integrierten QEMU/KVM-Runner zu verwenden.":
    "Leave empty to use the built-in QEMU/KVM runner.",
  "microvm_command must be an absolute path when supplied":
    "Enter an absolute path for the custom MicroVM runner, or leave the field empty.",
  "Modell-ID": "Model ID",
  Modellantwort: "Model response",
  "Neue Fernmaschine": "New remote machine",
  "Neuer Agent": "New agent",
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
  Passwort: "Password",
  "Passwort festlegen": "Set your password",
  "Passwort speichern": "Save password",
  "Passwort wiederholen": "Confirm password",
  "Pauschale Lesefreigabe angefragt": "Blanket read permission requested",
  "Pool-Konfiguration": "Pool configuration",
  "Pool bearbeiten": "Edit pool",
  "Preise sind bekannt": "Prices are known",
  "Projekt anlegen": "Create project",
  "Projekt bearbeiten": "Edit project",
  "Projekt nicht gefunden": "Project not found",
  Projektbereich: "Project workspace",
  Projekte: "Projects",
  "Projektverzeichnis auf der Fernmaschine":
    "Project directory on the remote machine",
  "Provider hinzufügen": "Add provider",
  "Provider konfigurieren": "Configure provider",
  "Quelle hinzufügen": "Add source",
  "Quelle konfigurieren": "Configure source",
  Quellen: "Sources",
  "SSH-Schlüssel": "SSH key",
  "SSH-Schlüssel erzeugen": "Generate SSH key",
  Schlüssel: "Keys",
  Schlüsselart: "Key type",
  Speichern: "Save",
  Starten: "Start",
  Stoppen: "Stop",
  Trennen: "Disconnect",
  Unterbrochen: "Interrupted",
  "VSCode auf der Fernmaschine": "VSCode on the remote machine",
  "Verbindung prüfen": "Test connection",
  "Verfügbar für": "Available to",
  "Alle Benutzer": "All users",
  "Ausgewählte Benutzer": "Selected users",
  "Benutzer mit Zugriff": "Users with access",
  "Keine Benutzer vorhanden.": "No users found.",
  "Verbindung prüfen als": "Test connection as",
  "Angemeldeter Benutzer": "Signed-in user",
  "Kein aktiver Benutzer ausgewählt": "No active user selected",
  "Verbindung OK. Für diesen Benutzer sind keine Einträge sichtbar.":
    "Connection OK. No entries are visible to this user.",
  "Verbindung OK. {count} Einträge im Startordner sichtbar.":
    "Connection OK. {count} entries are visible in the root folder.",
  Verbunden: "Connected",
  "Verdichteter Kontext": "Compacted context",
  Verlauf: "Conversation",
  Vertrauen: "Trust",
  "Vertrauen entziehen": "Revoke trust",
  "Vertrauenswürdige Hosts": "Trusted hosts",
  Verwerfen: "Dismiss",
  Verzeichnisname: "Directory name",
  Vorherige: "Previous",
  Weitere: "More",
  Werkzeug: "Tool",
  "Werkzeugaufrufe / Reasoning": "Tool calls / reasoning",
  Werkzeugergebnis: "Tool result",
  "YAML importieren / aktualisieren": "Import / update YAML",
  "Zuerst einen Provider konfigurieren": "Configure a provider first",
  fiktiv: "equivalent",
  real: "actual",
  "Öffentlichen Schlüssel kopieren": "Copy public key",
  "Öffentlicher Host-Schlüssel": "Public host key",
  Öffnen: "Open",
  "← Projekte": "← Projects",
  "Mehr anzeigen": "Show more",
  Sprache: "Language",
  Design: "Theme",
  Hell: "Light",
  Dunkel: "Dark",
  Deutsch: "Deutsch",
  Englisch: "English",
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
  "Änderungen verwerfen?": "Discard changes?",
  "Nicht gespeicherte Änderungen verwerfen?": "Discard unsaved changes?",
  "Schlüssel {id}": "Key {id}",
  "Öffentlicher Schlüssel {id}": "Public key {id}",
  "{count} Maschinen · maximal {max} gleichzeitig":
    "{count} machines · maximum {max} at once",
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
};

Object.assign(english, {
  "Nur als Jump-Host verwenden": "Use as jump host only",
  "Diese Maschine dient ausschließlich als SSH-Zwischenstation. Gearbeitet wird auf den Zielmaschinen.":
    "This machine only forwards SSH connections. Work runs on the destination machines.",
  "Nur Jump-Host": "Jump host only",
  "SSH-Schlüssel umbenennen": "Rename SSH key",
  "SSH key name must be at most 200 characters without control characters":
    "SSH key names must contain at most 200 characters and no control characters.",
  Verwalten: "Manage",
  Anmeldeart: "Sign-in method",
  "Datensätze für Agenten freigeben.": "Make datasets available to agents.",
  "Mit Token verbinden": "Connect with a token",
  "Noch nicht festgelegt": "Not configured yet",
  "OAuth erlaubt Profil- und Lesezugriff. Für einzelne Repositories ist ein fein eingeschränkter Token genauer.":
    "OAuth grants profile and read access. A fine-grained token is more precise for individual repositories.",
  "Noch keine vertrauenswürdigen Hosts": "No trusted hosts yet",
  "GitHub-Token": "GitHub token",
  "{count} Maschinen · maximal {max} gleichzeitig":
    "{count} machines · up to {max} at a time",
  "API-Schlüssel": "API key",
  "Die Zentrale fordert bei OpenRouter Zero Data Retention (ZDR) an. Wähle dort „ZDR only“, um auch die Speicherung für Sicherheitsprüfungen auszuschließen.":
    "Zentrale requests Zero Data Retention (ZDR) from OpenRouter. Select “ZDR only” there to exclude Safety Retention as well.",
  "RedPill verschlüsselt bis zum attestierten Gateway. Nur verifizierte Phala-Modelle mit Zero Data Retention (ZDR) sind zugelassen. Wähle bei RedPill einen Schlüssel für Guthaben oder Abo und prüfe dort die Einstellung für Mehrverbrauch.":
    "RedPill encrypts to the attested gateway. Only verified Phala models with Zero Data Retention (ZDR) are allowed. Choose a balance or subscription key at RedPill and check the overage setting there.",
  "Direkt zum attestierten Lebrel-Modell verschlüsselt. Der API-Schlüssel nutzt auch das Uncensored-Kontingent deines Abos. Mehrverbrauch kann Guthaben kosten.":
    "Encrypted directly to the attested Lebrel model. The API key also uses your subscription’s Uncensored allowance. Overage may consume credit.",
  "Compute Cheap rechnet per API-Guthaben ab. Verfügbare Uncensored-Modelle sind einzeln wählbar. Der Anbieter erhält Inhalte über HTTPS ohne zusätzliche Ende-zu-Ende-Verschlüsselung.":
    "Compute Cheap bills against API credit. Available Uncensored models can be selected individually. The provider receives content over HTTPS without additional end-to-end encryption.",
  "Verschlüsselt bis zum attestierten NEAR-Modell. Varianten mit „Abliterated“ findest du auch unter „Uncensored“.":
    "Encrypted to the attested NEAR model. You can also find Abliterated variants by searching for Uncensored.",
  "Das Privatemode-SDK prüft die Attestierung und verschlüsselt Anfragen mit einem hybriden Post-Quantum-Schlüsselaustausch.":
    "The Privatemode SDK verifies attestation and encrypts requests using hybrid post-quantum key exchange.",
  "Diese Auswahl betrifft die Kostenanzeige. Über die Abrechnung entscheidet dein Konto beim Anbieter.":
    "This setting affects cost display. Your provider account determines how you are billed.",

  "Mit ChatGPT anmelden (Device-Login)": "Sign in with ChatGPT (device login)",
  "Mit OpenRouter anmelden (Browser)": "Sign in with OpenRouter (browser)",
  Zugang: "Sign-in method",
  "API-Basis-URL (optional)": "API base URL (optional)",
  "Provider verbinden": "Connect provider",
  "Anmeldeseite öffnen und diesen Code eingeben:":
    "Open the sign-in page and enter this code:",
  "Bei OpenRouter anmelden und den angezeigten Code hier einfügen.":
    "Sign in to OpenRouter and paste the displayed code here.",
  "Anmeldeseite öffnen ↗": "Open sign-in page ↗",
  "Warte auf Anmeldung im Browser …": "Waiting for browser sign-in …",
  Anmeldecode: "Authorization code",
  Verbinden: "Connect",
  "Verbunden. Die verfügbaren Modelle werden geladen.":
    "Connected. Loading available models.",
  "Dialog schließen und die Anmeldung erneut starten.":
    "Close this dialog and start signing in again.",
  "Zuerst einen Provider auswählen.": "Select a provider first.",
  "Modelle suchen": "Search models",
  "Name oder Modell-ID": "Name or model ID",
  Sprachmodell: "Language model",
  Sprachmodelle: "Language models",
  "Keine passenden Modelle. Modellliste beim Provider aktualisieren.":
    "No matching models. Refresh the provider’s model list.",
  geschätzt: "estimated",
  "USD / 1 Mio. Tokens · Input / Output / Cache":
    "USD / 1M tokens · input / output / cache",
  "Modell testen": "Test model",
  "Globale Modell-Defaults": "Global model defaults",
  "Neue Agenten übernehmen diese Modelle. Bestehende Agenten behalten ihre Auswahl.":
    "New agents use these models. Existing agents keep their selection.",
  "Zuerst einen Provider verbinden und seine Modelle laden.":
    "Connect a provider and load its models first.",
  Hauptmodell: "Main model",
  Hauptagent: "Main agent",
  "Modelle ändern": "Change models",
  "Modelle der Unterhaltung": "Conversation models",
  "Ein Sprachmodell auswählen.": "Select a language model.",
  "Provider verbinden, verfügbare Modelle laden und anschließend die globalen Modell-Defaults festlegen.":
    "Connect providers, load available models, then choose the global model defaults.",
  "Modell-Defaults öffnen": "Open model defaults",
  "Modelle werden geladen …": "Loading models …",
  "{count} Sprachmodelle": "{count} language models",
  "Erneut anmelden": "Sign in again",
  "Für Änderungen an GitHub-Actions-Workflows bitte die GitHub-Verbindung erneut autorisieren.":
    "Authorize the GitHub connection again to allow changes to GitHub Actions workflows.",
  "Modelle aktualisieren": "Refresh models",
  "Modelle ansehen": "View models",
  "Zuerst globale Modell-Defaults festlegen":
    "Choose global model defaults first",
  "select a provider and one of its discovered models":
    "Select a provider and one of its discovered models.",
  "configure global main and approver model defaults first":
    "Choose global defaults for the main model and approver first.",
  "sign in to this provider first": "Sign in to this provider first.",
});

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
};

Object.assign(germanErrors, {
  "configure global main and approver model defaults first":
    "Zuerst globale Defaults für Hauptmodell und Approver festlegen.",
  "select a provider and one of its discovered models":
    "Einen Provider und eines seiner abgerufenen Modelle auswählen.",
  "sign in to this provider first": "Zuerst bei diesem Provider anmelden.",
});

Object.assign(english, {
  Kostenmodell: "Billing model",
  "Nach Verbrauch": "Pay as you go",
  "Festpreis / Abo": "Fixed price / subscription",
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
});

Object.assign(english, {
  "Projekt-VM zurücksetzen": "Reset project VM",
  "Fernmaschine oder Pool": "Remote machine or pool",
  "Kurzchats konfigurieren": "Configure short chats",
  "Lege fest, wie lange Kurzchats und vorhandene VM-Arbeitsdateien aufbewahrt werden.":
    "Choose how long to keep short chats and existing VM workspace files.",
  "Chat-Aufbewahrung (Tage)": "Chat retention (days)",
  "Gepinnte Chats bleiben erhalten. Eine neue Nachricht startet die volle Frist neu. Nach dem Entpinnen bleibt mindestens die halbe Frist.":
    "Pinned chats are kept. A new message restarts the full period. Unpinning leaves at least half the period.",
  "VM-Lebensdauer (Tage)": "VM lifetime (days)",
  "Nach Ablauf werden vorhandene VMs und Arbeitsdateien entfernt. Chat-Anhänge bleiben erhalten.":
    "Existing VMs and workspace files are removed when they expire. Chat attachments are kept.",
  "Gib ganze Tage zwischen 1 und 3650 ein.":
    "Enter a whole number of days between 1 and 3650.",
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
});

Object.assign(germanErrors, {
  "stop the agent and its jobs before removing it":
    "Es laufen Aufgaben. Öffne den Entfernen-Dialog erneut, um sie zu stoppen.",
  "the agent is still stopping; retry removing it":
    "Der Agent wird noch gestoppt. Versuche das Entfernen erneut.",
  "this agent is being removed": "Dieser Agent wird gerade entfernt.",
});

Object.assign(english, { Anfragedaten: "Request details" });

Object.assign(english, {
  "SSH-Host": "SSH host",
  "Dateiänderungen: {path}": "File changes: {path}",
  "Keine uncommitteten Git-Änderungen.": "No uncommitted Git changes.",
  "Keine Git-Änderungen im Arbeitsbaum.": "No Git changes in the working tree.",
  "Die Git-Dateiliste wurde gekürzt.": "The Git file list was truncated.",
  "Der Git-Diff wird gekürzt angezeigt.": "The Git diff is truncated.",
  "Git-Änderungen nicht verfügbar.": "Git changes are unavailable.",
  Repository: "Repository",
  "Der Git-Diff konnte nicht geladen werden.": "Unable to load the Git diff.",
  Binärdatei: "Binary file",
  "Commit-Nachricht": "Commit message",
  "Alle Änderungen committen": "Commit all changes",
  "Commit erstellt.": "Commit created.",
  "Push abgeschlossen.": "Push complete.",
  "{target} pushen": "Push to {target}",
  "Kein Branch ausgecheckt": "No branch checked out",
  Dateiliste: "File list",
  "Dateien filtern": "Filter files",
  "Keine passenden Dateien.": "No matching files.",
  "1 geänderte Datei": "1 changed file",
  "{count} geänderte Dateien": "{count} changed files",
  Zeilenkommentare: "Line comments",
  "Zeile kommentieren …": "Comment on this line…",
  "Kommentar hinzufügen": "Add comment",
  "Kommentar entfernen": "Remove comment",
  "Vorgemerkte Kommentare": "Pending comments",
  "1 Kommentar": "1 comment",
  "{count} Kommentare": "{count} comments",
  "Review als Nachricht senden": "Send review as a message",
  "Alte Zeile": "Old line",
  "Neue Zeile": "New line",
  Änderung: "Change",
  Inhalt: "Content",
  Erstellt: "Created",
  Geändert: "Modified",
  Gelöscht: "Deleted",
  Unverändert: "Unchanged",
  "Für Binärdateien ist kein Text-Diff verfügbar.":
    "No text diff is available for binary files.",
  "Die Datei ist für einen Text-Diff zu groß.":
    "The file is too large for a text diff.",
  "Der vorherige Dateiinhalt konnte nicht gelesen werden.":
    "The previous file contents could not be read.",
  "Verzeichnis entfernt. Für Verzeichnisse ist kein Text-Diff verfügbar.":
    "Directory removed. No text diff is available for directories.",
  "Kein Text-Diff verfügbar.": "No text diff is available.",
  "Diff gekürzt. Die Zeilenzähler gelten für die gesamte Änderung.":
    "Diff truncated. Line counts cover the entire change.",
  "Dateiinhalt unverändert.": "File contents unchanged.",
  "Leere Datei.": "Empty file.",
  "Kein Zeilenumbruch am Dateiende": "No newline at end of file",
  failed: "Failed",
  interrupted: "Interrupted",
});

Object.assign(germanErrors, {
  failed: "Fehlgeschlagen",
  interrupted: "Unterbrochen",
});

Object.assign(english, { "Job beenden": "Stop job" });

Object.assign(english, {
  "Diesen Job wirklich beenden?": "Stop this job?",
  "Provider-Zugang wirklich trennen?": "Disconnect this provider account?",
  "Aktion bestätigen": "Confirm action",
});

Object.assign(english, {
  "Menü öffnen": "Open menu",
  "Menü schließen": "Close menu",
});

Object.assign(english, {
  Auswählen: "Select an option",
  "API-Basis-URL": "API base URL",
  "z. B. Forschungsteam": "e.g. Research team",
  "Adresse des Inference-Gateways.": "Address of the inference gateway.",
  "Optional. Leer lassen, um die Standardadresse des Providers zu verwenden.":
    "Optional. Leave blank to use the provider’s default address.",
  "Leer lassen, um den vorhandenen Schlüssel zu behalten.":
    "Leave blank to keep the existing key.",
  "Noch kein gespeicherter Kontext": "No saved context yet",
  "Öffentlicher Schlüssel": "Public key",
});

Object.assign(english, {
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
  "VS Code auf der Fernmaschine": "VS Code on the remote machine",
  "Verbunden mit {machine}": "Connected to {machine}",
  "Eine verfügbare Projektmaschine wird automatisch ausgewählt. Beim ersten Öffnen wird VS Code dort eingerichtet.":
    "An available project machine is selected automatically. VS Code is set up there when you first open the editor.",
  "Editor wird gestartet …": "Starting editor …",
  "Editor öffnen": "Open editor",
  "Neu verbinden": "Reconnect",
  "Editor beenden": "Stop editor",
  "Webapp-Vorschau": "Web app preview",
  "Dev-Server-Port": "Dev server port",
  "Vorschau öffnen ↗": "Open preview ↗",
  "Starte den Dev-Server im VS-Code-Terminal und öffne seinen Port hier. Die Vorschau verwendet dieselbe HTTPS-Adresse wie Zentrale.":
    "Start the dev server in the VS Code terminal and open its port here. The preview uses the same HTTPS address as Zentrale.",
  "VS Code wird über SSH vorbereitet …": "Preparing VS Code over SSH …",
  "VS Code wird geladen …": "Loading VS Code …",
  "Editor wirklich beenden? Nicht gespeicherte Änderungen können verloren gehen.":
    "Stop the editor? Unsaved changes may be lost.",
  "remote editor disconnected; reconnect the editor":
    "The editor connection was interrupted. Reconnect the editor.",
  "editor session expired; reconnect the editor":
    "The editor session has expired. Reconnect the editor.",
  "editor disconnected; reconnect the editor":
    "The editor connection was interrupted. Reconnect the editor.",
});

Object.assign(germanErrors, {
  "remote editor disconnected; reconnect the editor":
    "Die Editor-Verbindung wurde unterbrochen. Den Editor erneut verbinden.",
  "editor session expired; reconnect the editor":
    "Die Editor-Sitzung ist abgelaufen. Den Editor erneut verbinden.",
  "editor disconnected; reconnect the editor":
    "Die Editor-Verbindung wurde unterbrochen. Den Editor erneut verbinden.",
  "editor is still starting": "Der Editor wird noch gestartet.",
});

Object.assign(english, {
  Schrittdetails: "Step details",
  Aktionsdetails: "Action details",
  "Aktionsdetails: {action}": "Action details: {action}",
  Befehl: "Command",
  Pfad: "Path",
  Datei: "File",
  Verzeichnis: "Directory",
  Begründung: "Reason",
  Netzwerkzugriff: "Network access",
  "Außerhalb der Sandbox": "Outside the sandbox",
  "Administration im Gast": "Guest administration",
  Pakete: "Packages",
  Maschine: "Machine",
  Maschinen: "Machines",
  "Übergeordneter Agent": "Parent agent",
  Hauptagent: "Main agent",
  Modell: "Model",
  Kennung: "Identifier",
  Quelle: "Source",
  Quellen: "Sources",
  Benutzer: "User",
  "SSH-Schlüssel": "SSH key",
  Sprungserver: "Jump hosts",
  "Exklusive Nutzung": "Exclusive use",
  "Maximale Maschinenanzahl": "Maximum machines",
  "Gemeinsames Home": "Shared home",
  "Stabiles Verzeichnis": "Stable directory",
  Betriebssystem: "Operating system",
  "VM-Startkennung": "VM boot identity",
  "VM läuft": "VM running",
  "Dauerhafte Umgebung": "Persistent environment",
  "Projektdateien bleiben erhalten": "Project files preserved",
  "Erstellt am": "Created",
  "Gestartet am": "Started",
  "Beendet am": "Finished",
  "Pauschale Lesefreigabe": "Reusable read permission",
  Gespeichert: "Saved",
  Ausgewählt: "Selected",
  Suchanfrage: "Search query",
  Adresse: "Address",
  Methode: "Method",
  Originalinhalt: "Original content",
  Laufzeitumgebung: "Runtime",
  Parameter: "Parameters",
  Aktion: "Action",
  Ergebnis: "Result",
  Dateien: "Files",
  Verknüpfung: "Symbolic link",
  Anzahl: "Count",
  Gesamt: "Total",
  "Exit-Code": "Exit code",
  Rolle: "Role",
  Zusammenfassung: "Summary",
  Antwortmöglichkeiten: "Answer options",
  Antwort: "Answer",
  Aufgabe: "Task",
  "Python-Umgebung": "Python environment",
  Position: "Position",
  "Nächste Position": "Next position",
  "Größe in Bytes": "Size in bytes",
  "Weitere Inhalte vorhanden": "More content available",
  Gekürzt: "Truncated",
  Vorschau: "Preview",
  Nutzeranweisungen: "User instructions",
  Prüfsumme: "Checksum",
  Wartet: "Waiting",
  Offen: "Open",
  Beantwortet: "Answered",
  Zurückgezogen: "Withdrawn",
  "Ohne Sandbox": "No sandbox",
  Automatisch: "Automatic",
  Unteragent: "Subagent",
  Zurückgesetzt: "Reset",
  Entfernt: "Removed",
  "Keine Angabe": "Not specified",
  Ja: "Yes",
  Nein: "No",
  "Keine Einträge": "No entries",
  "Die Dateiänderungen stehen im Diff.": "File changes are shown in the diff.",
  "Keine Parameter erforderlich.": "No parameters needed.",
  "{count} Einträge": "{count} entries",
  "Dieses Verzeichnis ist leer.": "This directory is empty.",
  "Keine Ausgabe": "No output",
  Dateiinhalt: "File contents",
  "Datei entfernt.": "File removed.",
  "Datei gespeichert.": "File saved.",
  "Gespeichert.": "Saved.",
  "Aktion abgeschlossen.": "Action completed.",
  "Aktion nicht ausgeführt.": "Action not performed.",
  "Keine weiteren Angaben.": "No further details.",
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
  "Thread auswählen": "Select thread",
  "Nicht im Export enthalten": "Not included in this export",
  Unterhaltungszweige: "Conversation branches",
  "Vorheriger Zweig": "Previous branch",
  "Nächster Zweig": "Next branch",
  "Hier abzweigen": "Branch from here",
  "Nachricht bearbeiten": "Edit message",
  "Speichern und senden": "Save and send",
  "Noch keine Nachrichten.": "No messages yet.",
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
  "Agent fortsetzen": "Resume agent",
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
  "Job beenden": "Stop job",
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
});

Object.assign(english, {
  Schreibgeschützt: "Read-only",
  Zeichen: "Characters",
  Ziel: "Target",
  Zähler: "Counters",
});

Object.assign(english, {
  Ausgabe: "Output",
  Titel: "Title",
  Beschreibung: "Description",
  Projekt: "Project",
  Container: "Containers",
  Eigenschaften: "Properties",
  "Die Parameter konnten nicht gelesen werden.":
    "The parameters could not be read.",
});

Object.assign(english, {
  "Ein Projekt bündelt Agenten, Dateien und die zugewiesenen Maschinen.":
    "A project brings together agents, files and assigned machines.",
  "Projekte suchen": "Search projects",
  "Name oder Verzeichnis": "Name or directory",
  "Keine passenden Projekte": "No matching projects",
  "Host-Schlüssel hinzufügen": "Add host key",
  "Eigene Schlüssel erlauben der Zentrale den Zugriff auf Maschinen. Host-Schlüssel bestätigen die Identität der Gegenstelle.":
    "Your keys let Zentrale access machines. Host keys verify the identity of the remote endpoint.",
  "Den öffentlichen Schlüssel auf der Fernmaschine in ~/.ssh/authorized_keys hinterlegen. Private Schlüssel bleiben in der Zentrale.":
    "Add the public key to ~/.ssh/authorized_keys on the remote machine. Private keys stay in Zentrale.",
  "Verwendet von {names}": "Used by {names}",
  "Keiner Maschine zugewiesen": "Not assigned to a machine",
  "Host-Schlüssel werden beim ersten Verbindungsaufbau geprüft. Hier lassen sich vorhandene Vertrauensbeziehungen einsehen und entziehen.":
    "Host keys are checked when connecting for the first time. Review or revoke existing trust here.",
  "Vertrauenswürdiger Host": "Trusted host",
  "Maschinen verwalten": "Manage machines",
  "Den Schlüssel mit einer vertrauenswürdigen Quelle vergleichen, bevor du diesem Host vertraust.":
    "Compare this key with a trusted source before trusting the host.",
  "Keine passenden Modelle": "No matching models",
  "Tokens Kontext": "context tokens",
  Standardmodelle: "Default models",
  "Neue Agenten verwenden das Hauptmodell für Aufgaben und den Auto-Approver für Freigaben. Bestehende Agenten bleiben unverändert.":
    "New agents use the main model for tasks and the auto-approver for permissions. Existing agents keep their models.",
  "Bearbeitet die Aufgabe": "Works on the task",
  "Prüft Aktionen und Zugriffe": "Reviews actions and access",
  Ändern: "Change",
  Verwerfen: "Discard",
  "Nicht gespeicherte Änderungen": "Unsaved changes",
  "Auto-Approver auswählen": "Choose auto-approver",
  "Verbinde einen Zugang, entdecke seine Modelle und wähle die Modelle für deine Agenten.":
    "Connect an account, explore its models and choose models for your agents.",
  "Standardmodelle ändern": "Change default models",
  "Provider-Zugänge": "Provider accounts",
  "Modelle von {name}": "Models from {name}",
  "Zugang konfigurieren": "Configure access",
  "Diesen Provider verbinden, um verfügbare Modelle abzurufen.":
    "Connect this provider to discover its available models.",
  "Der Schlüssel wird gespeichert und nicht wieder angezeigt.":
    "The key is stored and will not be shown again.",
  "Erweiterte Einstellungen": "Advanced settings",
  "Nach dem Speichern startet die Anmeldung. Anschließend werden die verfügbaren Modelle automatisch geladen.":
    "Sign-in starts after saving. Available models are then loaded automatically.",
  "Mit einem API-Schlüssel des Providers verbinden.":
    "Connect with a provider API key.",
  "Im Browser anmelden. Hier wird kein API-Schlüssel benötigt.":
    "Sign in using your browser. No API key is needed here.",
  "ChatGPT-Konto": "ChatGPT account",
  "OpenRouter-Konto": "OpenRouter account",
  "Diesen Code auf der Anmeldeseite eingeben. Die Zentrale erkennt die Anmeldung automatisch.":
    "Enter this code on the sign-in page. Zentrale detects completion automatically.",
  "Code kopieren": "Copy code",
  "Code gültig bis {time}": "Code valid until {time}",
  "Provider verbunden": "Provider connected",
  "Anmeldung erneut starten": "Restart sign-in",
});

Object.assign(english, {
  "Standardmodelle auswählen": "Choose default models",
  "Wähle zuerst die Standardmodelle für Aufgaben und Freigaben.":
    "First choose the default models for tasks and approvals.",
});

Object.assign(english, {
  "Provider-Zugang": "Provider account",
  "Modelle und verbundene Dienste für deine Projekte.":
    "Models and connected services for your projects.",
  "Verbinde GitHub, um auf private Repositorys zuzugreifen.":
    "Connect GitHub to access private repositories.",
  "SSH-Zugänge und Ausführungsumgebungen für deine Projekte.":
    "SSH connections and execution environments for your projects.",
  "GitHub-Token": "GitHub token",
  "USD / 1 Mio.": "USD / 1M",
  Preise: "Pricing",
  Aktualisieren: "Refresh",
});

Object.assign(english, {
  "Zentrale einrichten": "Set up Zentrale",
  "Einrichtung abschließen": "Complete setup",
  "Standard-Identität für Commits": "Default commit identity",
  "Name für Commits": "Commit name",
  "E-Mail für Commits": "Commit email",
  "z. B. Entwicklungsteam": "e.g. Development team",
  "Agenten verwenden diesen Namen und diese E-Mail als Autor und Committer. Projekte können eine eigene Identität festlegen.":
    "Agents use this name and email as the author and committer. Projects can override this identity.",
  "Commit-Identität speichern": "Save commit identity",
  "Commit-Name (optional)": "Commit name (optional)",
  "Commit-E-Mail (optional)": "Commit email (optional)",
  "Beide Felder leer lassen, um die globale Commit-Identität zu verwenden.":
    "Leave both fields empty to use the global commit identity.",
  "VS Code öffnet sich in einem eigenen Tab. Die Zentrale stellt die Oberfläche bereit. Terminal und Extensions verwenden die Umgebung des gewählten Agenten, einschließlich seiner Fedora-MicroVM.":
    "VS Code opens in its own tab. Zentrale hosts the interface. Terminals and extensions use the selected agent's environment, including its Fedora MicroVM.",
});

Object.assign(germanErrors, {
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
});

Object.assign(english, {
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
  "Allgemeine Einstellungen": "General settings",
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
  "Zuerst Modellfreigaben festlegen.": "Set up model presets first.",
  "Bisherige Standards gelten, bis du die Freigaben speicherst.":
    "Existing defaults remain in use until you save model presets.",
  "Globaler Standard": "Global default",
  "Nicht festgelegt": "Not set",
  "Ein Admin muss zuerst Standardmodelle für Projekte festlegen.":
    "An administrator must set default models for projects first.",
  Maschinenfreigaben: "Machine access",
  "Freigaben gelten für neue Projekte und den Wechsel des Arbeitsorts. Bestehende Projekte bleiben unverändert.":
    "Grants apply to new projects and moves. Existing projects remain unchanged.",
  "Keine Maschinen oder Pools eingerichtet.":
    "No machines or pools are configured.",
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
});

Object.assign(germanErrors, {
  "conversation name must contain 1–200 characters without line breaks":
    "Einen Namen mit 1–200 Zeichen ohne Zeilenumbrüche eingeben.",
  "stop the agent before renaming the conversation":
    "Den Agenten vor dem Umbenennen der Unterhaltung stoppen.",
});

Object.assign(english, {
  "Unterhaltung wird erstellt …": "Creating conversation …",
});

Object.assign(english, {
  "Einstellungen öffnen": "Open settings",
  Seitenleiste: "Sidebar",
  "Agentendetails für {model}": "Agent details for {model}",
});

Object.assign(english, {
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
});

Object.assign(english, {});

Object.assign(germanErrors, {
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
});

Object.assign(english, {
  "Eigene Schlüssel erlauben den Zugriff auf Maschinen und Repositories. Jeder Schlüssel hat einen eigenen Zweck.":
    "Keys allow access to machines and repositories. Each key has a dedicated purpose.",
  "Maschinenschlüssel gehören in ~/.ssh/authorized_keys. Repo-Schlüssel werden automatisch als Deploy-Keys hinterlegt. Private Schlüssel bleiben in der Zentrale.":
    "Machine keys belong in ~/.ssh/authorized_keys. Repository keys are registered automatically as deploy keys. Private keys stay in Zentrale.",
  "ECDSA für ältere Server": "ECDSA for older servers",
  "Der Standardschlüssel verwendet ML-DSA-44 + Ed25519 und benötigt OpenSSH 10.6 oder einen kompatiblen SSH-Server.":
    "The default key uses ML-DSA-44 + Ed25519 and requires OpenSSH 10.6 or a compatible SSH server.",
  "Gefundene Werkzeuge": "Discovered tools",
  "Terminal in der VM öffnen": "Open terminal in VM",
  "Terminal wird geladen …": "Loading terminal …",
  "Terminal konnte nicht geladen werden.": "Could not load the terminal.",
  "Seite neu laden": "Reload page",
  "Ein Teil der Anwendung konnte nicht geladen werden.":
    "Part of the app could not be loaded.",
  "VM-Terminal": "VM terminal",
  Verbunden: "Connected",
  "Verbindung fehlgeschlagen": "Connection failed",
  "Terminal-Ein- und Ausgabe": "Terminal input and output",
  "Terminal-Eingabe": "Terminal input",
  "VM und Terminal werden gestartet …": "Starting VM and terminal …",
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
  "GitHub-Ergebnis": "GitHub result",
  Einträge: "Entries",
  "Vollständige API-Antwort": "Full API response",
  "Keine Antwortdaten": "No response data",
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
  "Stopp angefordert.": "Stop requested.",
});
