import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { Hud, Peek } from "./peek";

// one bundle, three windows: the app, the menu-bar panel (?view=peek) and the profile heads-up (?view=hud)
const view = new URLSearchParams(window.location.search).get("view");
if (view === "peek" || view === "hud") document.documentElement.classList.add("peek-view");

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    {view === "peek" ? <Peek /> : view === "hud" ? <Hud /> : <App />}
  </React.StrictMode>,
);
