# 0008. Tethering's FTP server is libunftp

Accepted, 2026-11-26

## Context

Cameras hand over each shot with their built-in FTP transfer (`src/tether.rs`). shotseer first had its own small
FTP server (about 400 lines). Every camera brand's FTP client behaves a little differently, and a protocol
implementation is exactly the kind of code we'd rather not own.

## Decision

Use [libunftp](https://github.com/bolcom/libunftp) (Apache-2.0, maintained, used in production) with its
filesystem back-end (`unftp-sbe-fs`), without default features and with the `ring` TLS provider (cross-compiles to
Windows from WSL). shotseer keeps only what is specific to cameras:

- `CameraFs` wraps the filesystem back-end: changing into a folder creates it (cameras CWD into their upload
  folder without always making it), uploads are stored flat by file name (shots are filed by date, and libunftp
  reports a finished upload by the name the client sent), and downloads are refused.
- Uploads land in `<staging>/.incoming` and move into staging when libunftp reports the STOR complete
  (`DataListener`), so the importer never sees half a file; `.incoming` is cleared at start.
- One login from Settings (`Authenticator`), refused while the switch is off; libunftp's failed-logins policy
  locks a user and address after three wrong passwords for five minutes.
- Passive mode only: libunftp's active mode connects wherever a client's PORT says. libunftp accepts a data
  connection only from the address that logged in.

## Consequences

- tokio is now a dependency of the library (the app already shipped it).
- A device racing the camera for its passive port can't inject data, but can make that one transfer fail; the
  camera sends again. `tests/tether.rs` covers this.
- FTPS becomes possible (libunftp supports it) for cameras that can't turn TLS off; not wired up yet.
