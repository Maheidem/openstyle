import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@renderer/components/ui/alert-dialog";
import { Button } from "@renderer/components/ui/button";
import { cn } from "@renderer/lib/utils";
import { Download } from "lucide-react";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";

export function UpdateBanner({
  className,
}: {
  className?: string;
}): React.JSX.Element | null {
  const { t } = useTranslation();
  const [updateAvailable, setUpdateAvailable] = useState<string | null>(null);
  const [updateDownloaded, setUpdateDownloaded] = useState(false);
  const [updateError, setUpdateError] = useState<string | null>(null);
  const [downloadPercent, setDownloadPercent] = useState<number | null>(null);
  // Main asks before a restart that stops a meeting recording.
  const [stopConfirmOpen, setStopConfirmOpen] = useState(false);

  useEffect(() => {
    const removeAvail = window.api?.onUpdateAvailable((info) => {
      setUpdateAvailable(info.version);
    });
    const removeDownloading = window.api?.onUpdateDownloading((progress) => {
      setUpdateError(null);
      setDownloadPercent(progress.percent >= 0 ? progress.percent : null);
    });
    const removeDownloaded = window.api?.onUpdateDownloaded(() => {
      setUpdateDownloaded(true);
      setDownloadPercent(null);
    });
    const takeStopConfirm = () => {
      window.api
        ?.takeUpdateStopConfirm()
        .then((pending) => {
          if (pending) setStopConfirmOpen(true);
        })
        .catch(() => {});
    };
    // The request can come before this window existed: take it on mount too.
    takeStopConfirm();
    const removeStopConfirm =
      window.api?.onUpdateConfirmStopRecording(takeStopConfirm);
    // A channel switch drops the update of the old channel.
    const removeCleared = window.api?.onUpdateCleared(() => {
      setUpdateAvailable(null);
      setUpdateDownloaded(false);
      setUpdateError(null);
      setDownloadPercent(null);
    });
    const removeError = window.api?.onUpdateError((info) => {
      setUpdateError(info.message);
      setDownloadPercent(null);
    });
    window.api
      ?.checkForUpdate()
      .then((result) => {
        if (result) {
          setUpdateAvailable(result.version);
          if (result.downloadState === "downloaded") {
            setUpdateDownloaded(true);
          } else if (result.downloadState === "downloading") {
            setDownloadPercent(0);
          }
        }
      })
      .catch(() => {});

    return () => {
      removeAvail?.();
      removeDownloading?.();
      removeDownloaded?.();
      removeError?.();
      removeCleared?.();
      removeStopConfirm?.();
    };
  }, []);

  const stopConfirm = (
    <AlertDialog open={stopConfirmOpen} onOpenChange={setStopConfirmOpen}>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>
            {t("settings.restartRecordingTitle")}
          </AlertDialogTitle>
          <AlertDialogDescription>
            {t("settings.restartRecordingDesc")}
          </AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel>{t("common.cancel")}</AlertDialogCancel>
          <AlertDialogAction
            onClick={() => window.api?.installUpdate({ stopRecording: true })}
          >
            {t("settings.restartRecordingAction")}
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );

  if (!updateAvailable) return stopConfirm;

  return (
    <>
      {stopConfirm}
      <div
        className={cn(
          "border-border bg-card flex flex-wrap items-center justify-between gap-3 rounded-lg border px-4 py-3",
          className,
        )}
      >
        <div className="flex min-w-0 items-center gap-2">
          <Download className="text-foreground h-4 w-4 shrink-0" />
          <span className="min-w-0 text-sm">
            {updateDownloaded
              ? t("settings.updateReady", { version: updateAvailable })
              : t("settings.updateAvailable", { version: updateAvailable })}
          </span>
        </div>
        {updateDownloaded ? (
          <Button
            size="xs"
            onClick={() => window.api?.installUpdate()}
            className="px-3"
          >
            {t("common.restartAndUpdate")}
          </Button>
        ) : downloadPercent !== null ? (
          <span className="mono text-muted-foreground text-xs tabular-nums">
            {downloadPercent > 0
              ? `${Math.round(downloadPercent)}%`
              : t("common.downloading")}
          </span>
        ) : (
          <Button
            size="xs"
            // downloadUpdate() fires the updater:download IPC message. On a
            // packaged macOS build the main process downloads, verifies, and
            // installs the update itself (see self-updater.ts). Squirrel.Mac
            // rejected the ad-hoc-signed builds before 2.15.1, and it is
            // unverified whether it accepts builds signed with the "Openstyle
            // Release" certificate, so we replace it there. Anywhere self-update
            // can't run (dev builds, other platforms, or after it errors out)
            // the same click instead opens the GitHub releases page for a
            // manual download, which is why the label switches to "View
            // Release" once updateError is set.
            onClick={() => window.api?.downloadUpdate()}
            className="px-3"
          >
            {updateError ? t("common.viewRelease") : t("common.downloadUpdate")}
          </Button>
        )}
        {updateError && (
          <span className="text-destructive w-full text-xs">{updateError}</span>
        )}
      </div>
    </>
  );
}
