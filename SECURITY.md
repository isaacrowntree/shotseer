# Security Policy

## Reporting a vulnerability

Please report security issues **privately** through GitHub Security Advisories:
[Report a vulnerability](https://github.com/isaacrowntree/shotseer/security/advisories/new).

Don't open a public issue for anything security-sensitive. You can expect a first reply within a week. If that
link doesn't offer a form, open an issue asking for a private contact, without any details of the problem.

## Supported versions

Only the latest release gets security fixes. There is no support commitment before 1.0.

## Threat model

shotseer runs on your own computers, over your own photos.

- **Cards and files are untrusted input.** RAW, JPEG, DNG, JPEG XL and MP4 headers are parsed by shotseer's own
  bounded parsers (every size, offset and tag count is checked); video frames are decoded by ffmpeg.
- **Sync** (main library ⇄ travel computer) listens on port 47821 on the local network. Pairing is SPAKE2 over a
  6-digit code (5 tries per code); afterwards every request and answer is signed with the shared secret (device,
  time, nonce, body hash), so another device on the network can at most relay. **File contents are not
  encrypted**: sync on networks you trust.
- **Tethered shooting** runs an FTP server ([libunftp](https://github.com/bolcom/libunftp)) on port 2121 while it's
  switched on. Like any camera FTP without TLS, the user name and password cross the network in the clear.
  The one login can only upload into a hidden incoming folder (nothing can be downloaded back), repeated wrong
  passwords lock that login for five minutes, only passive mode is offered (the server never connects out),
  and a data connection is accepted only from the address that logged in. Switch it off when you're not
  shooting on a network you trust.
- **Components are downloaded** (ffmpeg, ONNX Runtime, SigLIP 2 and face models) from their publishers (GitHub,
  PyPI, Hugging Face, osxexperts.net) and checked against the SHA-256 they publish before use.
- **Lightroom.** shotseer reads and, for `merge` and `exports-reorg`, writes a Lightroom Classic catalog (after
  backing it up). XMP sidecars are merged, never replaced, and written atomically.
- **`shotseer://` links and "Open in Shotseer"** accept only local paths, never network shares.
