# Your library on your phone

Siftshot can show your library on a phone on the same Wi-Fi as the computer. You can browse days, collections
and search results, then share pictures and clips through the phone's own share sheet: Instagram Stories, Feed
and Reels, WhatsApp, AirDrop, Messages or Save to Photos. Nothing to install from an App Store: it's a web app you
add to the home screen.

## Connect a phone

1. **Turn it on.** On the computer, open Siftshot › Settings › Phone and tick *Browse and share this library from
   a phone on the same Wi-Fi*. You can also use the menu bar or tray icon's **Phone Library** item. The first time
   takes about a minute, while Siftshot sets up its address and gets its certificate. Settings says *Serving at
   https://…* when it's ready.
2. **Pair the phone.** Choose **Pair a phone…**. Point the phone's camera at the QR code and open the link. The
   phone is paired. The code works once, for 10 minutes. If the camera can't scan it, open the address shown and
   type the code.
3. **Add it to the home screen.** In Safari, tap Share › **Add to Home Screen**. It opens full screen like an app.
   If it asks for a code when you first open it from the home screen (the home screen app keeps its own storage),
   choose Pair a phone… again on the computer and type the new code.

The computer must be awake with Siftshot open (it can sit in the menu bar or tray), and both must be on the same
network.

## Share

- **One photo.** Open a photo and tap **Share**, then pick Instagram, and in Instagram, Feed, Story, Reel or
  Message. The picture is prepared as soon as the photo opens, so the share sheet appears at once.
- **Several.** In a day, tap **Select**, tap up to ten shots, then **Share**.
- **Size.** The ⚙︎ button sets the size: **2048 px** (the default, what Instagram keeps anyway) or **full size**.
- **Watermark.** In the same place, *Add my watermark* lays the watermarks you switched on in Settings ›
  Watermarks. It's off by default.
- **What goes with a picture.** Shared pictures carry your edit, the camera and the time it was taken, but never the
  place: Instagram would publish it.
- **Clips** go as they are. Very large clips ask before they're fetched, because the phone holds the whole file
  while sharing.

The phone can look but not change anything: flags, stars and labels are shown, never set, from the phone.

## Privacy and safety

- **Off until you turn it on**, and only the phones you pair can see anything. Each phone has its own key, and
  Settings › Phone lists them with **Revoke**. A revoked phone can't open the library, or any picture it saw, until
  it's paired again.
- **Your pictures stay on your network.** The phone talks straight to the computer, so it's fast and nothing is
  uploaded anywhere.
- **The address.** Each computer gets a name like `k3j9x2qa.siftshot.zackdesign.biz` with a normal HTTPS
  certificate, so the phone trusts it with nothing to install. The name points at your computer's address on your
  home network (for example 192.168.1.20). Anyone can look the name up, but on its own it reaches nothing: it's an
  address inside your network, and only paired phones get past the front door.

## When it doesn't connect

- **"Safari can't find the server", but it works on the computer.** Some routers block names that point at
  addresses inside your network (DNS-rebinding protection). Settings › Phone says *this network's DNS doesn't find
  the name* when Siftshot notices. Either allow `zackdesign.biz` in the router's rebinding protection (on dnsmasq,
  OpenWrt and pfSense, a "rebind domain" exception; on a Fritz!Box, "DNS rebind protection" exceptions), or set
  the phone's DNS to 1.1.1.1 for that Wi-Fi: Settings › Wi-Fi › ⓘ › Configure DNS › Manual.
- **"Can't reach the computer".** Check that Siftshot is open and Phone is on, and that the phone is on the same Wi-Fi
  and not on mobile data or a guest network.
- **The page asks for a code again.** The phone was revoked, or its storage was cleared. Pair it again.
- **A firewall prompt on the Mac.** Allow Siftshot to accept incoming connections.

## For scripts and agents

```sh
siftshot mobile status --json    # on/off, the address, the certificate, paired phones, what the app reports
siftshot mobile on | off         # the same switch as Settings
siftshot mobile pair             # a QR code and code in the terminal (once, for 10 minutes)
siftshot mobile qr               # the QR code again
siftshot mobile revoke <name-or-id> | --all
```
