import "./globals.css";
import "./fonts.css";

import { ErrorBoundary } from "@renderer/components/error-boundary";
import { TooltipProvider } from "@renderer/components/ui/tooltip";
import i18n, { initI18n } from "@renderer/i18n";
import { initApiBase } from "@renderer/lib/api";
import { createQueryClient, settingsQueryOptions } from "@renderer/lib/query";
import {
  installGlobalErrorHandlers,
  reportError,
} from "@renderer/lib/report-error";
import HistoryPage from "@renderer/pages/history";
import HomePage from "@renderer/pages/home";
import NotFoundPage from "@renderer/pages/not-found";
import AppShell from "@renderer/shell";
import { QueryClientProvider } from "@tanstack/react-query";
import { ThemeProvider } from "next-themes";
import { lazy, StrictMode, Suspense } from "react";
import { createRoot } from "react-dom/client";
import { I18nextProvider } from "react-i18next";
import { BrowserRouter, Navigate, Outlet, Route, Routes } from "react-router";

// Route-level code splitting: the landing route (Today), the app shell, and the
// tiny not-found page load eagerly; every other page is lazy so the initial
// bundle stays small and each page's chunk loads on navigation.
const OnboardingPage = lazy(() => import("@renderer/onboarding"));
const HelpPage = lazy(() => import("@renderer/pages/help"));
const ImportPage = lazy(() => import("@renderer/pages/import"));
const ModelsPage = lazy(() => import("@renderer/pages/models"));
const AskPage = lazy(() => import("@renderer/pages/ask"));
const PeoplePage = lazy(() => import("@renderer/pages/people"));
const MeetingsPage = lazy(() => import("@renderer/pages/meetings"));
const SettingsPage = lazy(() => import("@renderer/pages/settings"));
const TonePage = lazy(() => import("@renderer/pages/tone"));
const VocabularyPage = lazy(() => import("@renderer/pages/vocabulary"));

const queryClient = createQueryClient();
// An agent changed data through MCP (specs/mcp.md 6.3). The default
// staleTime is one hour, so read every query again.
window.api?.onDataChanged(() => {
  void queryClient.invalidateQueries();
});

// Neutral fallback while a route chunk loads — pages render their own loading
// states, so this only shows for the brief chunk fetch.
function RouteFallback(): React.JSX.Element {
  return <div className="min-h-0 flex-1" />;
}

function PagePad(): React.JSX.Element {
  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <Outlet />
    </div>
  );
}

// Funnel uncaught renderer errors into the server's diagnostic log (see
// report-error.ts) so crashes are captured without a separate error-reporting
// SDK.
installGlobalErrorHandlers();

// Resolve the server base, then warm the auth-independent content queries. The
// content subtree (AppShell + pages) only mounts once auth resolves, so its
// queries would otherwise wait for GET /api/auth/status before even starting —
// serializing the whole panel behind auth. Prefetching here races the auth
// check, so settings is cached or in-flight by the time the subtree mounts.
// Failures are swallowed — the real useQuery hooks retry on mount.
// A failed port lookup is tried again by the next request.
void initApiBase()
  .then(() => {
    void queryClient.prefetchQuery(settingsQueryOptions());
  })
  .catch(() => {});

// Opt into the translucent "glass" surfaces only on macOS, where the window is
// transparent and backed by native vibrancy. On other platforms the window
// stays opaque, so surfaces remain solid (see globals.css). Set synchronously
// before the first paint to avoid a flash of the wrong background.
if (window.api?.platform === "darwin") {
  document.documentElement.classList.add("glass");
}

function mount(): void {
  createRoot(document.getElementById("root")!).render(
    <StrictMode>
      <ErrorBoundary>
        <I18nextProvider i18n={i18n}>
          <BrowserRouter>
            <ThemeProvider
              attribute="class"
              defaultTheme="system"
              enableSystem
              disableTransitionOnChange
            >
              <QueryClientProvider client={queryClient}>
                <TooltipProvider>
                  <Suspense fallback={<RouteFallback />}>
                    <Routes>
                      <Route
                        path="/"
                        element={<Navigate to="/home" replace />}
                      />
                      <Route path="/onboarding" element={<OnboardingPage />} />

                      <Route element={<AppShell />}>
                        <Route path="/home" element={<HomePage />} />
                        <Route path="/today" element={<HistoryPage />} />
                        <Route element={<PagePad />}>
                          <Route path="/meetings" element={<MeetingsPage />} />
                          <Route path="/ask" element={<AskPage />} />
                          <Route path="/people" element={<PeoplePage />} />
                          <Route path="/import" element={<ImportPage />} />
                          <Route path="/settings" element={<SettingsPage />} />
                          <Route
                            path="/settings/general"
                            element={<Navigate to="/settings" replace />}
                          />
                          <Route
                            path="/settings/models"
                            element={<ModelsPage />}
                          />
                          <Route
                            path="/settings/vocabulary"
                            element={<VocabularyPage />}
                          />
                          <Route
                            path="/settings/formats"
                            element={<Navigate to="/settings/tone" replace />}
                          />
                          <Route path="/settings/tone" element={<TonePage />} />
                          <Route
                            path="/settings/history"
                            element={<Navigate to="/today" replace />}
                          />
                          <Route path="/help" element={<HelpPage />} />
                          <Route
                            path="/settings/permissions"
                            element={<Navigate to="/settings" replace />}
                          />
                        </Route>
                      </Route>

                      <Route path="*" element={<NotFoundPage />} />
                    </Routes>
                  </Suspense>
                </TooltipProvider>
              </QueryClientProvider>
            </ThemeProvider>
          </BrowserRouter>
        </I18nextProvider>
      </ErrorBoundary>
    </StrictMode>,
  );
}

// Load the active language (and the `en` fallback) before the first paint so
// the UI renders translated immediately. Locale files are no longer bundled
// into the initial chunk — they load on demand per language. If loading fails
// we still mount (i18next falls back to raw keys) rather than leave a blank
// window.
void initI18n()
  .catch((err) => {
    reportError(err, { scope: "initI18n" });
  })
  .finally(mount);
