# Your library on your phone

Siftshot can show your library on your phone, at home or anywhere. It opens on your whole library as one
timeline, newest first, like the Photos app, with days, collections and search a tap away; then share pictures
and clips through the phone's own share sheet: Instagram Stories, Feed and Reels, WhatsApp, AirDrop, Messages or
Save to Photos. Nothing to install from an App Store: it's a web app you add to the home screen.

## How the phone reaches it

Settings › Phone › *How the phone reaches it*:

| Choice | The phone opens | Works |
|---|---|---|
| **Automatic** (recommended) | `https://siftshot-<id>.zackdesign.biz`, through Cloudflare | Anywhere: other Wi-Fi, mobile data, with **WARP (1.1.1.1) on**, on hotel or venue Wi-Fi that keeps devices apart. Falls back to the same-Wi-Fi address while Cloudflare can't be reached. |
| **Anywhere (Cloudflare Tunnel)** | `https://siftshot-<id>.zackdesign.biz` | Anywhere, as above. Both need the internet. |
| **On this network** | `https://<id>.siftshot.zackdesign.biz:47822` | Only on the same Wi-Fi as the computer, and not with WARP on. Pictures never leave the network. |

The first time you choose Automatic or Anywhere, Siftshot downloads **cloudflared** (Cloudflare's tunnel
connector, about 20 MB) and runs it while the phone library is on. It stops when you switch the phone library off
or quit Siftshot.

## Connect a phone

1. **Turn it on.** On the computer, open Siftshot › Settings › Phone and tick *Browse and share this library from
   a phone*, and choose how the phone reaches it (Automatic is best). You can also use the menu bar or tray icon's
   **Phone Library** item. The first time takes up to a minute, while Siftshot sets up its address (and, for this
   network, gets its certificate). Settings says *Serving at https://…* when it's ready.
2. **Pair the phone.** Choose **Pair a phone…**. Point the phone's camera at the QR code and open the link. The
   phone is paired. The code works once, for 10 minutes. If the camera can't scan it, open the address shown and
   type the code.
3. **Add it to the home screen.** In Safari, tap Share › **Add to Home Screen**. It opens full screen like an app.
   If it asks for a code when you first open it from the home screen (the home screen app keeps its own storage),
   choose Pair a phone… again on the computer and type the new code.

The computer must be awake with Siftshot open (it can sit in the menu bar or tray). On this network, both must be
on the same Wi-Fi; through Cloudflare, both just need the internet.

A phone paired under one address and then given the other (you switched modes) pairs once more: the home-screen app
keeps its sign-in per address.

## Browse

- **Library** is every photo and clip, newest first, with the day over each group. Pinch to make the pictures
  bigger or smaller (2 to 7 across). Drag the handle on the right edge to jump to a month.
- **Picks or All.** The phone shows your **picks** only, everywhere (the library, days, collections, search),
  until you tap **All** at the top. It remembers your choice on that phone.
- **Days**, **Collections** and **Search** are the tabs at the bottom. Swipe from the left edge, or tap ‹, to go
  back; the library keeps its place.
- **Offline.** The app still opens from the phone when the computer can't be reached (asleep, another network,
  the tunnel down) and says so; pictures seen lately still show. It loads again by itself when the connection
  comes back.
- **Updates.** When Siftshot on the computer is updated, the phone says *Siftshot on this phone was updated* with a
  **Reload** button.

## Share

- **One photo.** Open a photo and tap **Share**, then pick Instagram, and in Instagram, Feed, Story, Reel or
  Message. The picture is prepared as soon as the photo opens, so the share sheet appears at once.
- **Several.** Tap **Select**, then tap up to ten shots (or drag sideways across them), then **Share**. In the
  library you can pick from different days.
- **Size.** The ⚙︎ button sets the size: **2048 px** (the default, what Instagram keeps anyway) or **full size**.
- **Watermark.** In the same place, *Add my watermark* lays the watermarks you switched on in Settings ›
  Watermarks. It's off by default.
- **What goes with a picture.** Shared pictures carry your edit, the camera and the time it was taken, but never the
  place: Instagram would publish it.
- **Clips** go as they are. Very large clips ask before they're fetched, because the phone holds the whole file
  while sharing.

The phone can look but not change anything: flags, stars and labels are shown, never set, from the phone.

## Privacy and safety

- **Always in sight.** While it's on, a badge in the window's title bar (at the top of the sidebar on Linux) says
  where it can be reached from: **This network**, or **Online** in green when a phone anywhere on the internet can
  open it; **Phone: problem** in orange when the tunnel is down, its connector keeps restarting or the DNS broker
  can't be reached. It follows what Siftshot is actually serving, not just the switch. Click it (or
  Ctrl+Shift+L, ⇧⌘L on a Mac) for the mode, the address, how many phones are paired, a big **Turn off / Turn on**
  switch, **Pair a phone…**, and what else is using the internet right now (live publishing, a download). Turning
  it off stops serving at once, the tunnel too; paired phones stay paired. The tray and menu bar icon's
  **Phone Library** item says the same (a dot on the icon while it's online, a ring for a problem).
- **Off until you turn it on**, and only the phones you pair can see anything. Each phone has its own key, and
  Settings › Phone lists them with **Revoke**. A revoked phone can't open the library, or any picture it saw, until
  it's paired again.
- **On this network, your pictures stay on your network.** The phone talks straight to the computer, so it's fast
  and nothing is uploaded anywhere. Each computer gets a name like `k3j9x2qa.siftshot.zackdesign.biz` with a
  normal HTTPS certificate. The name points at your computer's address on your home network (for example
  192.168.1.20): anyone can look it up, but on its own it reaches nothing.
