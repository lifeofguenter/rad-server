import "@/index.css";

import { StrictMode } from "react";
import { createRoot } from "react-dom/client";

import { App } from "@/app";
import { followSystemTheme } from "@/lib/theme";

followSystemTheme();

const root = document.getElementById("root");
if (!root) throw new Error("There is nowhere to show anything");
createRoot(root).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
