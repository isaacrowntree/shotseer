// The installed app's state the page shows: a new version waiting for a reload, whether the phone
// is online, and the install offer (Rampset's ServiceWorkerRegistrar and install card, adapted).
import { type InstallRoute, installRoute } from "./logic";

interface BeforeInstallPromptEvent extends Event {
  prompt(): Promise<unknown>;
  userChoice: Promise<{ outcome: "accepted" | "dismissed" }>;
}

const DISMISSED = "shotseer.installDismissed";

export const pwa = $state({
  /** A new build took over: the page offers a reload (never forces one mid-share). */
  updated: false,
  online: typeof navigator === "undefined" ? true : navigator.onLine,
  install: null as InstallRoute,
});

let deferred: BeforeInstallPromptEvent | null = null;

export function standalone(): boolean {
  return matchMedia("(display-mode: standalone)").matches || (navigator as { standalone?: boolean }).standalone === true;
}

function dismissed(): boolean {
  try {
    return localStorage.getItem(DISMISSED) === "1";
  } catch {
    return false;
  }
}

function refreshInstall() {
  pwa.install = dismissed()
    ? null
    : installRoute({ userAgent: navigator.userAgent, maxTouchPoints: navigator.maxTouchPoints, canPrompt: !!deferred, standalone: standalone() });
}

/** "Not now", for good on this phone. */
export function dismissInstall() {
  try {
    localStorage.setItem(DISMISSED, "1");
  } catch {
    /* back next launch */
  }
  pwa.install = null;
}

/** Chromium's own install dialog (single use). */
export async function promptInstall() {
  const e = deferred;
  deferred = null;
  if (!e) return;
  await e.prompt();
  refreshInstall();
}

/** Register the service worker and listen for what the page shows. */
export function start() {
  addEventListener("online", () => (pwa.online = true));
  addEventListener("offline", () => (pwa.online = false));
  addEventListener("beforeinstallprompt", (e) => {
    e.preventDefault();
    deferred = e as BeforeInstallPromptEvent;
    refreshInstall();
  });
  addEventListener("appinstalled", () => {
    deferred = null;
    pwa.install = null;
  });
  refreshInstall();
  if (!("serviceWorker" in navigator)) return;
  // A worker already in charge means a later takeover is a new version (the first install isn't).
  const had = !!navigator.serviceWorker.controller;
  navigator.serviceWorker.addEventListener("controllerchange", () => {
    if (had) pwa.updated = true;
  });
  navigator.serviceWorker
    .register("/sw.js")
    .then((reg) => {
      // A Home Screen app is frozen and thawed, not reopened: look for a new version on return.
      document.addEventListener("visibilitychange", () => {
        if (document.visibilityState === "visible") reg.update().catch(() => {});
      });
    })
    .catch(() => {
      /* no offline copy: everything still works online */
    });
}