- **Through Cloudflare** (Automatic, Anywhere), the address `siftshot-k3j9x2qa.zackdesign.biz` can be opened
  from anywhere, but it's only the front door: without pairing, a visitor sees an empty app that asks for a code.
  Only the phones you pair, with a code shown on your own screen, can list or open anything. Pictures pass through
  Cloudflare on the way (encrypted to and from Cloudflare, like any HTTPS site behind it), and are never stored
  there.

## Switching off, and forgetting this computer

- **Off** (the switch, the tray, `siftshot mobile off`) stops serving at once, but keeps the address, the tunnel and
  the paired phones, so switching on again works straight away at the same address, and the phones' home-screen
  apps carry on.
- **Kept while in use.** While the phone library is on, Siftshot tells Cloudflare at least once a day that it's still
  in use. A computer not heard from for **30 days** (left off, gone, or wiped) has its address and tunnel removed at
  Cloudflare by themselves. Switching on after that sets them up again.
- **Forget this computer…** (Settings › Phone, at the bottom; `siftshot mobile forget`) takes everything away now: it
  switches the phone library off, removes the tunnel and the address at Cloudflare, revokes every phone, deletes the
  tunnel token, signing key, certificate and Let's Encrypt account from this computer, and makes a new address for
  next time. Use it before you sell or wipe the computer, or to start again from scratch. If Cloudflare can't be
  reached at that moment, everything on the computer is still done, and Siftshot finishes the Cloudflare part by
  itself when it next starts or comes online (Settings › Phone says so until then).

## When it doesn't connect

- **With WARP on, or on hotel or venue Wi-Fi**, use Automatic or Anywhere: on this network the phone can't reach
  the computer there (WARP can't reach addresses inside the network, and such Wi-Fi keeps devices apart).
- **"Anywhere isn't available for this install".** The DNS broker gives tunnels only to installs the owner has
  enabled (`TUNNEL_INSTALLS`, services/dns-broker/README.md). Automatic stays on this network until then.
- **"Connecting to Cloudflare…" doesn't end.** The computer may be offline, or a firewall may block cloudflared's
  outgoing connections (port 7844, QUIC or TCP). Settings shows cloudflared's last error.

- **"Safari can't find the server", but it works on the computer.** Some routers block names that point at
  addresses inside your network (DNS-rebinding protection). Settings › Phone says *this network's DNS doesn't find
  the name* when Siftshot notices. Either allow `zackdesign.biz` in the router's rebinding protection (on dnsmasq,
  OpenWrt and pfSense, a "rebind domain" exception; on a Fritz!Box, "DNS rebind protection" exceptions), or set
  the phone's DNS to 1.1.1.1 for that Wi-Fi: Settings › Wi-Fi › ⓘ › Configure DNS › Manual.
- **"Can't reach the computer".** Check that Siftshot is open and Phone is on, and that the phone is on the same Wi-Fi
  and not on mobile data or a guest network.
- **The page asks for a code again.** The phone was revoked, or its storage was cleared. Pair it again. A revoke
  also clears the pictures the phone kept.
- **"No picks yet".** The phone shows picks only until you tap **All**. Pick photos in Siftshot on the computer
  (P), and they appear on the phone at once.
- **A firewall prompt on the Mac.** Allow Siftshot to accept incoming connections.

## For scripts and agents

```sh
siftshot mobile status --json    # on/off, the mode, the addresses, the certificate, paired phones, the tunnel
siftshot mobile on [--mode auto|tunnel|lan] | off   # the same switch and choice as Settings
siftshot mobile pair             # a QR code and code in the terminal (once, for 10 minutes)
siftshot mobile qr               # the QR code again
siftshot mobile revoke <name-or-id> | --all
siftshot mobile forget [--yes] [--dry-run]   # Forget this computer (below)
```

## Owner's setup for tunnel mode (once)

1. Deploy the broker with tunnel mode (services/dns-broker/README.md): the `CF_TUNNEL_TOKEN` secret, `ACCOUNT_ID`, and
   the install id in `TUNNEL_INSTALLS` (`siftshot mobile status --json` shows it in `lan_url`: the first label).
2. On the Mac: Settings › Phone › **Automatic**, or `siftshot mobile on --mode auto`. Wait for *Serving at
   https://siftshot-<id>.zackdesign.biz (from anywhere)…* (cloudflared downloads the first time).
3. **Pair a phone…** again (the QR code now carries the tunnel's address), open it on the iPhone with WARP on, and
   Add to Home Screen. Remove the old home-screen icon for the `…siftshot.zackdesign.biz:47822` address.
