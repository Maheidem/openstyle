import { createRoot } from "react-dom/client";
import { OVERLAY_CSS, ReviewOverlay } from "./ReviewOverlay";
import { installReviewWindowApi } from "./window-api-shim";

// 1. Synchronous install BEFORE any renderer module executes (`dashboard.tsx:40,70`).
installReviewWindowApi();

// 2. Mount the isolated Shadow DOM review & annotation layer once the body exists.
function mountReviewOverlay(): void {
  if (document.getElementById("openstyle-review-host")) return;
  const host = document.createElement("div");
  host.id = "openstyle-review-host";
  // Explicit `pointer-events: auto` on the host's interactive descendants
  // survives Radix modal Dialog setting `body { pointer-events: none }`.
  host.style.position = "fixed";
  host.style.inset = "0";
  host.style.zIndex = "2147483640";
  host.style.pointerEvents = "none";
  document.documentElement.appendChild(host);

  const shadow = host.attachShadow({ mode: "open" });
  const style = document.createElement("style");
  style.textContent = OVERLAY_CSS;
  shadow.appendChild(style);

  const mountNode = document.createElement("div");
  shadow.appendChild(mountNode);
  createRoot(mountNode).render(<ReviewOverlay hostEl={host} />);
}

if (document.readyState === "loading") {
  document.addEventListener("DOMContentLoaded", mountReviewOverlay, {
    once: true,
  });
} else {
  mountReviewOverlay();
}
