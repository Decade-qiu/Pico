/* @refresh reload */
import { createEffect } from "solid-js";
import { render } from "solid-js/web";
import { locale } from "./i18n";
import { App, prepareMainWindow } from "./App";
import { AboutView } from "./components/common/AboutView";
import { startAppearanceRuntime } from "./stores/appearanceStore";
import "./styles/app.css";

startAppearanceRuntime();

const isAboutView =
  typeof window !== "undefined" &&
  new URLSearchParams(window.location.search).get("view") === "about";

const root = document.getElementById("root");
if (root) {
  if (isAboutView) {
    document.documentElement.lang = window.__PICO_ABOUT__?.lang === "en" ? "en" : "zh-CN";
    render(() => <AboutView />, root);
  } else {
    void prepareMainWindow().catch(() => undefined).then((session) => {
      render(() => {
        createEffect(() => {
          document.documentElement.lang = locale() === "en" ? "en" : "zh-CN";
        });
        return <App generation={session?.generation} revision={session?.revision} />;
      }, root);
    });
  }
}
