import "./phone.css";
import { mount } from "svelte";
import App from "./App.svelte";
import { start } from "./pwa.svelte";

// The app restores its own scroll positions (each tab and view keeps its own).
if ("scrollRestoration" in history) history.scrollRestoration = "manual";
start();
mount(App, { target: document.getElementById("app")! });
