/* @refresh reload */
import { render } from "solid-js/web";
import { App } from "./App";
import { AboutView } from "./components/common/AboutView";
import { startAppearanceRuntime } from "./stores/appearanceStore";
import "./styles/app.css";

startAppearanceRuntime();

const isAboutView =
  typeof window !== "undefined" &&
  new URLSearchParams(window.location.search).get("view") === "about";

const root = document.getElementById("root");
if (root) {
  render(() => (isAboutView ? <AboutView /> : <App />), root);
}
