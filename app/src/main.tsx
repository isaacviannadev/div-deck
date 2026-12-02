import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { Hud, Peek } from "./peek";

import { api } from "./api";

// the window's errors land in the app log (divdeck.log), so a blank window can be diagnosed
window.addEventListener("error", (e) => api.uiLog(`error ${e.message} @ ${e.filename}:${e.lineno}`));
window.addEventListener("unhandledrejection", (e) => api.uiLog(`rejection ${String((e as PromiseRejectionEvent).reason)}`));

// one bundle, three windows: the app, the menu-bar panel (?view=peek) and the profile heads-up (?view=hud)
const view = new URLSearchParams(window.location.search).get("view");
if (view === "peek" || view === "hud") document.documentElement.classList.add("peek-view");

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    {view === "peek" ? <Peek /> : view === "hud" ? <Hud /> : <App />}
  </React.StrictMode>,
);
