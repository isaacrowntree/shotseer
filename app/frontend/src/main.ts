import "./styles/global.css";
import { mount } from "svelte";
import App from "./App.svelte";
import { platform } from "./lib/format";

// Frontend errors are collected for the UI tests (and shown at the bottom of the window).
const w = window as unknown as { __siftshotErrors: string[] };
w.__siftshotErrors = [];
addEventListener("error", (e) => w.__siftshotErrors.push(String(e.message)));
addEventListener("unhandledrejection", (e) => w.__siftshotErrors.push(String(e.reason)));
document.documentElement.classList.add(platform);

mount(App, { target: document.getElementById("app")! });
