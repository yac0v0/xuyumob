// 日志导出目的地选择（实机反馈：旧版点完报成功却找不到文件、入口难找）。
// 设置页与关于页共用：保存到本机（落盘回完整路径明示）/ 分享给其他应用
// （不支持时禁用并说明），不再走 WebView 无落点的 blob 下载。
import { useState, type ReactElement } from "react";
import { Sheet } from "./Sheet";
import { Icon } from "./Icon";
import { useLang } from "../lib/i18n";
import { canShareLogFile, exportLogs, type LogExportDestination } from "../lib/logger";

export function LogExportSheet(props: { onClose: () => void }): ReactElement {
  const { t } = useLang();
  const [busy, setBusy] = useState<LogExportDestination | null>(null);
  const [savedPath, setSavedPath] = useState("");
  const [shared, setShared] = useState(false);
  const [error, setError] = useState("");
  const shareOk = canShareLogFile();

  const run = async (destination: LogExportDestination) => {
    if (busy) return;
    setBusy(destination);
    setError("");
    try {
      const r = await exportLogs(__APP_VERSION__, destination);
      if (r.shared) setShared(true);
      else setSavedPath(r.savedPath ?? r.fileName);
    } catch (e) {
      // 用户取消分享不算失败
      if (e instanceof Error && e.name === "AbortError") return;
      setError(`${t("entry.exportLogsFailed")}：${String(e)}`);
    } finally {
      setBusy(null);
    }
  };

  return (
    <Sheet onClose={props.onClose} testId="log-export-sheet" closeDisabled={busy !== null}
      title={<>{t("entry.exportLogs")}</>}>
      <p className="hint-line">{t("entry.exportLogsChoose")}</p>
      <div className="entry-list">
        <button type="button" className="provider-row pressable" data-testid="log-export-save"
          disabled={busy !== null} onClick={() => void run("save")}>
          <Icon name="save" size={20} />
          <span className="provider-row__text">
            <span className="provider-row__name">{busy === "save" ? "…" : t("entry.exportLogsSave")}</span>
            <span className="provider-row__meta">{t("entry.exportLogsSaveMeta")}</span>
          </span>
          <Icon name="chevron-right" size={18} className="entry-row__chevron" />
        </button>
        <button type="button" className="provider-row pressable" data-testid="log-export-share"
          disabled={busy !== null || !shareOk} onClick={() => void run("share")}>
          <Icon name="send" size={20} />
          <span className="provider-row__text">
            <span className="provider-row__name">{busy === "share" ? "…" : t("entry.exportLogsShare")}</span>
            <span className="provider-row__meta">
              {shareOk ? t("entry.exportLogsShareMeta") : t("entry.exportLogsShareUnsupported")}
            </span>
          </span>
          <Icon name="chevron-right" size={18} className="entry-row__chevron" />
        </button>
      </div>
      {savedPath ? (
        <p className="field-note" data-testid="log-export-saved-path" role="status">
          {t("entry.exportLogsSavedTo", { path: savedPath })}
        </p>
      ) : null}
      {shared ? (
        <p className="field-note" data-testid="log-export-shared" role="status">
          {t("entry.exportLogsShared")}
        </p>
      ) : null}
      {error ? <p className="form-error" role="alert">{error}</p> : null}
      <div className="form-actions">
        <button type="button" className="ghost-button" onClick={props.onClose} disabled={busy !== null}
          data-testid="log-export-close">
          关闭
        </button>
      </div>
    </Sheet>
  );
}
