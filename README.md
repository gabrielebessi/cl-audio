<p align="center"><img src="assets/cover.jpg" alt="cl-audio: la mascotte con le cuffie davanti a un MacBook con una chiamata Teams"></p>

# cl-audio

App nella barra dei menu del Mac che registra le riunioni Microsoft Teams e ne fa preparare a Claude riassunto e attività.

- Quando Teams apre il microfono chiede se registrare la riunione.
- Registra due tracce: il tuo microfono e l'audio dei partecipanti collegati, senza driver virtuali.
- Durante la riunione trascrive l'audio ogni minuto e aggiorna ogni 4 minuti le attività emerse fino a quel momento, in una finestra dove puoi modificarle.
- Trascrive in locale con whisper.cpp e separa le voci dei partecipanti con sherpa-onnx: l'audio non esce dal Mac.
- Con `claude -p` e il tuo account Claude (nessuna chiave API) dà un nome a chi parla, suggerisce il progetto, scrive riassunto e attività divise tra noi e cliente/terzi.
- Archivia tutto in `<cartella riunioni>/<cliente>/<data ora - titolo>/`.

## Requisiti

- Mac con Apple Silicon e macOS 14.4 o successivo (serve il Core Audio process tap).
- [Homebrew](https://brew.sh), Xcode Command Line Tools (`xcode-select --install`), Rust 1.92 o successivo (`rustup`).
- [Claude Code](https://code.claude.com) da terminale, con login a un piano Claude (Pro, Max, Team o Enterprise).
- Opzionale: il connettore Microsoft 365 sul tuo account claude.ai, per leggere dall'invito Outlook i partecipanti e dare un nome alle voci.

## Installazione

### 1. Strumenti

```bash
brew install whisper-cpp ffmpeg
```

### 2. Modelli (circa 1,7 GB)

```bash
models="$HOME/Library/Application Support/cl-audio/models"
mkdir -p "$models" && cd "$models"
curl -LO https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo.bin
curl -LO https://huggingface.co/ggml-org/whisper-vad/resolve/main/ggml-silero-v5.1.2.bin
curl -LO https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-recongition-models/wespeaker_en_voxceleb_resnet34_LM.onnx
curl -L https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-segmentation-models/sherpa-onnx-pyannote-segmentation-3-0.tar.bz2 | tar xj
```

| File | A cosa serve |
|---|---|
| `ggml-large-v3-turbo.bin` | trascrizione (whisper.cpp) |
| `ggml-silero-v5.1.2.bin` | rilevamento della voce, evita frasi perse durante i silenzi |
| `sherpa-onnx-pyannote-segmentation-3-0/` | individua i turni di parola |
| `wespeaker_en_voxceleb_resnet34_LM.onnx` | impronta della voce, per separare i partecipanti |

### 3. Login di Claude Code

```bash
claude /login
```

Scegli l'accesso con l'account Claude. Non impostare `ANTHROPIC_API_KEY`: in `claude -p` avrebbe la precedenza sul login.

### 4. Compilazione e installazione

```bash
./bundle.sh
```

Lo script compila, crea `cl-audio.app`, la installa in `~/Applications` e la fa partire a ogni accesso (`~/Library/LaunchAgents/tech.dieffe.cl-audio.plist`). Per avviarla subito:

```bash
open ~/Applications/cl-audio.app
```

### 5. Permessi

Al primo avvio, e dopo ogni nuova build, macOS chiede di consentire:

- **Microfono** e **Registrazione audio di sistema**, per le due tracce;
- **Notifiche**, per gli avvisi di fine elaborazione.

Se l'icona non compare nella barra dei menu, la barra è piena: in Impostazioni di Sistema → Barra dei menu controlla che cl-audio sia attiva, spegni le icone che non usi e trascina cl-audio verso destra tenendo premuto ⌘.

### 6. Clienti e progetti

L'app sceglie cliente e progetto della riunione da `~/Library/Application Support/cl-audio/clienti.json`. Il `name` del cliente è il nome della sua cartella nell'archivio; un cliente può avere più progetti.

```json
{
  "clients": [
    { "name": "Acme", "legal_name": "Acme Holding S.p.A.", "projects": [{ "name": "Portale clienti", "id": 12 }, { "name": "App mobile" }] },
    { "name": "Beta" }
  ]
}
```

Senza questo file le riunioni finiscono in `_Da smistare`. Si modifica dal menu «Modifica clienti e progetti…», che lo apre in Visual Studio Code se installato, altrimenti nell'editor di testo predefinito (e lo crea con un esempio da compilare), oppure lo genera un comando di sincronizzazione (vedi sotto), per esempio una skill di Claude Code che legge i progetti dal tuo gestionale. Se il file non è valido l'app lo segnala con una notifica.

### 7. Impostazioni

`~/Library/Application Support/cl-audio/settings.json`, tutte facoltative:

| Chiave | Significato |
|---|---|
| `meetings_root` | cartella delle riunioni; si cambia anche dal menu «Cambia cartella…» (predefinita `~/Riunioni`) |
| `company` | nome della tua azienda, usato nei prompt e come intestazione delle attività vostre (senza: "Noi") |
| `claude_analysis` | `false` per non usare Claude: restano trascrizione, separazione delle voci e le attività scritte a mano; niente riassunto, nomi delle voci né progetto suggerito, e il cliente lo scegli da `clienti.json`. Si cambia anche dal menu «Riassunto e attività con Claude» (predefinito `true`) |
| `sync_command` | prompt o skill di Claude Code che riscrive `clienti.json` mettendo in `updated` la data del giorno; l'app lo lancia con `claude -p` al massimo una volta al giorno, passando il percorso del file come argomento, e subito da «Sincronizza clienti ora» |

```json
{
  "company": "Acme Software",
  "sync_command": "/mio-plugin:cl-audio-sync"
}
```

## Uso

1. Entra in una riunione Teams: compare "Riunione Teams in corso. Vuoi registrarla?". Avvisa i partecipanti che registri.
2. Durante la registrazione l'icona ha un pallino rosso. Un clic sull'icona apre la finestra della riunione (clic destro: il menu), che resta sopra le altre e non compare nella condivisione schermo:
   - **Attività**: Claude le aggiorna ogni 4 minuti, o subito con «Aggiorna ora». Puoi spuntarle, modificarle con un clic, aggiungerle ed eliminarle. Quelle scritte o modificate da te sono «tue»: se Claude vuole cambiarle o toglierle mostra un confronto, e scegli tra «Tieni la mia», «Usa quella di Claude» e «Unisci» (la versione unita la confermi prima che sostituisca la tua).
   - **Trascrizione**: la bozza aggiornata ogni minuto, con te e i «Partecipanti» (le voci si separano a fine riunione).
3. Quando esci dalla riunione, dopo 30 secondi parte l'elaborazione (pochi minuti per un'ora di riunione).
4. Conferma o cambia il progetto proposto.
5. Clicca la notifica "Riunione archiviata…" per aprire la cartella nel Finder.

Ogni riunione contiene `audio.m4a`, `trascrizione.md`, `riassunto.md`, `attivita.md` e `meta.json`.

Dal menu (clic destro sull'icona):

- **Registra ora / Ferma registrazione**: per le chiamate non rilevate in automatico o le riunioni senza Teams. Una registrazione avviata così si ferma a mano; se però c'è stata una chiamata Teams, quando finisce l'app chiede se fermarla (senza risposta entro 2 minuti si ferma);
- **Apri cartella riunioni** e **Cambia cartella…** (predefinita `~/Riunioni`);
- **Riassunto e attività con Claude**: spunta da togliere per tenere solo trascrizione e audio;
- **Modifica clienti e progetti…** e **Sincronizza clienti ora**;
- **Rielabora registrazioni in sospeso**: riprende quelle rimaste in `_In lavorazione` dopo un errore.

## Risoluzione problemi

Il log è in `~/Library/Logs/cl-audio.log`. Comandi utili:

```bash
bin=~/Applications/cl-audio.app/Contents/MacOS/cl-audio
"$bin" probe            # processi audio, stato di Teams e microfono usato
"$bin" record 20        # registra 20 secondi in _In lavorazione
"$bin" process <dir>    # trascrive, analizza e archivia una cartella
"$bin" projects         # clienti e progetti (lancia la sincronizzazione se serve)
```

| Problema | Causa probabile |
|---|---|
| Manca la tua voce | eri in muto, oppure Teams usa un microfono virtuale (BlackHole, dispositivo aggregato) |
| Manca l'audio degli altri | permesso "Registrazione audio di sistema" negato |
| Riunioni sempre in `_Da smistare` | `clienti.json` mancante o vuoto, oppure sincronizzazione fallita (vedi il log) |
| Nessuna notifica | permesso negato in Impostazioni di Sistema → Notifiche |

## Limiti

- Solo macOS e solo il nuovo client Microsoft Teams (`com.microsoft.teams2`).
- Più persone nella stessa sala con un solo PC risultano una voce sola.
- Con molti partecipanti la separazione delle voci può dividere una persona in più voci.
- Se cambi microfono in Teams a metà chiamata, l'app continua a registrare quello iniziale.

## Licenza

MIT, vedi [LICENSE](LICENSE). I modelli scaricati hanno le licenze dei rispettivi progetti.
