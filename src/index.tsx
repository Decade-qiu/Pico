/* @refresh reload */
import { render } from "solid-js/web";
import { App } from "./App";
import { startAppearanceRuntime } from "./stores/appearanceStore";
import "./styles/app.css";

startAppearanceRuntime();

const root = document.getElementById("root");
if (root) {
  render(() => <App />, root);
}
