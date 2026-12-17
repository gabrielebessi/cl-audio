# cl-audio

App macOS (Rust, nessun framework UI) nella barra dei menu: registra le riunioni Teams, trascrive in locale e usa `claude -p` per riassunto, attività e progetto. Setup e uso in README.md.

## Flusso e moduli (`src/`)

- `tray.rs`: menu bar (tao + tray-icon): clic sinistro apre l'overlay, clic destro il menu; comandi verso il controller.
- `controller.rs`: macchina a stati Idle / Declined / Recording; ogni 2 s guarda se Teams usa il microfono (`coreaudio.rs`), chiude dopo 30 s di rilascio.
- `coreaudio.rs`: processi audio di Core Audio, microfono usato da Teams, process tap privato sull'output di Teams.
- `recorder.rs`: due WAV mono in `_In lavorazione/<data ora>/` (`mic.wav` = utente, `teams.wav` = partecipanti).
- `live.rs`: durante la registrazione trascrive ogni minuto l'audio nuovo (`trascrizione-live.md`, senza separare le voci) e ogni 4 minuti, o su «Aggiorna ora», aggiorna le attività con `claude -p` (`attivita-live.json`); `pipeline.rs` passa la lista all'analisi finale e cancella i file live prima di archiviare.
- `todo.rs`: lista delle attività live. Le voci dell'utente (`mine`) Claude non le cambia: propone (`proposal`), e l'utente tiene, accetta o fa unire; le eliminate restano come `deleted` perché Claude non le riproponga.
- `overlay.rs` + `assets/overlay.html`: finestra wry sempre in primo piano, esclusa dalla condivisione schermo; la pagina parla con l'app via schema `cla://` (`/state`, `/transcript`, `/edit`, `/refresh`, `/stop`).
- `pipeline.rs`: transcribe → analyze → archive; ogni passo è ripetibile sulla stessa cartella (Rielabora).
- `transcribe.rs` (whisper-cli + VAD, ffmpeg) e `diarize.rs` (sherpa-onnx, solo traccia Teams → "Voce N").
- `projects.rs`: clienti (con più progetti) da `clienti.json`; se `sync_command` è impostato lo lancia con `claude -p` una volta al giorno o dal menu. Apre il file in VS Code se c'è, altrimenti nell'editor di testo predefinito; accetta le virgolette curve di TextEdit. `analyze.rs`: prompt + JSON schema, cliente/progetto dall'elenco, nomi delle voci da Outlook.
- `archive.rs`: Markdown, conferma progetto, spostamento in `<root>/<cliente>/`.
- `dialogs.rs` (osascript: domanda, scelta progetto, scelta cartella), `notifications.rs` (UNUserNotificationCenter, clic → Finder).
- `config.rs`: percorsi, costanti, impostazioni (`~/Library/Application Support/cl-audio/settings.json`: `meetings_root`, `company`, `sync_command`, `claude_analysis`: se `false` niente `claude -p` né durante né dopo la riunione).

## Regole

- `claude -p` usa il login dell'utente: mai `--bare` (ignora il login), mai chiavi API. Gli strumenti sono ristretti con `--tools ToolSearch` e `--allowedTools`: solo lettura (progetti, ricerca calendario).
- Nessun sistema aziendale nel codice: nomi di azienda, gestionale e connettori privati stanno nelle impostazioni o nel comando di sincronizzazione (per Dieffetech la skill privata `cl-audio-sync` del plugin `dieffetech-common`).
- I connettori claude.ai possono essere ancora in connessione all'avvio di `claude -p`: i prompt fanno caricare i tool con ToolSearch, che li aspetta.
- Testi per l'utente, prompt e Markdown generati in italiano; codice e commenti in inglese.
- I permessi macOS (microfono, audio di sistema, notifiche) valgono solo per l'app in bundle: prova le modifiche con `./bundle.sh`, non col binario nudo. Il bundle è firmato ad hoc, quindi ogni build richiede di nuovo i permessi.
- Le icone si generano con `python3 assets/make_icon.py` (Pillow); non modificare a mano `*.rgba` e `AppIcon.icns`.
- Niente dati reali nel repo: nomi di clienti, trascrizioni e riunioni restano nella cartella delle riunioni.

## Verifica

```bash
cargo clippy --release          # deve essere pulito
./bundle.sh                     # build, installazione, avvio al login
~/Applications/cl-audio.app/Contents/MacOS/cl-audio probe
```

Non ci sono test automatici: una modifica a registrazione o rilevamento si prova con una chiamata Teams vera (anche "Riunione immediata" da soli), una all'elaborazione con `cl-audio process <cartella>` su una registrazione di prova.
