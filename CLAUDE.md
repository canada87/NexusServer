# NexusServer

**Cos'è:** server ponte per le note cloud di [NexusMD](../ManipulateDocuments/CLAUDE.md). Nessuna interfaccia.

**Stack:** Rust, axum, un solo file `src/main.rs`. Note = file in una cartella, niente database. API e variabili in `README.md`.

**Scelte:**
- Solo le note create come cloud stanno sul server; i file locali di NexusMD non passano mai di qui (scelta dell'utente:
  una copia sul server di un file locale creerebbe due originali da riallineare).
- La versione di una nota è l'mtime del file, sempre crescente. Una PUT con versione vecchia riceve 409: mai sovrascrivere in silenzio.
- Niente storico: il recupero passa dal backup della VM.
- Header `X-Version` e non `ETag`, perché nginx con gzip modifica gli ETag.
- I client interrogano `GET /notes` ogni 3 s solo se hanno una nota cloud aperta.

**Comandi:** `cargo test`; in locale `NEXUS_TOKEN=... cargo run`. Deploy: vedi [HomeLab](../HomeLab/CLAUDE.md).
