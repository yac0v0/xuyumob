import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import App from "./App";
import ErrorBoundary from "./components/ErrorBoundary";
import { initRouter } from "./lib/router";
import { installGlobalErrorLogging, logInfo } from "./lib/logger";
import "./styles/tokens.css";
import "./styles/base.css";
import "./styles/shell.css";
import "./styles/forms.css";
import "./styles/chat.css";
import "./styles/social.css";
import "./styles/music.css";

installGlobalErrorLogging();
logInfo("app", "startup", {
  version: __APP_VERSION__,
  buildDate: __BUILD_DATE__,
  language: navigator.language,
  screen: `${window.screen.width}x${window.screen.height}`,
  userAgent: navigator.userAgent.slice(0, 160),
});
initRouter();

createRoot(document.getElementById("root") as HTMLElement).render(
  <StrictMode>
    <ErrorBoundary>
      <App />
    </ErrorBoundary>
  </StrictMode>,
);