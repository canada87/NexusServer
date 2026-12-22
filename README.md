# NexusServer

The bridge between devices running [NexusMD](https://github.com/canada87/ManipulateDocuments): it keeps the *cloud notes*
so that every connected device sees and edits the same ones. No interface, no database: each note is a plain `.md` file in
one folder. A single small Rust binary, idle unless a client has a cloud note open.

## Run

```sh
echo "NEXUS_TOKEN=$(openssl rand -hex 24)" > .env   # this is the token to enter in NexusMD
docker compose up -d
```

| Variable | Default | |
|---|---|---|
| `NEXUS_TOKEN` | — | Required, at least 16 characters. Enter the same one in NexusMD. |
| `NEXUS_PORT` | `8083` | Host port (compose only) |
| `NEXUS_DATA_DIR` | `./data` | Folder of the notes. Back this up: the server keeps no history. |
| `NEXUS_LISTEN` | `0.0.0.0:8080` | Listen address (without Docker) |

Traffic is plain HTTP: use it on a LAN or a VPN such as Tailscale, or put an HTTPS reverse proxy in front.

In NexusMD: ⚙ → *Cloud server…*, enter address and token, then `+☁` creates a cloud note.

## API

Every request needs `Authorization: Bearer <token>`. A note's version is its file's mtime in milliseconds.

| Request | |
|---|---|
| `GET /notes` | `[{"name", "mtime"}]` |
| `GET /notes/{name}` | Text; version in `X-Version` |
| `PUT /notes/{name}` | Replace the version given in `X-Version`; without the header, create. Returns the new `X-Version`, or 409 if the note is no longer at that version |
| `DELETE /notes/{name}` | |

## Develop

`cargo test`. Pushing a tag `vX.Y.Z` publishes `ghcr.io/canada87/nexusserver`.
