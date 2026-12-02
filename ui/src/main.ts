import "./app.css";
import { mount } from "svelte";
import App from "./App.svelte";
import { themeStore } from "./lib/theme.svelte";

themeStore.init();

const app = mount(App, {
  target: document.getElementById("app")!,
});

export default app;
